//! Changes the history and asks the recorder for the clipboard, on its own thread.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, bail};
use qlyro_core::{HISTORY_FILE, Item, RECORDER_SOCKET, SETTINGS_CHANGED, Settings, Store};

/// A large picture takes the recorder a moment to read.
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Writer {
    pub store: Store,
    folder: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copied {
    Yes,
    /// The item was deleted meanwhile.
    Gone,
    NoRecorder,
}

pub enum Step {
    To {
        item: Item,
        /// Counted from the newest item.
        place: i64,
        count: i64,
    },
    End,
    Failed(Copied),
}

impl Writer {
    pub fn open(folder: PathBuf) -> Result<Self> {
        let mut store = Store::open(&folder.join(HISTORY_FILE))?;
        store.purge_removed()?;
        Ok(Self { store, folder })
    }

    /// Returns the settings after the change. Items over lower limits go at once.
    pub fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) -> Result<Settings> {
        let mut settings = self.store.settings()?;
        change(&mut settings);
        self.store.save_settings(&settings)?;
        // Without the recorder there is nobody to tell.
        if let Ok(mut recorder) = UnixStream::connect(self.folder.join(RECORDER_SOCKET)) {
            recorder.write_all(format!("{SETTINGS_CHANGED}\n").as_bytes())?;
        }
        Ok(settings)
    }

    pub fn copy(&self, id: i64, plain: bool) -> Result<Copied> {
        let Ok(mut recorder) = UnixStream::connect(self.folder.join(RECORDER_SOCKET)) else {
            return Ok(Copied::NoRecorder);
        };
        recorder.set_read_timeout(Some(PATIENCE))?;
        let command = if plain { "copy-plain" } else { "copy" };
        recorder.write_all(format!("{command} {id}\n").as_bytes())?;
        let mut answer = String::new();
        recorder.read_to_string(&mut answer)?;
        match answer.trim_end() {
            "ok" => Ok(Copied::Yes),
            "gone" => Ok(Copied::Gone),
            other => bail!("the recorder answered {other:?}"),
        }
    }

    /// Copies the item next to the one on the clipboard.
    pub fn step(&self, older: bool) -> Result<Step> {
        let current = self.store.current()?;
        let Some(item) = self.store.neighbour(current, older)? else {
            return Ok(Step::End);
        };
        match self.copy(item.id, false)? {
            Copied::Yes => {
                let (place, count) = self.store.position(item.copied)?;
                Ok(Step::To { item, place, count })
            }
            failed => Ok(Step::Failed(failed)),
        }
    }
}
