//! Shows the linking screen with a made-up code, without any network.
//!
//!     cargo run --no-default-features --example link_check

use std::time::Instant;

use rustywhats::link::{Backend, Command, State, Update};
use rustywhats::store::Store;
use rustywhats::ui::app::{Options, run};

struct Pretend(rustywhats::link::Notify);

impl Backend for Pretend {
    fn send(&self, command: Command) {
        if matches!(command, Command::NewCode) {
            (self.0)(Update::State(code()));
        }
    }
}

fn code() -> State {
    // As long as a real one, so the drawing is tested at its real density.
    State::Link { code: format!("2@{}", "RustyWhatsTestOnlyNotARealCode0123456789".repeat(6)) }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let expired = std::env::args().any(|argument| argument == "--expired");
    run(
        Store::in_memory()?,
        Options {
            connect: Some(Box::new(move |_, notify| {
                notify(Update::State(if expired { State::LinkExpired } else { code() }));
                Ok(Box::new(Pretend(notify)))
            })),
            folder: std::env::temp_dir(),
            tone: true,
            demo: false,
            measure: false,
            tray: false,
            accounts: None,
            place: None,
            started: Instant::now(),
        },
    )?;
    Ok(())
}
