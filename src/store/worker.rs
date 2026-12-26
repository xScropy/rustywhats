//! Runs a [`Store`] on its own thread, so callers never wait for the disk.

use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use super::Store;

type Job = Box<dyn FnOnce(&mut Store) + Send>;

pub struct Worker {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(mut store: Store) -> std::io::Result<Self> {
        let (jobs, queue) = channel::<Job>();
        let thread = std::thread::Builder::new().name("store".into()).spawn(move || {
            for job in queue {
                job(&mut store);
            }
        })?;
        Ok(Self { jobs: Some(jobs), thread: Some(thread) })
    }

    /// Queues work; jobs run one at a time, in order.
    pub fn run(&self, job: impl FnOnce(&mut Store) + Send + 'static) {
        if let Some(jobs) = &self.jobs {
            // Fails only if the thread is gone, when nothing can be saved anyway.
            let _ = jobs.send(Box::new(job));
        }
    }
}

impl Drop for Worker {
    /// Finishes queued work before the program exits.
    fn drop(&mut self) {
        self.jobs.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
