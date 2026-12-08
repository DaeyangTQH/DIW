use serde::{Deserialize, Serialize};

/// Identity of a track as reported by the OS media session. Used both to detect
/// track changes and as the cache key for a lyrics lookup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackId {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
}

impl TrackId {
    pub fn is_empty(&self) -> bool {
        self.title.trim().is_empty()
    }

    /// Cache key. Duration is bucketed to whole seconds because players round it
    /// differently between sessions, which would otherwise miss the cache.
    pub fn cache_key(&self) -> String {
        format!(
            "{}\u{1}{}\u{1}{}",
            self.artist.trim().to_lowercase(),
            self.title.trim().to_lowercase(),
            self.duration_ms / 1000
        )
    }
}
