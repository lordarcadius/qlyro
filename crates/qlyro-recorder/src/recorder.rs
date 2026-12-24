use std::io::{Read, Write};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use qlyro_core::{Format, now_micros};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes;
use x11rb::protocol::xproto::{ConnectionExt as _, Property, Timestamp, Window};

use crate::capture::Capture;
use crate::history::Copied;
use crate::offer::{Offer, Transfers};
use crate::saver::{Job, Loaded, Saver};
use crate::x::X;

/// GNOME offers what it kept of a closed app's copy within this time.
const LEFTOVER_WAIT: Duration = Duration::from_millis(100);

/// Talks to the clipboard. It never waits for the disk, or it could miss the next copy.
pub struct Recorder {
    x: X,
    window: Window,
    saver: Saver,
    captures: Vec<Capture>,
    newest: i64,
    /// On X11 the clipboard is always empty before GNOME offers what it kept. Wayland hides that.
    shows_leftovers: bool,
    empty: bool,
    /// Set when the clipboard became empty: when to act, and the X server time to act with.
    emptied: Option<(Instant, Timestamp)>,
    offer: Option<Offer>,
    transfers: Transfers,
    on_wayland: bool,
    /// Until GNOME asks for the formats of a picked item, Wayland apps still get the copy before it.
    untaken: Option<Sender<()>>,
}

impl Recorder {
    /// `newest` is the latest copy already in the history.
    pub fn new(saver: Saver, newest: i64) -> Result<Self> {
        let x = X::connect()?;
        let window = x.window()?;
        x.watch_clipboard(window)?;
        let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
        Ok(Self {
            x,
            window,
            saver,
            captures: Vec::new(),
            newest,
            shows_leftovers: session == "x11",
            empty: false,
            emptied: None,
            offer: None,
            transfers: Transfers::default(),
            on_wayland: session == "wayland",
            untaken: None,
        })
    }

    pub fn run(mut self) -> Result<()> {
        let owner = self.clipboard_owner()?;
        if owner != 0 {
            self.start_capture(owner, x11rb::CURRENT_TIME, true, false)?;
        }
        println!("recording");
        loop {
            self.act_on_deadlines()?;
            self.put_back()?;
            self.x.conn.flush()?;
            // Any call that waits for a reply can leave events in memory, where `wait` cannot see them.
            match self.x.conn.poll_for_event().context("lost the X server")? {
                Some(event) => self.handle(event)?,
                None => self.wait()?,
            }
        }
    }

    fn wait(&self) -> Result<()> {
        let captures = self.captures.iter().map(|c| c.deadline).min();
        let emptied = self.emptied.map(|(at, _)| at);
        let deadlines = [captures, emptied, self.transfers.next_deadline()];
        let timeout = deadlines.into_iter().flatten().min().map(|at| {
            let left = at.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
            Timespec::try_from(left).expect("deadlines are seconds away")
        });
        let mut sources = [
            PollFd::new(self.x.conn.stream(), PollFlags::IN),
            PollFd::new(&self.saver.wake, PollFlags::IN),
        ];
        match poll(&mut sources, timeout.as_ref()) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn handle(&mut self, event: Event) -> Result<()> {
        match event {
            Event::XfixesSelectionNotify(e) => self.owner_changed(e)?,
            Event::SelectionNotify(e) => {
                let accepted = e.property != 0;
                self.advance(e.requestor, |capture, x| capture.answered(x, accepted))?;
            }
            Event::PropertyNotify(e) if e.state == Property::NEW_VALUE => {
                if e.atom == self.x.property {
                    self.advance(e.window, |capture, x| capture.part_arrived(x))?;
                }
            }
            Event::PropertyNotify(e) => self.transfers.part_taken(&self.x, e.window, e.atom)?,
            Event::SelectionRequest(e) => {
                self.transfers.answer(&self.x, self.offer.as_ref(), e)?;
                if e.target == self.x.targets {
                    self.x.conn.flush()?;
                    self.untaken = None;
                }
            }
            // The message can be about an earlier loss, from before the recorder took it back.
            Event::SelectionClear(_) if self.clipboard_owner()? != self.window => self.offer = None,
            _ => {}
        }
        Ok(())
    }

    fn owner_changed(&mut self, event: xfixes::SelectionNotifyEvent) -> Result<()> {
        // `empty` stays as it is, because GNOME can still offer its copy after the recorder did.
        if event.owner == self.window {
            return Ok(());
        }
        let was_empty = std::mem::replace(&mut self.empty, event.owner == 0);
        self.captures.iter_mut().for_each(Capture::supersede);
        self.finish_captures()?;
        if event.owner == 0 {
            self.emptied = Some((Instant::now() + LEFTOVER_WAIT, event.timestamp));
            return Ok(());
        }
        self.emptied = None;
        let from_app = self.shows_leftovers && !was_empty;
        self.start_capture(event.owner, event.selection_timestamp, false, from_app)
    }

    fn start_capture(
        &mut self,
        owner: Window,
        time: Timestamp,
        at_start: bool,
        from_app: bool,
    ) -> Result<()> {
        self.newest = now_micros().max(self.newest + 1);
        // First, because the app can close right after its copy.
        self.saver.send(Job::Started {
            copied: self.newest,
            owner,
            programs: Vec::new(),
        })?;
        let max_bytes = self.saver.max_copy_bytes();
        let capture = Capture::start(&self.x, self.newest, time, at_start, from_app, max_bytes)?;
        self.captures.push(capture);
        Ok(())
    }

    /// Lets the capture that owns `window` continue with `step`.
    fn advance(
        &mut self,
        window: Window,
        step: impl FnOnce(&mut Capture, &mut X) -> Result<()>,
    ) -> Result<()> {
        let Some(capture) = self.captures.iter_mut().find(|c| c.window == window) else {
            return Ok(());
        };
        let known_before = capture.is_password();
        step(capture, &mut self.x)?;
        if capture.is_password() && !known_before {
            self.saver.send(Job::PasswordCopied(capture.copied))?;
        }
        self.finish_captures()
    }

    /// Hands finished copies to the saver. One that may hold a newer copy's content:
    /// - waits until the formats of the newer copy are known
    /// - is dropped when the newer copy is a password, or never told its formats
    fn finish_captures(&mut self) -> Result<()> {
        let newest = |wanted: fn(&Capture) -> bool| {
            let found = self.captures.iter().filter(|c| wanted(c));
            found.map(|c| c.copied).max().unwrap_or(0)
        };
        let unsafe_copy = newest(|c| c.is_password() || (c.is_done() && c.offered.is_none()));
        let unknown_copy = newest(|c| !c.is_done() && c.offered.is_none());
        let finished =
            |c: &mut Capture| c.may_hold(unsafe_copy) || (c.is_done() && !c.may_hold(unknown_copy));
        for capture in self.captures.extract_if(.., finished) {
            self.x.conn.destroy_window(capture.window)?;
            if capture.may_hold(unsafe_copy) {
                continue;
            }
            let Some(offered) = capture.offered else {
                continue;
            };
            self.saver.send(Job::Copied(Copied {
                copied: capture.copied,
                time: capture.time,
                at_start: capture.at_start,
                from_app: capture.from_app,
                password: offered.password,
                bare: offered.bare,
                cut_short: capture.cut_short,
                too_large: capture.too_large,
                formats: capture.formats,
            }))?;
        }
        Ok(())
    }

    fn act_on_deadlines(&mut self) -> Result<()> {
        let now = Instant::now();
        for capture in self.captures.iter_mut().filter(|c| c.deadline <= now) {
            capture.timed_out(&self.x)?;
        }
        self.finish_captures()?;
        self.transfers.drop_stuck(now);
        if let Some((_, time)) = self.emptied.take_if(|(at, _)| *at <= now) {
            let newest = self.newest;
            self.saver.send(Job::Emptied { newest, time })?;
        }
        Ok(())
    }

    fn put_back(&mut self) -> Result<()> {
        let mut signals = [0; 16];
        while matches!(self.saver.wake.read(&mut signals), Ok(1..)) {}
        while let Ok(loaded) = self.saver.results.try_recv() {
            match loaded {
                Loaded::PutBack(saved) if saved.newest != self.newest => {}
                // The X server ignores this if another app copied something after `time`.
                Loaded::PutBack(saved) => {
                    self.take_clipboard(saved.formats, saved.time)?;
                }
                Loaded::Pick {
                    formats,
                    picked,
                    mut app,
                } => {
                    self.make_way()?;
                    if self.take_clipboard(formats, x11rb::CURRENT_TIME)? {
                        let (untaken, taken_over) = channel();
                        self.untaken = self.on_wayland.then_some(untaken);
                        self.saver.send(Job::Picked {
                            copied: self.newest,
                            picked,
                            app,
                            taken_over,
                        })?;
                    } else {
                        let _ = app.write_all(b"no\n");
                    }
                }
            }
        }
        Ok(())
    }

    /// Ends what is still going on for earlier copies, so that:
    /// - none of them is read from the recorder itself
    /// - none of them is put back over the picked item
    fn make_way(&mut self) -> Result<()> {
        self.newest = now_micros().max(self.newest + 1);
        self.emptied = None;
        self.captures.iter_mut().for_each(Capture::supersede);
        self.finish_captures()
    }

    fn take_clipboard(&mut self, formats: Vec<Format>, time: Timestamp) -> Result<bool> {
        self.x
            .conn
            .set_selection_owner(self.window, self.x.clipboard, time)?;
        let taken = self.clipboard_owner()? == self.window;
        if taken {
            self.offer = Some(Offer::new(&self.x, formats)?);
        }
        Ok(taken)
    }

    fn clipboard_owner(&self) -> Result<Window> {
        let clipboard = self.x.clipboard;
        Ok(self.x.conn.get_selection_owner(clipboard)?.reply()?.owner)
    }
}
