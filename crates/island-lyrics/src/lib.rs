//! Synced lyrics lookup against LRCLIB (<https://lrclib.net>), which needs no
//! API key. Results are cached in memory by track so a lookup happens once per
//! song rather than once per poll.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result};
use island_core::{Lyrics, TrackId};
use serde::Deserialize;

const API: &str = "https://lrclib.net/api";

/// LRCLIB asks clients to identify themselves and link back to the project.
const USER_AGENT: &str = concat!(
    "windows-dynamic-island/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/)"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Timestamped lyrics, ready to follow along with.
    Synced(Lyrics),
    /// Only an unsynced block of text was available.
    Plain(String),
    /// LRCLIB knows the track and says it has no vocals.
    Instrumental,
    /// Nothing matched; do not ask again for this track.
    Missing,
}

pub struct LyricsClient {
    http: reqwest::blocking::Client,
    cache: HashMap<String, Outcome>,
}

impl LyricsClient {
    pub fn new() -> Result<Self> {
        Ok(Self {
            http: reqwest::blocking::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(10))
                .build()
                .context("building the HTTP client")?,
            cache: HashMap::new(),
        })
    }

    /// Cached lookup. A `Missing` result is cached too, so a track without
    /// lyrics costs one request per run instead of one per poll.
    pub fn get(&mut self, track: &TrackId) -> Result<&Outcome> {
        let key = track.cache_key();
        if !self.cache.contains_key(&key) {
            let outcome = self.fetch(track)?;
            self.cache.insert(key.clone(), outcome);
        }
        Ok(&self.cache[&key])
    }

    fn fetch(&self, track: &TrackId) -> Result<Outcome> {
        // The exact-match endpoint is cheap and authoritative when the player's
        // metadata is clean, which it is for Spotify and most desktop players.
        let mut found = self.get_exact(track)?;

        // Browsers report a single messy title and no artist, so the exact
        // lookup misses; search is the fallback for those.
        if found.is_none() {
            found = self.search(track)?;
        }

        Ok(match found {
            None => Outcome::Missing,
            Some(r) if r.instrumental => Outcome::Instrumental,
            Some(r) => match r.synced_lyrics.filter(|s| !s.trim().is_empty()) {
                Some(lrc) => Outcome::Synced(Lyrics::parse(&lrc)),
                None => match r.plain_lyrics.filter(|s| !s.trim().is_empty()) {
                    Some(text) => Outcome::Plain(text),
                    None => Outcome::Missing,
                },
            },
        })
    }

    fn get_exact(&self, track: &TrackId) -> Result<Option<Record>> {
        if track.artist.trim().is_empty() {
            return Ok(None);
        }
        let mut query: Vec<(&str, String)> = vec![
            ("artist_name", track.artist.clone()),
            ("track_name", track.title.clone()),
        ];
        if !track.album.trim().is_empty() {
            query.push(("album_name", track.album.clone()));
        }
        if track.duration_ms > 0 {
            query.push(("duration", (track.duration_ms / 1000).to_string()));
        }

        let res = self
            .http
            .get(format!("{API}/get"))
            .query(&query)
            .send()
            .context("GET /api/get")?;

        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(res.error_for_status()?.json().context("decoding /api/get")?))
    }

    fn search(&self, track: &TrackId) -> Result<Option<Record>> {
        let query = if track.artist.trim().is_empty() {
            vec![("q", track.title.clone())]
        } else {
            vec![
                ("track_name", track.title.clone()),
                ("artist_name", track.artist.clone()),
            ]
        };

        let hits: Vec<Record> = self
            .http
            .get(format!("{API}/search"))
            .query(&query)
            .send()
            .context("GET /api/search")?
            .error_for_status()?
            .json()
            .context("decoding /api/search")?;

        Ok(pick_best(hits, track.duration_ms))
    }
}

/// Prefer a synced result whose length is closest to what the player reports;
/// a large mismatch usually means a different edit of the song, whose timings
/// would drift further and further out as it plays.
fn pick_best(hits: Vec<Record>, duration_ms: u64) -> Option<Record> {
    let target = (duration_ms / 1000) as i64;
    hits.into_iter()
        .filter(|r| target == 0 || (r.duration.unwrap_or(0.0) as i64 - target).abs() <= 5)
        .min_by_key(|r| {
            let delta = (r.duration.unwrap_or(0.0) as i64 - target).abs();
            (r.synced_lyrics.is_none(), delta)
        })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    plain_lyrics: Option<String>,
    #[serde(default)]
    synced_lyrics: Option<String>,
}
