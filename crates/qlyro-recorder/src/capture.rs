use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::Result;
use qlyro_core::{Format, TEXT};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{Atom, ConnectionExt as _, Timestamp, Window};

use crate::formats::{Offered, Wanted, to_utf8};
use crate::x::X;

/// A source that sends nothing for this long is treated as stuck.
const PATIENCE: Duration = Duration::from_secs(10);

/// Reads the formats of one copy, one after the other, without blocking other captures.
pub struct Capture {
    pub copied: i64,
    pub time: Timestamp,
    pub at_start: bool,
    pub from_app: bool,
    pub window: Window,
    pub offered: Option<Offered>,
    pub formats: Vec<Format>,
    /// Some of the formats it offered were not read.
    pub cut_short: bool,
    /// Its main content is over the size limit.
    pub too_large: bool,
    pub deadline: Instant,
    max_bytes: usize,
    current: Option<Wanted>,
    waiting: VecDeque<Wanted>,
    partial: Option<Vec<u8>>,
    /// Its content was still to come when a newer copy took the clipboard.
    doubtful: bool,
    done: bool,
}

impl Capture {
    pub fn start(
        x: &X,
        copied: i64,
        time: Timestamp,
        at_start: bool,
        from_app: bool,
        max_bytes: usize,
    ) -> Result<Self> {
        let window = x.window()?;
        x.request(window, x.targets, time)?;
        Ok(Self {
            copied,
            time,
            at_start,
            from_app,
            window,
            offered: None,
            formats: Vec::new(),
            cut_short: false,
            too_large: false,
            deadline: Instant::now() + PATIENCE,
            max_bytes,
            current: None,
            waiting: VecDeque::new(),
            partial: None,
            doubtful: false,
            done: false,
        })
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Another copy took the clipboard, and a new answer may hold that copy's content:
    /// - a transfer that already started continues
    /// - the main content is still awaited, but it is doubtful
    /// - anything else is given up
    pub fn supersede(&mut self) {
        self.cut_short |= !self.waiting.is_empty();
        self.waiting.clear();
        if self.current.is_none() {
            self.done = true;
        } else if self.partial.is_none() {
            if self.formats.is_empty() {
                self.doubtful = true;
            } else {
                self.cut_short = true;
                self.done = true;
            }
        }
    }

    /// Whether this can hold the content of the copy `newer` instead of its own.
    pub fn may_hold(&self, newer: i64) -> bool {
        self.doubtful && self.copied < newer
    }

    pub fn is_password(&self) -> bool {
        self.offered
            .as_ref()
            .is_some_and(|offered| offered.password)
    }

    /// The source answered a request. `accepted` is false when it refused.
    pub fn answered(&mut self, x: &mut X, accepted: bool) -> Result<()> {
        if !accepted {
            return self.refused(x);
        }
        self.deadline = Instant::now() + PATIENCE;
        let (kind, data) = x.take_property(self.window)?;
        if kind == x.incr {
            self.partial = Some(Vec::new());
            return Ok(());
        }
        self.received(x, data)
    }

    /// The source wrote the next part of a large transfer.
    pub fn part_arrived(&mut self, x: &mut X) -> Result<()> {
        let Some(mut partial) = self.partial.take() else {
            return Ok(());
        };
        self.deadline = Instant::now() + PATIENCE;
        let (_, part) = x.take_property(self.window)?;
        if part.is_empty() {
            return self.received(x, partial);
        }
        partial.extend_from_slice(&part);
        if partial.len() > self.room() {
            return self.too_large(x);
        }
        self.partial = Some(partial);
        Ok(())
    }

    pub fn timed_out(&mut self, x: &X) -> Result<()> {
        if self.current.is_none() {
            self.done = true;
            return Ok(());
        }
        self.cut_short = true;
        self.leave_transfer(x)?;
        self.ask_next(x)
    }

    fn refused(&mut self, x: &X) -> Result<()> {
        if self.offered.is_none() {
            let target = x.atom("UTF8_STRING")?;
            return self.formats_known(x, &[("UTF8_STRING".into(), target)]);
        }
        self.ask_next(x)
    }

    fn received(&mut self, x: &mut X, data: Vec<u8>) -> Result<()> {
        let Some(current) = self.current.take() else {
            let mut names = Vec::new();
            for atom in data.as_chunks().0 {
                let atom = Atom::from_ne_bytes(*atom);
                if let Some(name) = x.name(atom)? {
                    names.push((name, atom));
                }
            }
            return self.formats_known(x, &names);
        };
        if data.len() > self.room() {
            self.current = Some(current);
            return self.too_large(x);
        }
        if !data.is_empty() {
            let is_text = current.name == TEXT;
            self.formats.push(Format {
                name: current.name,
                data: if is_text { to_utf8(data) } else { data },
            });
        }
        self.ask_next(x)
    }

    fn formats_known(&mut self, x: &X, names: &[(String, Atom)]) -> Result<()> {
        let mut offered = Offered::new(names);
        self.waiting = std::mem::take(&mut offered.wanted).into();
        if offered.password {
            // Its content is needed to recognise it later. Nothing else is.
            self.waiting
                .retain(|w| w.name == TEXT || w.name.starts_with("image/"));
        }
        self.offered = Some(offered);
        self.ask_next(x)
    }

    fn ask_next(&mut self, x: &X) -> Result<()> {
        self.current = None;
        while let Some(next) = self.waiting.pop_front() {
            if self.formats.iter().any(|f| f.name == next.name) {
                continue;
            }
            x.request(self.window, next.target, self.time)?;
            self.deadline = Instant::now() + PATIENCE;
            self.current = Some(next);
            return Ok(());
        }
        self.done = true;
        Ok(())
    }

    fn too_large(&mut self, x: &X) -> Result<()> {
        if self.formats.is_empty() {
            eprintln!("skipped a copy larger than {} bytes", self.max_bytes);
            self.waiting.clear();
            self.too_large = true;
        } else {
            self.cut_short = true;
        }
        self.leave_transfer(x)?;
        self.ask_next(x)
    }

    fn room(&self) -> usize {
        let used: usize = self.formats.iter().map(|f| f.data.len()).sum();
        self.max_bytes.saturating_sub(used)
    }

    /// Moves to a new window, so that late data of the old transfer cannot mix into the next one.
    fn leave_transfer(&mut self, x: &X) -> Result<()> {
        x.conn.destroy_window(self.window)?;
        self.window = x.window()?;
        self.partial = None;
        x.conn.flush()?;
        Ok(())
    }
}
