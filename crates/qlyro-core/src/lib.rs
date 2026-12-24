//! Storage, search, limits and privacy settings for Qlyro. It has no UI and no clipboard code.

use std::fs::DirBuilder;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;

mod clip;
mod search;
mod store;
mod transfer;
mod words;

pub use clip::{Clip, Format, Kind, TEXT, URI_LIST, only_text};
pub use search::{Hit, Search, SearchError, SearchOptions};
pub use store::{IgnoredApp, Item, Scope, Settings, Store, Tag, Theme, now_micros};
pub use transfer::{Export, TransferError};

/// Names inside `data_folder`.
pub const HISTORY_FILE: &str = "history.db";
/// Takes one line, `copy ID` or `copy-plain ID`, and answers `ok` once the item is on the clipboard.
pub const RECORDER_SOCKET: &str = "recorder.sock";
/// Another line for the socket, without an answer. The recorder looks at the settings again.
pub const SETTINGS_CHANGED: &str = "settings";

/// The folder of the history. Creates it if needed, for this person only.
pub fn data_folder() -> io::Result<PathBuf> {
    let folder = data_path()?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;
    Ok(folder)
}

/// The folder may not exist yet.
pub fn data_path() -> io::Result<PathBuf> {
    let folder = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home folder"))?;
    Ok(folder.join("qlyro"))
}
