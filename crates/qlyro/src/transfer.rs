//! Export and import away from the threads that the windows need meanwhile.

use std::path::Path;

use async_channel::Sender;
use gtk::gio;
use qlyro_core::{Export, Settings, Store, TransferError};

type Result<T> = std::result::Result<T, TransferError>;

/// Runs `job` on another thread. An error comes back as words for the person.
pub async fn run<T: Send + 'static>(
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> std::result::Result<T, String> {
    match gio::spawn_blocking(job).await {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(_) => Err("Something went wrong inside Qlyro.".into()),
    }
}

pub fn export(history: &Path, file: &Path) -> Result<()> {
    Store::open(history)?.export(file)
}

/// Also returns the settings with the limits that the new items need, if those are higher.
pub fn open(history: &Path, file: &Path) -> Result<(Export, Option<Settings>)> {
    let export = Export::open(file)?;
    let higher = export.higher_limits(&Store::open(history)?)?;
    Ok((export, higher))
}

pub fn import(history: &Path, export: &Export, progress: &Sender<usize>) -> Result<usize> {
    export.import(&mut Store::open(history)?, |done| {
        let _ = progress.try_send(done);
    })
}
