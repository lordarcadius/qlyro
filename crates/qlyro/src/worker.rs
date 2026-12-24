//! Threads for everything that could make the window wait.

use std::sync::mpsc;

use anyhow::Result;

type Job<S> = Box<dyn FnOnce(&mut S) + Send>;

/// A thread that owns `S` and does jobs with it, one after another.
pub struct Worker<S> {
    jobs: mpsc::Sender<Job<S>>,
}

impl<S: 'static> Worker<S> {
    /// Ends the app when `open` fails, because nothing works without the history.
    pub fn start(name: &str, open: impl FnOnce() -> Result<S> + Send + 'static) -> Result<Self> {
        let (jobs, received) = mpsc::channel::<Job<S>>();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut state = open().unwrap_or_else(|error| {
                    eprintln!("qlyro: {error:#}");
                    std::process::exit(1);
                });
                for job in received {
                    job(&mut state);
                }
            })?;
        Ok(Self { jobs })
    }

    /// Returns `None` after an error, which goes to the log.
    pub async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut S) -> Result<T> + Send + 'static,
    ) -> Option<T> {
        let (done, result) = async_channel::bounded(1);
        self.jobs
            .send(Box::new(move |state| {
                let _ = done.send_blocking(job(state));
            }))
            .ok()?;
        result
            .recv()
            .await
            .ok()?
            .inspect_err(|error| eprintln!("qlyro: {error:#}"))
            .ok()
    }
}
