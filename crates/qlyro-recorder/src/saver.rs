use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use anyhow::Result;
use qlyro_core::{Format, Settings, Store, now_micros};
use qlyro_windows::Windows;
use x11rb::protocol::xproto::{Timestamp, Window};

use crate::history::{Copied, History, Picked, PutBack};

/// How long a changed setting can go unnoticed.
const MAX_WAIT: Duration = Duration::from_secs(60);
/// GNOME takes some milliseconds for this. Without an end, the app would wait for a GNOME that hangs.
const TAKE_OVER: Duration = Duration::from_secs(1);

pub enum Job {
    Started {
        copied: i64,
        /// The window that offers the copy.
        owner: Window,
        /// The programs that can have made it. The thread `programs` fills them in.
        programs: Vec<String>,
    },
    Copied(Copied),
    PasswordCopied(i64),
    Emptied {
        newest: i64,
        time: Timestamp,
    },
    /// The person picked an item in the app, which waits for an answer.
    Load {
        id: i64,
        plain: bool,
        app: UnixStream,
    },
    /// The picked item is on the clipboard since `copied`.
    Picked {
        copied: i64,
        picked: Picked,
        app: UnixStream,
        /// Its other end is dropped once Wayland apps can get the item too.
        taken_over: Receiver<()>,
    },
    /// The person changed the settings in the app.
    SettingsChanged,
}

/// Formats for the clipboard, read from the history.
pub enum Loaded {
    PutBack(PutBack),
    Pick {
        formats: Vec<Format>,
        picked: Picked,
        app: UnixStream,
    },
}

/// Does everything that can stall longer than the time between copies, on two threads:
///
/// - the first asks other processes for the program behind each copy
/// - the second does all disk work
pub struct Saver {
    pub jobs: Sender<Job>,
    pub results: Receiver<Loaded>,
    /// Readable when `results` has something.
    pub wake: UnixStream,
    max_copy_mb: Arc<AtomicU32>,
}

impl Saver {
    pub fn start(store: Store) -> Result<Self> {
        let (jobs, unnamed) = channel();
        let (named, inbox) = channel();
        let (outbox, results) = channel();
        let (wake, waker) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        let max_copy_mb = Arc::new(AtomicU32::new(store.settings()?.max_copy_mb));
        let limit = max_copy_mb.clone();
        let windows = Arc::new(Windows::connect()?);
        watch_windows(&windows, &store.settings()?);
        let names = windows.clone();
        std::thread::Builder::new()
            .name("programs".into())
            .spawn(move || name_programs(&names, unnamed, named))?;
        std::thread::Builder::new()
            .name("saver".into())
            .spawn(move || run(History::new(store), inbox, outbox, waker, &limit, &windows))?;
        Ok(Self {
            jobs,
            results,
            wake,
            max_copy_mb,
        })
    }

    pub fn send(&self, job: Job) -> Result<()> {
        let sent = self.jobs.send(job);
        sent.map_err(|_| anyhow::anyhow!("the saving thread stopped"))
    }

    pub fn max_copy_bytes(&self) -> usize {
        self.max_copy_mb.load(Ordering::Relaxed) as usize * 1_000_000
    }
}

fn name_programs(windows: &Windows, jobs: Receiver<Job>, named: Sender<Job>) {
    for mut job in jobs {
        if let Job::Started {
            owner, programs, ..
        } = &mut job
        {
            *programs = windows.copied_by(*owner);
        }
        if named.send(job).is_err() {
            return;
        }
    }
}

fn watch_windows(windows: &Windows, settings: &Settings) {
    if let Err(error) = windows.watch(!settings.ignored.is_empty()) {
        eprintln!("cannot tell which app is active: {error:#}");
    }
}

fn run(
    mut history: History,
    jobs: Receiver<Job>,
    results: Sender<Loaded>,
    mut waker: UnixStream,
    max_copy_mb: &AtomicU32,
    windows: &Windows,
) {
    loop {
        let wait = history.store.clear_when_due(now_micros());
        let wait = wait.unwrap_or_else(|error| {
            eprintln!("cannot run the timed clear: {error}");
            None
        });
        if let Ok(settings) = history.store.settings() {
            max_copy_mb.store(settings.max_copy_mb, Ordering::Relaxed);
            watch_windows(windows, &settings);
        }
        let result = match jobs.recv_timeout(wait.unwrap_or(MAX_WAIT).min(MAX_WAIT)) {
            Ok(Job::Started {
                copied, programs, ..
            }) => history.started(copied, &programs).map(|()| None),
            Ok(Job::Copied(copy)) => history.copied(copy).map(|back| back.map(Loaded::PutBack)),
            Ok(Job::PasswordCopied(copied)) => history.password_copied(copied).map(|()| None),
            Ok(Job::Emptied { newest, time }) => {
                let back = history.emptied(newest, time);
                back.map(|back| back.map(Loaded::PutBack))
            }
            Ok(Job::Load { id, plain, app }) => load(&history, id, plain, app),
            Ok(Job::Picked {
                copied,
                picked,
                mut app,
                taken_over,
            }) => {
                let saved = history.picked(copied, picked);
                let _ = taken_over.recv_timeout(TAKE_OVER);
                // The answer comes last, so that the app's next step starts from this item.
                let _ = app.write_all(b"ok\n");
                saved.map(|()| None)
            }
            Ok(Job::SettingsChanged) | Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match result {
            Ok(Some(loaded)) => {
                if results.send(loaded).is_err() || waker.write_all(&[1]).is_err() {
                    return;
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("cannot save or read a copy: {error}"),
        }
    }
}

fn load(history: &History, id: i64, plain: bool, mut app: UnixStream) -> Result<Option<Loaded>> {
    let Some((formats, picked)) = history.load(id, plain)? else {
        let _ = app.write_all(b"gone\n");
        return Ok(None);
    };
    Ok(Some(Loaded::Pick {
        formats,
        picked,
        app,
    }))
}
