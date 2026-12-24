//! Pastes on Wayland, through the small program that the package installs for this.

use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::paste::is_terminal;
use crate::{Windows, is_shell};

const HELPER: &str = "/usr/libexec/qlyro-paste";
const APP: &str = "/usr/bin/qlyro";
/// GNOME takes no keys from a new keyboard before it noticed it.
const SETTLE_TIME: Duration = Duration::from_secs(1);
/// An app that did not get active in this time does not tell the accessibility service.
const MAX_WAIT: Duration = Duration::from_millis(300);
const LOOK_TIME: Duration = Duration::from_millis(5);

/// Only for the installed app, because the keys go to the real screen even if a test runs in a hidden session.
pub fn can_paste_on_wayland() -> bool {
    let installed = std::env::current_exe().is_ok_and(|program| program == Path::new(APP));
    installed && Path::new(HELPER).exists()
}

/// Knows which app gets the keyboard, and has the helper running. The helper ends with it.
pub struct Paster {
    windows: Windows,
    helper: Child,
}

impl Paster {
    pub fn start() -> Result<Self> {
        let windows = Windows::connect()?;
        windows.watch(true)?;
        let helper = Command::new(HELPER)
            .stdin(Stdio::piped())
            .spawn()
            .context("cannot start the paste helper")?;
        sleep(SETTLE_TIME);
        Ok(Self { windows, helper })
    }

    /// Pastes into the app that gets the keyboard back after Qlyro's popup or the bar menu closed.
    pub fn paste(&mut self) -> Result<Option<String>> {
        let program = self.next_app();
        let command = match &program {
            Some(program) if is_terminal(program) => b't',
            _ => b'p',
        };
        let input = self.helper.stdin.as_mut().context("no paste helper")?;
        input.write_all(&[command])?;
        Ok(program)
    }

    fn next_app(&self) -> Option<String> {
        let start = Instant::now();
        while start.elapsed() < MAX_WAIT {
            let program = self.windows.active_on_wayland();
            let is_other = |program: &String| program != APP && !is_shell(program);
            if let Some(program) = program.filter(is_other) {
                return Some(program);
            }
            sleep(LOOK_TIME);
        }
        None
    }
}

impl Drop for Paster {
    fn drop(&mut self) {
        // Closes its input first, which ends it.
        let _ = self.helper.wait();
    }
}
