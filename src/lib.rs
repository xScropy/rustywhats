//! RustyWhats: a light, native Windows messaging client.

pub mod accounts;
pub mod audio;
pub mod link;
#[cfg(feature = "net")]
pub mod net;
pub mod live_video;
pub mod mark;
pub mod spelling;
pub mod sticker;
pub mod store;
pub mod text;
pub mod ui;
pub mod video;
