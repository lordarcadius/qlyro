use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::{Context, Result};
use qlyro_core::{RECORDER_SOCKET, SETTINGS_CHANGED};

use crate::saver::Job;

/// How long the app may take to send its line.
const PATIENCE: Duration = Duration::from_secs(1);

/// Takes the app's requests on their own thread, and hands them to the saver.
pub fn listen(folder: &Path, jobs: Sender<Job>) -> Result<()> {
    let path = folder.join(RECORDER_SOCKET);
    match fs::remove_file(&path) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let listener = UnixListener::bind(&path).context("cannot listen for the app")?;
    std::thread::Builder::new()
        .name("requests".into())
        .spawn(move || {
            for app in listener.incoming().flatten() {
                if let Some(job) = read(app)
                    && jobs.send(job).is_err()
                {
                    return;
                }
            }
        })?;
    Ok(())
}

fn read(mut app: UnixStream) -> Option<Job> {
    app.set_read_timeout(Some(PATIENCE)).ok()?;
    let mut line = String::new();
    BufReader::new(&app).read_line(&mut line).ok()?;
    if line.trim_end() == SETTINGS_CHANGED {
        return Some(Job::SettingsChanged);
    }
    let (command, id) = line.trim_end().split_once(' ')?;
    let plain = match command {
        "copy" => false,
        "copy-plain" => true,
        _ => {
            let _ = app.write_all(b"unknown\n");
            return None;
        }
    };
    let id = id.parse().ok()?;
    Some(Job::Load { id, plain, app })
}
