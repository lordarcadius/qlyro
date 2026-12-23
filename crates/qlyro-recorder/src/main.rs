//! Records every copy into the Qlyro history, and puts a copy back when its app closes.

mod capture;
mod formats;
mod history;
mod offer;
mod recorder;
mod saver;
mod x;

use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use qlyro_core::Store;

fn main() -> Result<()> {
    let folder = data_folder()?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .with_context(|| format!("cannot create {}", folder.display()))?;
    let lock = File::create(folder.join("recorder.lock"))?;
    if lock.try_lock().is_err() {
        bail!("the recorder is already running");
    }
    let mut store = Store::open(&folder.join("history.db")).context("cannot open the history")?;
    let boot_id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    store.clear_after_reboot(boot_id.trim())?;
    let newest = store.recent(1)?.first().map_or(0, |item| item.copied);
    recorder::Recorder::new(saver::Saver::start(store)?, newest)?.run()
}

fn data_folder() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
        .context("no home folder")?;
    Ok(base.join("qlyro"))
}

fn now_micros() -> i64 {
    let since_1970 = SystemTime::now().duration_since(UNIX_EPOCH);
    since_1970.map_or(0, |time| time.as_micros() as i64)
}
