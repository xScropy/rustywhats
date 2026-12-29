//! The WhatsApp connection. Everything that touches the `whatsapp-rust`
//! library is in this folder.

mod call_video;
mod calls;
mod chats;
mod community;
mod convert;
mod diary;
mod files;
mod groups;
mod labels;
mod later;
mod polls;
mod preview;
mod session;
mod statuses;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::link::{Backend, Command, Notify};
use crate::store::worker::Worker;

pub struct Net {
    commands: UnboundedSender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Net {
    pub fn start(worker: Arc<Worker>, folder: PathBuf, notify: Notify) -> std::io::Result<Self> {
        let (commands, receiver) = unbounded_channel();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .thread_name("net")
            .enable_all()
            .build()?;
        let thread = std::thread::Builder::new()
            .name("net".into())
            .spawn(move || runtime.block_on(session::run(worker, folder, notify, receiver)))?;
        Ok(Self { commands, thread: Some(thread) })
    }
}

impl Backend for Net {
    fn send(&self, command: Command) {
        // Fails only when the connection has already stopped.
        let _ = self.commands.send(command);
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        self.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
