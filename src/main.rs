#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::time::Instant;

use rustywhats::accounts::Accounts;
use rustywhats::link::Connect;
use rustywhats::store::Store;
use rustywhats::ui::app::{End, Options, run, show_running_copy};

struct Arguments {
    demo: bool,
    measure: bool,
    folder: PathBuf,
}

/// The program was called Mirsal before. Whoever linked a phone then keeps
/// using that folder, and need not link again.
fn usual_folder(base: &std::path::Path) -> PathBuf {
    let (now, before) = (base.join("RustyWhats"), base.join("Mirsal"));
    if !now.exists() && before.join("chats.db").exists() { before } else { now }
}

fn arguments() -> Result<Arguments, String> {
    let (mut demo, mut measure, mut folder) = (false, false, None);
    let mut given = std::env::args_os().skip(1);
    while let Some(argument) = given.next() {
        match argument.to_str() {
            Some("--demo") => demo = true,
            Some("--measure") => measure = true,
            Some("--data-dir") => {
                folder = Some(given.next().ok_or("--data-dir needs a folder")?.into());
            }
            _ => return Err(format!("unknown option {}", argument.display())),
        }
    }
    let folder = match folder {
        Some(folder) => folder,
        None => {
            let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
            usual_folder(&PathBuf::from(base))
        }
    };
    Ok(Arguments { demo, measure, folder })
}

#[cfg(feature = "net")]
fn connection(folder: PathBuf) -> Option<Connect> {
    Some(Box::new(move |worker, notify| {
        Ok(Box::new(rustywhats::net::Net::start(worker, folder, notify)?))
    }))
}

#[cfg(not(feature = "net"))]
fn connection(_: PathBuf) -> Option<Connect> {
    None
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let started = Instant::now();
    let Arguments { demo, measure, folder } = arguments()?;
    std::fs::create_dir_all(&folder)?;
    // Two copies would fight over one session, and WhatsApp would drop both.
    let lock = std::fs::File::create(folder.join("mirsal.lock"))?;
    if lock.try_lock().is_err() {
        show_running_copy();
        return Ok(());
    }
    if demo {
        // Demo chats never share a file with real ones.
        let store = Store::open(&folder.join("demo.db"))?;
        let options =
            Options { connect: None, folder, tone: false, demo, measure, tray: false, accounts: None, place: None, started };
        run(store, options)?;
        return Ok(());
    }
    let mut accounts = Accounts::load(folder);
    let mut place = None;
    loop {
        let folder = accounts.folder();
        std::fs::create_dir_all(&folder)?;
        let options = Options {
            connect: connection(folder.clone()),
            tone: false,
            demo,
            measure,
            tray: true,
            accounts: Some(accounts),
            place,
            started,
            folder: folder.clone(),
        };
        // The previous account is fully closed by the time this returns.
        match run(Store::open(&folder.join("chats.db"))?, options)? {
            End::Quit => return Ok(()),
            End::Change { accounts: next, place: last } => {
                accounts = next;
                accounts.tidy();
                accounts.save()?;
                place = Some(last);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_folder_from_before_the_new_name_goes_on_being_used() {
        let base = std::env::temp_dir().join(format!("rustywhats-folder-{}", std::process::id()));
        let before = base.join("Mirsal");
        assert_eq!(super::usual_folder(&base), base.join("RustyWhats"));
        std::fs::create_dir_all(&before).unwrap();
        std::fs::write(before.join("chats.db"), "").unwrap();
        assert_eq!(super::usual_folder(&base), before);
        std::fs::create_dir_all(base.join("RustyWhats")).unwrap();
        assert_eq!(super::usual_folder(&base), base.join("RustyWhats"));
        let _ = std::fs::remove_dir_all(base);
    }
}
