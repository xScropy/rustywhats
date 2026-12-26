//! Times the database with 100,000 made-up messages.
//!
//!     cargo run --release --no-default-features --example store_bench

use std::time::Instant;

use rustywhats::store::{Store, demo};

fn main() -> rustywhats::store::Result<()> {
    let folder = std::env::temp_dir().join(format!("rustywhats-bench-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("temporary folder");
    let path = folder.join("bench.db");
    let timed = |name: &str, started: Instant| {
        println!("{name:28} {:8.2} ms", started.elapsed().as_secs_f64() * 1000.0);
    };
    {
        let mut store = Store::open(&path)?;
        let started = Instant::now();
        demo::fill(&mut store, 200, 100_000, 1_800_000_000)?;
        timed("write 100,000 messages", started);
    }
    let started = Instant::now();
    let store = Store::open(&path)?;
    let chats = store.chats()?;
    timed("open and list 200 chats", started);
    let started = Instant::now();
    let page = store.page(chats[0].id, None, 60)?;
    timed("newest 60 messages", started);
    let started = Instant::now();
    store.page(chats[0].id, page.first().map(|m| m.cursor()), 60)?;
    timed("next 60 messages", started);
    for query in ["المدينه", "الاجتماع", "budget"] {
        let started = Instant::now();
        let found = store.search(query, 50)?.len();
        timed(&format!("search ({found} shown)"), started);
    }
    drop(store);
    std::fs::remove_dir_all(&folder).expect("remove temporary folder");
    Ok(())
}
