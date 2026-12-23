use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use anyhow::Result;
use qlyro_core::Store;
use x11rb::protocol::xproto::Timestamp;

use crate::history::{Copied, History, PutBack};
use crate::now_micros;

/// How long a changed setting can go unnoticed.
const MAX_WAIT: Duration = Duration::from_secs(60);

pub enum Job {
    Started(i64),
    Copied(Copied),
    PasswordCopied(i64),
    Emptied { newest: i64, time: Timestamp },
}

/// Does all disk work on its own thread, because it can stall longer than the time between copies.
pub struct Saver {
    jobs: Sender<Job>,
    pub results: Receiver<PutBack>,
    /// Readable when `results` has something.
    pub wake: UnixStream,
    max_copy_mb: Arc<AtomicU32>,
}

impl Saver {
    pub fn start(store: Store) -> Result<Self> {
        let (jobs, inbox) = channel();
        let (outbox, results) = channel();
        let (wake, waker) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        let max_copy_mb = Arc::new(AtomicU32::new(store.settings()?.max_copy_mb));
        let limit = max_copy_mb.clone();
        std::thread::Builder::new()
            .name("saver".into())
            .spawn(move || run(History::new(store), inbox, outbox, waker, &limit))?;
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

fn run(
    mut history: History,
    jobs: Receiver<Job>,
    results: Sender<PutBack>,
    mut waker: UnixStream,
    max_copy_mb: &AtomicU32,
) {
    loop {
        let wait = history.store.clear_when_due(now_micros());
        let wait = wait.unwrap_or_else(|error| {
            eprintln!("cannot run the timed clear: {error}");
            None
        });
        if let Ok(settings) = history.store.settings() {
            max_copy_mb.store(settings.max_copy_mb, Ordering::Relaxed);
        }
        let result = match jobs.recv_timeout(wait.unwrap_or(MAX_WAIT).min(MAX_WAIT)) {
            Ok(Job::Started(copied)) => history.started(copied).map(|()| None),
            Ok(Job::Copied(copy)) => history.copied(copy),
            Ok(Job::PasswordCopied(copied)) => history.password_copied(copied).map(|()| None),
            Ok(Job::Emptied { newest, time }) => history.emptied(newest, time),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        match result {
            Ok(Some(put_back)) => {
                if results.send(put_back).is_err() || waker.write_all(&[1]).is_err() {
                    return;
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("cannot save or read a copy: {error}"),
        }
    }
}
