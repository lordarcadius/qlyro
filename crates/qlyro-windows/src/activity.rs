//! Which program's window is active on Wayland, told by GNOME's accessibility service.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use zbus::blocking::{Connection, MessageIterator, connection::Builder};
use zbus::names::{BusName, UniqueName};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{MatchRule, message::Type};

use crate::OpenApp;
use crate::program::program_of;

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const WINDOW_EVENTS: &str = "org.a11y.atspi.Event.Window";
/// The bit for `ACTIVE` in the first number of an accessible object's state.
const ACTIVE: u32 = 1 << 1;
/// An app that hangs must not hold up the others.
const PATIENCE: Duration = Duration::from_millis(500);
/// A password manager can hide its window right after a copy.
const RECENT: Duration = Duration::from_millis(300);

/// An app's name on the bus, and an object of it.
type Object = (String, OwnedObjectPath);

struct Active {
    program: String,
    sender: String,
    until: Option<Instant>,
}

/// Listens for windows that become active or inactive, until it is dropped.
pub struct Activity {
    bus: Connection,
    recent: Arc<Mutex<VecDeque<Active>>>,
    thread: Option<JoinHandle<()>>,
}

impl Activity {
    pub fn start() -> Result<Self> {
        let bus = connect()?;
        let events = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(WINDOW_EVENTS)?
            .build();
        let events = MessageIterator::for_match_rule(events, &bus, None)?;
        for event in ["window:activate", "window:deactivate"] {
            let (path, interface) = ("/org/a11y/atspi/registry", REGISTRY);
            bus.call_method(
                Some(REGISTRY),
                path,
                Some(interface),
                "RegisterEvent",
                &event,
            )?;
        }
        // Known before the first copy is judged. Changes meanwhile wait in `events`.
        let now = active_now(&bus).and_then(|sender| {
            Some(Active {
                program: program_of_sender(&bus, &sender)?,
                sender,
                until: None,
            })
        });
        let recent = Arc::new(Mutex::new(VecDeque::from_iter(now)));
        let (listener, list) = (bus.clone(), recent.clone());
        let thread = std::thread::Builder::new()
            .name("windows".into())
            .spawn(move || listen(&listener, events, &list))?;
        Ok(Self {
            bus,
            recent,
            thread: Some(thread),
        })
    }

    pub fn is_listening(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// The program whose window is active now.
    pub fn active(&self) -> Option<String> {
        let recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        let active = recent.iter().find(|active| active.until.is_none());
        active.map(|active| active.program.clone())
    }

    /// The programs that were active a moment ago or still are.
    pub fn programs(&self) -> Vec<String> {
        let recent = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent
            .iter()
            .filter(|active| active.until.is_none_or(|until| until.elapsed() < RECENT))
            .map(|active| active.program.clone())
            .collect()
    }
}

impl Drop for Activity {
    fn drop(&mut self) {
        let _ = self.bus.clone().close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn listen(bus: &Connection, events: MessageIterator, recent: &Mutex<VecDeque<Active>>) {
    let change = |sender: String, active: bool| {
        // Reading the process takes a moment, so it happens before the lock.
        let program = active.then(|| program_of_sender(bus, &sender)).flatten();
        let mut recent = recent.lock().unwrap_or_else(PoisonError::into_inner);
        recent.retain(|old| old.until.is_none_or(|until| until.elapsed() < RECENT));
        let now = Instant::now();
        let ended = |old: &&mut Active| old.until.is_none() && (active || old.sender == sender);
        for old in recent.iter_mut().filter(ended) {
            old.until = Some(now);
        }
        if let Some(program) = program {
            recent.push_back(Active {
                program,
                sender,
                until: None,
            });
        }
    };
    for event in events.flatten() {
        let header = event.header();
        let (Some(sender), Some(member)) = (header.sender(), header.member()) else {
            continue;
        };
        // GTK 4 writes these names in small letters.
        match member.to_ascii_lowercase().as_str() {
            "activate" => change(sender.to_string(), true),
            "deactivate" => change(sender.to_string(), false),
            _ => {}
        }
    }
}

/// Fails if the accessibility service does not answer.
pub fn knows_wayland_apps() -> Result<()> {
    children(&connect()?, REGISTRY, ROOT).map(|_| ())
}

/// The apps that have a window, as far as they tell the accessibility service.
pub fn open_apps() -> Result<Vec<OpenApp>> {
    let bus = connect()?;
    let mut open = Vec::new();
    for app in children(&bus, REGISTRY, ROOT)? {
        let has_window = children(&bus, &app.0, app.1.as_str()).is_ok_and(|w| !w.is_empty());
        if !has_window {
            continue;
        }
        let name = bus
            .call_method(
                Some(app.0.as_str()),
                &app.1,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(ACCESSIBLE, "Name"),
            )
            .and_then(|reply| reply.body().deserialize::<OwnedValue>())
            .ok()
            .and_then(|name| String::try_from(name).ok());
        if let Some(program) = program_of_sender(&bus, &app.0) {
            let class = name.unwrap_or_default();
            open.push(OpenApp { program, class });
        }
    }
    Ok(open)
}

/// The accessibility service has a bus of its own.
fn connect() -> Result<Connection> {
    let session = Builder::session()?.method_timeout(4 * PATIENCE).build()?;
    let reply = session.call_method(
        Some("org.a11y.Bus"),
        "/org/a11y/bus",
        Some("org.a11y.Bus"),
        "GetAddress",
        &(),
    )?;
    let address: String = reply.body().deserialize()?;
    let bus = Builder::address(address.as_str())?;
    Ok(bus.method_timeout(PATIENCE).build()?)
}

fn children(bus: &Connection, app: &str, path: &str) -> Result<Vec<Object>> {
    let reply = bus.call_method(Some(app), path, Some(ACCESSIBLE), "GetChildren", &())?;
    Ok(reply.body().deserialize()?)
}

fn active_now(bus: &Connection) -> Option<String> {
    let is_active = |window: &Object| {
        let path = window.1.as_str();
        let reply = bus.call_method(
            Some(window.0.as_str()),
            path,
            Some(ACCESSIBLE),
            "GetState",
            &(),
        );
        let state = reply.and_then(|reply| reply.body().deserialize::<Vec<u32>>());
        state.is_ok_and(|state| state.first().is_some_and(|bits| bits & ACTIVE != 0))
    };
    let apps = children(bus, REGISTRY, ROOT).ok()?;
    let active = apps.into_iter().find(|app| {
        let windows = children(bus, &app.0, app.1.as_str()).unwrap_or_default();
        windows.iter().any(is_active)
    });
    active.map(|app| app.0)
}

fn program_of_sender(bus: &Connection, sender: &str) -> Option<String> {
    let sender = BusName::Unique(UniqueName::try_from(sender).ok()?);
    let dbus = zbus::blocking::fdo::DBusProxy::new(bus).ok()?;
    program_of(dbus.get_connection_unix_process_id(sender).ok()?)
}
