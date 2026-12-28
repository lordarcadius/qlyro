//! Presses the paste shortcut in another app. Works on X11 only.

use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use x11rb::connection::RequestConnection as _;
use x11rb::protocol::xkb::{ConnectionExt as _, GetMapRequest, ID, KeySymMap, MapPart};
use x11rb::protocol::xproto::{
    ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, KeyButMask, Keycode, Keysym,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::wrapper::ConnectionExt as _;

use crate::program::{program_of, short_name};
use crate::{Windows, is_shell};

/// These paste with Ctrl Shift V, because Ctrl V belongs to the program inside.
const TERMINALS: [&str; 20] = [
    "alacritty",
    "ghostty",
    "gnome-terminal-server",
    "guake",
    "kgx",
    "kitty",
    "konsole",
    "lxterminal",
    "mate-terminal",
    "ptyxis",
    "qterminal",
    "sakura",
    "st",
    "terminator",
    "terminology",
    "tilda",
    "tilix",
    "wezterm-gui",
    "xfce4-terminal",
    "yakuake",
];
const CTRL: Keysym = 0xffe3;
const SHIFT: Keysym = 0xffe1;
const V: Keysym = 0x76;
/// X11 has no more.
const MAX_LAYOUTS: usize = 4;
const MAX_WAIT: Duration = Duration::from_secs(1);
const LOOK_TIME: Duration = Duration::from_millis(5);
/// GNOME Terminal can miss a shortcut that comes right after it gets the keyboard.
const TERMINAL_WAIT: Duration = Duration::from_millis(100);

pub fn is_terminal(program: &str) -> bool {
    TERMINALS.contains(&short_name(program).as_str())
}

impl Windows {
    /// Pastes into the app that gets the keyboard back. Returns false if no app gets it in time.
    pub fn paste(&self) -> Result<bool> {
        let end = Instant::now() + MAX_WAIT;
        let mut program = self.ready_app(end)?;
        if program.as_deref().is_some_and(is_terminal) {
            sleep(TERMINAL_WAIT);
            // The person can press a key or go to another app meanwhile.
            program = self.ready_app(end)?;
        }
        let Some(program) = program else {
            return Ok(false);
        };
        self.press(if is_terminal(&program) {
            &[CTRL, SHIFT, V]
        } else {
            &[CTRL, V]
        })?;
        Ok(true)
    }

    /// Waits for an app that has the keyboard while no modifier is held.
    fn ready_app(&self, end: Instant) -> Result<Option<String>> {
        loop {
            if !self.holds_modifiers()?
                && let Some(program) = self.focused_app()?
            {
                return Ok(Some(program));
            }
            if Instant::now() > end {
                return Ok(None);
            }
            sleep(LOOK_TIME);
        }
    }

    /// A key that the person still holds would make another shortcut of ours.
    fn holds_modifiers(&self) -> Result<bool> {
        let held = self.x.query_pointer(self.root)?.reply()?.mask;
        let modifiers = [
            KeyButMask::SHIFT,
            KeyButMask::CONTROL,
            KeyButMask::MOD1,
            KeyButMask::MOD4,
            // AltGr
            KeyButMask::MOD5,
        ];
        Ok(modifiers
            .into_iter()
            .any(|modifier| held.contains(modifier)))
    }

    /// The program that gets the keys now, or `None` while no app has them:
    ///
    /// - this program has them until its popup is gone
    /// - then the X server gives them to the background for a moment
    /// - GNOME has them while one of its menus is open
    fn focused_app(&self) -> Result<Option<String>> {
        let focus = self.x.get_input_focus()?.reply()?.focus;
        let process = self.process(focus);
        if process == Some(std::process::id()) || process == self.process(self.root) {
            return Ok(None);
        }
        let program = process.and_then(program_of);
        Ok(program.filter(|program| !is_shell(program)))
    }

    fn press(&self, keys: &[Keysym]) -> Result<()> {
        let keyboard = u16::from(ID::USE_CORE_KBD);
        self.x.xkb_use_extension(1, 0)?.reply()?;
        let layout = u8::from(self.x.xkb_get_state(keyboard)?.reply()?.group);
        let request = GetMapRequest {
            device_spec: keyboard,
            full: MapPart::KEY_SYMS,
            ..Default::default()
        };
        let map = self.x.send_trait_request_with_reply(request)?.reply()?;
        let symbols = map.map.syms_rtrn.unwrap_or_default();
        let codes: Option<Vec<Keycode>> = keys
            .iter()
            .map(|key| Some(map.first_key_sym + place_of(*key, &symbols, layout.into())? as u8))
            .collect();
        let codes = codes.context("the keyboard has no key for the paste shortcut")?;
        let down = codes.iter().map(|code| (KEY_PRESS_EVENT, *code));
        let up = codes.iter().rev().map(|code| (KEY_RELEASE_EVENT, *code));
        for (kind, code) in down.chain(up) {
            let press = self
                .x
                .xtest_fake_input(kind, code, 0, x11rb::NONE, 0, 0, 0)?;
            ensure!(press.check().is_ok(), "the X server takes no keys");
        }
        Ok(self.x.sync()?)
    }
}

/// The place of the key that types `wanted` without Shift or AltGr, first in the layout in use and then in any other.
fn place_of(wanted: Keysym, keys: &[KeySymMap], layout: usize) -> Option<usize> {
    let types = |layout: usize| {
        keys.iter().position(|key| {
            let layouts = usize::from(key.group_info & 0xf);
            // A key with fewer layouts than the keyboard repeats them.
            layouts > 0 && key.syms.get(layout % layouts * usize::from(key.width)) == Some(&wanted)
        })
    };
    types(layout).or_else(|| (0..MAX_LAYOUTS).find_map(types))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_key_in_the_layout_in_use() {
        // Each layout has the key alone, with Shift, with AltGr, and with both.
        let key = |layouts: &[[Keysym; 4]]| KeySymMap {
            kt_index: [0; 4],
            group_info: layouts.len() as u8,
            width: 4,
            syms: layouts.concat(),
        };
        let (k, m, em, big_v) = (0x6b, 0x6d, 0x6cd, 0x56);
        let only = |symbol| [symbol, 0, 0, 0];
        let keys = [
            // It types `v` only with AltGr or Shift.
            key(&[[m, V, V, V], [m, V, V, V], [m, V, V, V]]),
            key(&[only(CTRL)]),
            key(&[[V, big_v, 0, 0], only(em), only(k)]),
            key(&[only(m), only(em), [V, big_v, 0, 0]]),
        ];
        assert_eq!(place_of(V, &keys, 0), Some(2));
        assert_eq!(place_of(V, &keys, 2), Some(3));
        // A layout without `v`, such as a Cyrillic one, leaves the key to another layout.
        assert_eq!(place_of(V, &keys, 1), Some(2));
        assert_eq!(place_of(CTRL, &keys, 2), Some(1));
        assert_eq!(place_of(SHIFT, &keys, 0), None);
    }
}
