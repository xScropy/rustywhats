//! The call screen with a pretend connection. Nothing is sent, no sound is
//! made and the microphone stays off.
//!
//!     cargo run --no-default-features --example call_check -- in|out

use std::sync::Mutex;
use std::time::{Instant, SystemTime};

use rustywhats::link::{Backend, Call, Command, Notify, Phase, Pictures, State, Update};
use rustywhats::live_video::pattern;
use rustywhats::store::Store;
use rustywhats::store::calls::{NewCall, Outcome};
use rustywhats::ui::app::{Options, run};

const SARA: &str = "966500000001@s.whatsapp.net";

fn now() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs() as i64)
}

struct Pretend(Notify, Mutex<Call>);

impl Pretend {
    fn show(&self, change: impl FnOnce(&mut Call)) {
        let mut call = self.1.lock().unwrap();
        change(&mut call);
        (self.0)(Update::Call(call.clone()));
    }
}

impl Backend for Pretend {
    fn send(&self, command: Command) {
        match command {
            Command::Call { .. } => self.show(|call| (call.incoming, call.phase) = (false, Phase::Ringing)),
            Command::Answer { video, .. } => {
                self.show(|call| call.phase = Phase::Active { since: now() - 83 });
                if video {
                    self.send(Command::Camera(true));
                }
            }
            Command::Camera(on) => {
                (self.0)(Update::Pictures(Pictures { mine: on, theirs: on, asked: !on, screen: false }));
                if on {
                    (self.0)(Update::Picture { mine: true, from: None, picture: pattern(320, 180, 3).picture(0, 1, true) });
                    (self.0)(Update::Picture { mine: false, from: None, picture: pattern(640, 360, 9).picture(1, 1, false) });
                }
            }
            Command::HangUp { .. } => self.show(|call| call.phase = Phase::Ended("Call ended".into())),
            _ => {}
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let incoming = std::env::args().any(|argument| argument == "in");
    let mut store = Store::in_memory()?;
    store.use_account("966500000004@s.whatsapp.net")?;
    store.set_contact(SARA, Some("سارة أحمد"), None)?;
    store.open_person(SARA)?;
    let outcomes = [Outcome::Answered, Outcome::Missed, Outcome::NoAnswer, Outcome::Declined, Outcome::Elsewhere];
    for (at, outcome) in outcomes.into_iter().enumerate() {
        let (time, incoming) = (now() - 40_000 * at as i64, outcome != Outcome::NoAnswer);
        let call = NewCall { id: at.to_string(), jid: SARA.into(), incoming, video: at == 1, time, seconds: 754, outcome };
        store.log_call(&call)?;
    }
    let options = Options {
        connect: Some(Box::new(move |_, notify| {
            notify(Update::State(State::Online));
            let video = std::env::args().any(|argument| argument == "video");
            let call = Call { id: "x".into(), jid: SARA.into(), incoming, video, phase: Phase::Ringing };
            if incoming {
                notify(Update::Call(call.clone()));
            }
            Ok(Box::new(Pretend(notify, Mutex::new(call))))
        })),
        folder: std::env::temp_dir(),
        tone: true,
        demo: false,
        measure: false,
        tray: false,
        accounts: None,
        place: None,
        started: Instant::now(),
    };
    run(store, options)?;
    Ok(())
}
