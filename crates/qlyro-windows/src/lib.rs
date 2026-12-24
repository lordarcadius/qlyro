//! Tells which program a copy came from and which apps are open, and pastes into one of them.

mod activity;
mod paste;
mod program;
mod wayland_paste;

use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result};
use x11rb::connection::Connection;
use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

use activity::Activity;
pub use activity::knows_wayland_apps;
use program::program_of;
pub use program::short_name;
pub use wayland_paste::{Paster, can_paste_on_wayland};

fn is_shell(program: &str) -> bool {
    short_name(program) == "gnome-shell"
}

/// An app with a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenApp {
    pub program: String,
    /// What the app calls itself. It often matches the name of its desktop file.
    pub class: String,
}

pub struct Windows {
    x: RustConnection,
    root: Window,
    active_window: Atom,
    client_list: Atom,
    on_wayland: bool,
    activity: Mutex<Option<Activity>>,
}

impl Windows {
    pub fn connect() -> Result<Self> {
        let (x, screen) = x11rb::connect(None).context("cannot connect to the X server")?;
        let root = x.setup().roots[screen].root;
        let atom = |name: &str| -> Result<Atom> {
            Ok(x.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let (active_window, client_list) = (atom("_NET_ACTIVE_WINDOW")?, atom("_NET_CLIENT_LIST")?);
        x.res_query_version(1, 2)?.reply()?;
        Ok(Self {
            x,
            root,
            active_window,
            client_list,
            on_wayland: std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland"),
            activity: Mutex::new(None),
        })
    }

    /// Starts or ends listening for active windows. Only Wayland needs it.
    pub fn watch(&self, on: bool) -> Result<()> {
        let mut activity = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
        if !on || !self.on_wayland {
            *activity = None;
        } else if !activity.as_ref().is_some_and(Activity::is_listening) {
            *activity = Some(Activity::start()?);
        }
        Ok(())
    }

    /// The programs that can have made the copy which the window `owner` offers.
    ///
    /// - The X server knows the program of the owner.
    /// - On Wayland, GNOME Shell offers the copies of all apps that do not use X11. The active app made it.
    /// - Some tools, such as `xclip`, leave the copy to another process and end. Then the active app counts.
    pub fn copied_by(&self, owner: Window) -> Vec<String> {
        match self.program(owner) {
            Some(program) if !self.on_wayland || !is_shell(&program) => vec![program],
            _ if self.on_wayland => {
                let activity = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
                activity
                    .as_ref()
                    .map(Activity::programs)
                    .unwrap_or_default()
            }
            _ => {
                let active = self.windows_in(self.active_window);
                active.iter().filter_map(|w| self.program(*w)).collect()
            }
        }
    }

    /// The program whose window is active on Wayland, if it uses X11 or tells the accessibility service.
    fn active_on_wayland(&self) -> Option<String> {
        let on_x11 = self.windows_in(self.active_window).into_iter();
        on_x11.filter_map(|w| self.program(w)).next().or_else(|| {
            let activity = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
            activity.as_ref().and_then(Activity::active)
        })
    }

    /// The apps that have a window now, each once.
    pub fn open_apps(&self) -> Vec<OpenApp> {
        let mut open: Vec<OpenApp> = Vec::new();
        let on_wayland = if self.on_wayland {
            activity::open_apps().unwrap_or_default()
        } else {
            Vec::new()
        };
        let on_x11 = self.windows_in(self.client_list).into_iter();
        let on_x11 = on_x11.filter_map(|window| {
            let program = self.program(window)?;
            let class = self.class(window);
            Some(OpenApp { program, class })
        });
        for app in on_x11.chain(on_wayland) {
            let is_known = open.iter().any(|known| known.program == app.program);
            if !is_known && !is_shell(&app.program) {
                open.push(app);
            }
        }
        open
    }

    fn windows_in(&self, property: Atom) -> Vec<Window> {
        let all = u32::MAX / 4;
        let reply = self
            .x
            .get_property(false, self.root, property, AtomEnum::WINDOW, 0, all);
        let reply = reply.ok().and_then(|cookie| cookie.reply().ok());
        let windows = reply.as_ref().and_then(|reply| reply.value32());
        // GNOME writes 0 if no X11 window is active, and the X server takes 0 as all programs.
        let windows = windows.into_iter().flatten();
        windows.filter(|window| *window != x11rb::NONE).collect()
    }

    fn class(&self, window: Window) -> String {
        let (name, kind) = (AtomEnum::WM_CLASS, AtomEnum::STRING);
        let reply = self.x.get_property(false, window, name, kind, 0, 256);
        let reply = reply.ok().and_then(|cookie| cookie.reply().ok());
        let value = reply.map(|reply| reply.value).unwrap_or_default();
        let class = value.split(|byte| *byte == 0).nth(1).unwrap_or_default();
        String::from_utf8_lossy(class).into()
    }

    fn program(&self, window: Window) -> Option<String> {
        self.process(window).and_then(program_of)
    }

    fn process(&self, window: Window) -> Option<u32> {
        let wanted = ClientIdSpec {
            client: window,
            mask: ClientIdMask::LOCAL_CLIENT_PID,
        };
        let reply = self.x.res_query_client_ids(&[wanted]).ok()?.reply().ok()?;
        reply.ids.first()?.value.first().copied()
    }
}
