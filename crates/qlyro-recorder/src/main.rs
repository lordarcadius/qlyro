//! Records every copy into the Qlyro history, and puts a copy back when its app closes.

mod capture;
mod formats;
mod history;
mod offer;
mod recorder;
mod requests;
mod saver;
mod x;

use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;

use anyhow::{Context, Result, bail};
use qlyro_core::{HISTORY_FILE, Store, data_folder};

fn main() -> Result<()> {
    let folder = data_folder().context("no home folder")?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .with_context(|| format!("cannot create {}", folder.display()))?;
    let lock = File::create(folder.join("recorder.lock"))?;
    if lock.try_lock().is_err() {
        bail!("the recorder is already running");
    }
    let mut store = Store::open(&folder.join(HISTORY_FILE)).context("cannot open the history")?;
    let boot_id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    store.clear_after_reboot(boot_id.trim())?;
    store.purge_removed()?;
    let newest = store.recent(1)?.first().map_or(0, |item| item.copied);
    let saver = saver::Saver::start(store)?;
    requests::listen(&folder, saver.jobs.clone())?;
    recorder::Recorder::new(saver, newest)?.run()
}
