//! Presses the paste shortcut on Wayland, and nothing else. It is installed with admin rights, because only they allow
//! a virtual keyboard.
//!
//! - It gives these rights up for good as soon as it has the keyboard.
//! - The keyboard has only the three keys of the shortcut.
//! - Each byte on its input is a command. It ends when the app closes the input.

use std::fs;
use std::io::{self, Read};
use std::thread::sleep;
use std::time::Duration;

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode};
use nix::unistd::{Uid, getuid, setresuid};

const CTRL: KeyCode = KeyCode::KEY_LEFTCTRL;
const SHIFT: KeyCode = KeyCode::KEY_LEFTSHIFT;
const V: KeyCode = KeyCode::KEY_V;
/// Systemd writes here who sits at the screen. The bus could tell too, but its address comes from the caller.
const SEAT: &str = "/run/systemd/seats/seat0";
/// GNOME looks at the held keys only when it handles the letter, late on a busy PC. If Ctrl is up by then, it types `v`.
const HOLD: Duration = Duration::from_millis(150);

fn main() -> io::Result<()> {
    let keys: AttributeSet<KeyCode> = [CTRL, SHIFT, V].into_iter().collect();
    let mut keyboard = VirtualDevice::builder()?
        .name("Qlyro paste")
        .with_keys(&keys)?
        .build()?;
    let person = getuid();
    setresuid(person, person, person)?;
    for command in io::stdin().lock().bytes() {
        if let Some(keys) = shortcut(command?)
            && sits_here(person, &fs::read_to_string(SEAT).unwrap_or_default())
        {
            press(&mut keyboard, keys)?;
        }
    }
    Ok(())
}

fn shortcut(command: u8) -> Option<&'static [KeyCode]> {
    match command {
        b'p' => Some(&[CTRL, V]),
        b't' => Some(&[CTRL, SHIFT, V]),
        _ => None,
    }
}

/// Nobody may paste into the session of another person.
fn sits_here(person: Uid, seat: &str) -> bool {
    let mut active = seat.lines().filter_map(|l| l.strip_prefix("ACTIVE_UID="));
    active.next() == Some(&person.to_string())
}

fn press(keyboard: &mut VirtualDevice, keys: &[KeyCode]) -> io::Result<()> {
    let mut change =
        |key: &KeyCode, value| keyboard.emit(&[InputEvent::new(EventType::KEY.0, key.0, value)]);
    keys.iter().try_for_each(|key| change(key, 1))?;
    sleep(HOLD);
    keys.iter().rev().try_for_each(|key| change(key, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_two_commands() {
        assert_eq!(shortcut(b'p'), Some([CTRL, V].as_slice()));
        assert_eq!(shortcut(b't'), Some([CTRL, SHIFT, V].as_slice()));
        let others = (0..=u8::MAX).filter(|byte| !b"pt".contains(byte));
        assert!(others.into_iter().all(|byte| shortcut(byte).is_none()));
    }

    #[test]
    fn obeys_only_the_person_at_the_screen() {
        let seat = "IS_SEAT0=1\nACTIVE=4\nACTIVE_UID=1000\nUIDS=1000 1001\n";
        assert!(sits_here(Uid::from_raw(1000), seat));
        for (person, seat) in [(1001, seat), (100, seat), (1000, "UIDS=1000\n"), (0, "")] {
            assert!(!sits_here(Uid::from_raw(person), seat));
        }
    }
}
