//! Presses the paste shortcut in another app. Works on X11 only.

use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use x11rb::connection::Connection;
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
const MAX_WAIT: Duration = Duration::from_secs(1);
const LOOK_TIME: Duration = Duration::from_millis(5);

impl Windows {
    /// Pastes into the app that gets the keyboard back. Returns false if no app gets it in time.
    pub fn paste(&self) -> Result<bool> {
        let end = Instant::now() + MAX_WAIT;
        let program = loop {
            if !self.holds_modifiers()?
                && let Some(program) = self.focused_app()?
            {
                break program;
            }
            if Instant::now() > end {
                return Ok(false);
            }
            sleep(LOOK_TIME);
        };
        let shift = TERMINALS.contains(&short_name(&program).as_str());
        self.press(if shift { &[CTRL, SHIFT, V] } else { &[CTRL, V] })?;
        Ok(true)
    }

    /// A key that the person still holds would make another shortcut of ours.
    fn holds_modifiers(&self) -> Result<bool> {
        let held = self.x.query_pointer(self.root)?.reply()?.mask;
        let modifiers = [
            KeyButMask::SHIFT,
            KeyButMask::CONTROL,
            KeyButMask::MOD1,
            KeyButMask::MOD4,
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
        let setup = self.x.setup();
        let (first, count) = (setup.min_keycode, setup.max_keycode - setup.min_keycode + 1);
        let keyboard = self.x.get_keyboard_mapping(first, count)?.reply()?;
        let width = keyboard.keysyms_per_keycode.into();
        let mask = self.x.query_pointer(self.root)?.reply()?.mask;
        let layout = usize::from(u16::from(mask) >> 13 & 3);
        let codes: Option<Vec<Keycode>> = keys
            .iter()
            .map(|key| Some(first + place_of(*key, &keyboard.keysyms, width, layout)? as u8))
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

/// The place of the key that types `wanted`, first in the layout in use and then in any other.
fn place_of(wanted: Keysym, symbols: &[Keysym], width: usize, layout: usize) -> Option<usize> {
    let types = |column: usize| {
        let mut keys = symbols.chunks(width);
        keys.position(|key| key.get(column) == Some(&wanted))
    };
    types(2 * layout).or_else(|| (0..width).find_map(types))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_key_in_the_layout_in_use() {
        let (k, m, em) = (0x6b, 0x6d, 0x6cd);
        // Three keys with two layouts. The second layout has `v` on the last key.
        let symbols = [k, 0, m, 0, V, 0, k, 0, m, 0, V, 0];
        assert_eq!(place_of(V, &symbols, 4, 0), Some(1));
        assert_eq!(place_of(V, &symbols, 4, 1), Some(2));
        // A layout without `v`, such as a Cyrillic one, leaves the key to the other layout.
        let symbols = [k, 0, em, 0, V, 0, em, 0];
        assert_eq!(place_of(V, &symbols, 4, 1), Some(1));
        assert_eq!(place_of(CTRL, &symbols, 4, 0), None);
    }
}
