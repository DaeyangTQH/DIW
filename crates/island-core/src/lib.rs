//! Platform-independent state for the island: track identity, a playback clock
//! that survives sparse position updates, and LRC parsing.

pub mod lrc;
pub mod playback;
pub mod track;

pub use lrc::{Lyrics, LyricLine};
pub use playback::Playback;
pub use track::TrackId;
