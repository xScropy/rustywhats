//! Opens a copy of a database, upgrading it, and prints counts only.
use std::time::Instant;
fn main() -> rustywhats::store::Result<()> {
    let path = std::env::args().nth(1).expect("path of a copy");
    let started = Instant::now();
    let store = rustywhats::store::Store::open(path.as_ref())?;
    println!("opened in {:?}", started.elapsed());
    let started = Instant::now();
    let chats = store.chats()?;
    println!("{} chats in {:?}", chats.len(), started.elapsed());
    let started = Instant::now();
    let shown: usize = chats.iter().take(50).map(|c| store.page(c.id, None, 60).map_or(0, |p| p.len())).sum();
    println!("{shown} messages from 50 chats in {:?}", started.elapsed());
    Ok(())
}
