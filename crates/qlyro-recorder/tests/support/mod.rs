//! A private X server, the real recorder, and a small app that copies and pastes.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use qlyro_core::{Format, Item, RECORDER_SOCKET, Settings, Store};
use x11rb::CURRENT_TIME;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const PART: usize = 256 * 1024;

pub struct Session {
    pub display: String,
    pub kind: &'static str,
    server: Child,
    recorder: Option<Child>,
    folder: tempfile::TempDir,
}

impl Session {
    pub fn new() -> Self {
        let mut server = Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                "640x480x24",
                "-nolisten",
                "tcp",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("these tests need Xvfb");
        let mut number = String::new();
        let mut output = BufReader::new(server.stdout.take().unwrap());
        output.read_line(&mut number).unwrap();
        Self {
            display: format!(":{}", number.trim()),
            kind: "x11",
            server,
            recorder: None,
            folder: tempfile::tempdir().unwrap(),
        }
    }

    pub fn recording() -> Self {
        let mut session = Self::new();
        session.start_recorder();
        session
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_qlyro-recorder"));
        command
            .env("DISPLAY", &self.display)
            .env("XDG_SESSION_TYPE", self.kind)
            .env("XDG_DATA_HOME", self.folder.path())
            .env_remove("XAUTHORITY")
            .stdout(Stdio::piped());
        command
    }

    pub fn start_recorder(&mut self) {
        let mut child = self.command().spawn().unwrap();
        let mut line = String::new();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        output.read_line(&mut line).unwrap();
        assert_eq!(line, "recording\n");
        self.recorder = Some(child);
    }

    pub fn kill_recorder(&mut self) {
        let mut child = self.recorder.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
    }

    pub fn database(&self) -> PathBuf {
        self.folder.path().join("qlyro/history.db")
    }

    pub fn store(&self) -> Store {
        Store::open(&self.database()).unwrap()
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut store = self.store();
        let mut settings = store.settings().unwrap();
        change(&mut settings);
        store.save_settings(&settings).unwrap();
    }

    /// Sends one line to the recorder, as the app does, and returns the answer.
    pub fn ask(&self, line: &str) -> String {
        let socket = self.folder.path().join("qlyro").join(RECORDER_SOCKET);
        let mut recorder = UnixStream::connect(socket).unwrap();
        writeln!(recorder, "{line}").unwrap();
        let mut answer = String::new();
        recorder.read_to_string(&mut answer).unwrap();
        answer.trim_end().into()
    }

    pub fn app(&self) -> App {
        App::start(&self.display)
    }

    pub fn items(&self) -> Vec<Item> {
        self.store().recent(1000).unwrap()
    }

    pub fn texts(&self) -> Vec<String> {
        self.items().into_iter().map(|item| item.text).collect()
    }

    pub fn wait_for_items(&self, count: usize) -> Vec<Item> {
        let mut items = Vec::new();
        wait_until(&format!("{count} items"), || {
            items = self.items();
            items.len() >= count
        });
        assert_eq!(items.len(), count);
        items
    }

    pub fn formats(&self, item: &Item) -> Vec<Format> {
        self.store().formats(item.id).unwrap().unwrap()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(mut recorder) = self.recorder.take() {
            let _ = recorder.kill();
            let _ = recorder.wait();
        }
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

pub fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < end, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Time for the recorder to do something it should not do.
pub fn settle() {
    std::thread::sleep(Duration::from_millis(400));
}

#[derive(Default)]
pub struct Copy {
    formats: Vec<(String, Vec<u8>)>,
    stuck: Option<String>,
    late: Option<String>,
    broken_list: bool,
    part_delay: Duration,
}

impl Copy {
    pub fn of(formats: &[(&str, &[u8])]) -> Self {
        let owned = |(name, data): &(&str, &[u8])| (name.to_string(), data.to_vec());
        Self {
            formats: formats.iter().map(owned).collect(),
            ..Self::default()
        }
    }

    /// The app never answers a request for this format.
    pub fn stuck_on(mut self, name: &str) -> Self {
        self.stuck = Some(name.into());
        self
    }

    /// The app answers a request for this format after its next copy, with that copy's content.
    pub fn late_on(mut self, name: &str) -> Self {
        self.late = Some(name.into());
        self
    }

    /// The list of formats also holds a number that is not a format.
    pub fn with_broken_list(mut self) -> Self {
        self.broken_list = true;
        self
    }

    pub fn slowly(mut self, part_delay: Duration) -> Self {
        self.part_delay = part_delay;
        self
    }
}

pub struct App {
    copies: Option<Sender<Copy>>,
    owned: Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl App {
    fn start(display: &str) -> Self {
        let (conn, screen) = x11rb::connect(Some(display)).unwrap();
        let window = window(&conn, screen);
        let (copies, inbox) = channel();
        let (outbox, owned) = channel();
        let thread = std::thread::spawn(move || serve(&conn, window, &inbox, &outbox));
        Self {
            copies: Some(copies),
            owned,
            thread: Some(thread),
        }
    }

    /// Returns once the app owns the clipboard.
    pub fn copy(&self, copy: Copy) {
        self.copies.as_ref().unwrap().send(copy).unwrap();
        self.owned.recv().unwrap();
    }

    pub fn copy_text(&self, text: &str) {
        self.copy(Copy::of(&[("UTF8_STRING", text.as_bytes())]));
    }

    pub fn close(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        self.copies = None;
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.stop();
    }
}

fn window(conn: &RustConnection, screen: usize) -> Window {
    let id = conn.generate_id().unwrap();
    let root = conn.setup().roots[screen].root;
    let events = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    let class = WindowClass::INPUT_ONLY;
    conn.create_window(0, id, root, 0, 0, 1, 1, 0, class, 0, &events)
        .unwrap();
    id
}

fn atom(conn: &RustConnection, name: &str) -> Atom {
    let cookie = conn.intern_atom(false, name.as_bytes()).unwrap();
    cookie.reply().unwrap().atom
}

fn serve(conn: &RustConnection, window: Window, copies: &Receiver<Copy>, owned: &Sender<()>) {
    let clipboard = atom(conn, "CLIPBOARD");
    let targets = atom(conn, "TARGETS");
    let incr = atom(conn, "INCR");
    let mut offered: Vec<(Atom, Vec<u8>)> = Vec::new();
    let mut stuck = None;
    let mut late = None;
    let mut broken_list = false;
    let mut held = None;
    let mut released = None;
    let mut delay = Duration::ZERO;
    let mut transfers: Vec<(Window, Atom, Atom, Vec<u8>, usize)> = Vec::new();
    loop {
        match copies.try_recv() {
            Ok(copy) => {
                offered = copy
                    .formats
                    .into_iter()
                    .map(|(name, data)| (atom(conn, &name), data))
                    .collect();
                stuck = copy.stuck.map(|name| atom(conn, &name));
                late = copy.late.map(|name| atom(conn, &name));
                released = held.take();
                broken_list = copy.broken_list;
                delay = copy.part_delay;
                conn.set_selection_owner(window, clipboard, CURRENT_TIME)
                    .unwrap();
                let owner = conn.get_selection_owner(clipboard).unwrap().reply();
                assert_eq!(owner.unwrap().owner, window);
                owned.send(()).unwrap();
            }
            Err(TryRecvError::Disconnected) => {
                // GNOME takes the clipboard only after the X server says that the app is gone.
                conn.destroy_window(window).unwrap();
                conn.sync().unwrap();
                return;
            }
            Err(TryRecvError::Empty) => {}
        }
        while let Some(event) = released.take().or_else(|| conn.poll_for_event().unwrap()) {
            match event {
                Event::SelectionRequest(e) if Some(e.target) == late => held = Some(event),
                Event::SelectionRequest(e) if Some(e.target) != stuck => {
                    let mut property = e.property;
                    if e.target == targets {
                        let mut atoms: Vec<Atom> = offered.iter().map(|(a, _)| *a).collect();
                        if broken_list {
                            atoms.insert(0, 0x1FFF_FFFF);
                        }
                        let kind = AtomEnum::ATOM;
                        conn.change_property32(
                            PropMode::REPLACE,
                            e.requestor,
                            property,
                            kind,
                            &atoms,
                        )
                        .unwrap();
                    } else if let Some((_, data)) = offered.iter().find(|(a, _)| *a == e.target) {
                        if data.len() > PART {
                            let watch = ChangeWindowAttributesAux::new()
                                .event_mask(EventMask::PROPERTY_CHANGE);
                            conn.change_window_attributes(e.requestor, &watch).unwrap();
                            let size = [data.len() as u32];
                            conn.change_property32(
                                PropMode::REPLACE,
                                e.requestor,
                                property,
                                incr,
                                &size,
                            )
                            .unwrap();
                            transfers.push((e.requestor, property, e.target, data.clone(), 0));
                        } else {
                            conn.change_property8(
                                PropMode::REPLACE,
                                e.requestor,
                                property,
                                e.target,
                                data,
                            )
                            .unwrap();
                        }
                    } else {
                        property = 0;
                    }
                    let reply = SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: e.time,
                        requestor: e.requestor,
                        selection: e.selection,
                        target: e.target,
                        property,
                    };
                    conn.send_event(false, e.requestor, EventMask::NO_EVENT, reply)
                        .unwrap();
                }
                Event::PropertyNotify(e) if e.state == Property::DELETE => {
                    let matches =
                        |t: &(Window, Atom, Atom, Vec<u8>, usize)| t.0 == e.window && t.1 == e.atom;
                    if let Some(i) = transfers.iter().position(matches) {
                        std::thread::sleep(delay);
                        let (requestor, property, target, data, sent) = &mut transfers[i];
                        let end = (*sent + PART).min(data.len());
                        let part = &data[*sent..end];
                        conn.change_property8(
                            PropMode::REPLACE,
                            *requestor,
                            *property,
                            *target,
                            part,
                        )
                        .unwrap();
                        let finished = part.is_empty();
                        *sent = end;
                        if finished {
                            transfers.remove(i);
                        }
                    }
                }
                _ => {}
            }
        }
        conn.flush().unwrap();
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// Pastes one format like an ordinary app. Returns `None` when it is refused.
pub fn paste(display: &str, target: &str) -> Option<Vec<u8>> {
    receive(display, target, false)
}

/// Leaves a large paste after its first part, and pastes again in the same place.
pub fn paste_after_a_stall(display: &str, target: &str) -> Option<Vec<u8>> {
    receive(display, target, true)
}

fn receive(display: &str, target: &str, mut stall: bool) -> Option<Vec<u8>> {
    let (conn, screen) = x11rb::connect(Some(display)).unwrap();
    let window = window(&conn, screen);
    let property = atom(&conn, "TEST_PASTE");
    let incr = atom(&conn, "INCR");
    let (clipboard, target) = (atom(&conn, "CLIPBOARD"), atom(&conn, target));
    let request = || {
        conn.convert_selection(window, clipboard, target, property, CURRENT_TIME)
            .unwrap();
        conn.flush().unwrap();
    };
    request();
    let mut parts: Option<Vec<u8>> = None;
    let read = || {
        let all = u32::MAX / 4;
        let cookie = conn.get_property(true, window, property, AtomEnum::ANY, 0, all);
        cookie.unwrap().reply().unwrap()
    };
    loop {
        match conn.wait_for_event().unwrap() {
            Event::SelectionNotify(e) if e.property == 0 => return None,
            Event::SelectionNotify(_) => {
                let reply = read();
                if reply.type_ != incr {
                    return Some(reply.value);
                }
                parts = Some(Vec::new());
            }
            Event::PropertyNotify(e) if e.state == Property::NEW_VALUE => {
                if stall && parts.is_some() {
                    (stall, parts) = (false, None);
                    request();
                } else if let Some(parts) = &mut parts {
                    let part = read().value;
                    if part.is_empty() {
                        return Some(std::mem::take(parts));
                    }
                    parts.extend_from_slice(&part);
                }
            }
            _ => {}
        }
    }
}
