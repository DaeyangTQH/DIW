//! Now-playing metadata from the System Media Transport Controls.
//!
//! GSMTC covers every player that registers with Windows, so Spotify, the
//! browsers, Apple Music and VLC all arrive through one API with no per-app
//! integration and no OAuth.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use island_core::TrackId;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub track: TrackId,
    pub playing: bool,
    /// Already projected to the moment of the read; see [`MediaWatcher::read`].
    pub position_ms: u64,
    /// Source app, e.g. `Spotify.exe` or `chrome.exe`.
    pub app_id: String,
}

pub struct MediaWatcher {
    /// Dropped and re-requested when a call fails, which happens if the media
    /// service restarts.
    manager: Option<SessionManager>,
}

impl MediaWatcher {
    pub fn new() -> Self {
        Self { manager: None }
    }

    /// The active session, or `None` when nothing is playing.
    pub fn read(&mut self) -> Result<Option<Snapshot>> {
        if self.manager.is_none() {
            self.manager = Some(
                SessionManager::RequestAsync()
                    .and_then(|op| op.join())
                    .context("requesting the media session manager")?,
            );
        }
        let manager = self.manager.as_ref().expect("just set");

        match read_session(manager) {
            Ok(snapshot) => Ok(snapshot),
            Err(e) => {
                self.manager = None;
                Err(e).context("reading the media session")
            }
        }
    }
}

impl Default for MediaWatcher {
    fn default() -> Self {
        Self::new()
    }
}

fn read_session(manager: &SessionManager) -> windows::core::Result<Option<Snapshot>> {
    let Some(session) = pick_session(manager)? else {
        return Ok(None);
    };

    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let title = props.Title()?.to_string_lossy();
    if title.trim().is_empty() {
        return Ok(None);
    }

    let info = session.GetPlaybackInfo()?;
    let playing = info.PlaybackStatus()? == Status::Playing;
    let timeline = session.GetTimelineProperties()?;

    let duration_ms = ticks_to_ms(timeline.EndTime()?.duration - timeline.StartTime()?.duration);
    let mut position_ms = ticks_to_ms(timeline.Position()?.duration);

    // The timeline is only republished on events, so a running track reports a
    // position that is stale by however long ago that was. Projecting it to now
    // is what keeps lyrics on the beat.
    if playing {
        let updated = unix_ms(timeline.LastUpdatedTime()?.universal_time);
        let now = now_unix_ms();
        if updated > 0 && updated < now {
            position_ms += (now - updated) as u64;
        }
    }
    if duration_ms > 0 {
        position_ms = position_ms.min(duration_ms);
    }

    Ok(Some(Snapshot {
        track: TrackId {
            title,
            artist: props.Artist()?.to_string_lossy(),
            album: props.AlbumTitle()?.to_string_lossy(),
            duration_ms,
        },
        playing,
        position_ms,
        app_id: session.SourceAppUserModelId()?.to_string_lossy(),
    }))
}

/// Prefer a session that is actually playing. `GetCurrentSession` follows
/// whichever app Windows considers focused for media keys, which lags behind
/// when several players are open.
fn pick_session(manager: &SessionManager) -> windows::core::Result<Option<Session>> {
    for session in &manager.GetSessions()? {
        if session.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing {
            return Ok(Some(session));
        }
    }
    Ok(manager.GetCurrentSession().ok())
}

/// WinRT durations count 100-nanosecond ticks.
fn ticks_to_ms(ticks: i64) -> u64 {
    (ticks.max(0) / 10_000) as u64
}

/// Windows epoch (1601-01-01) to Unix epoch, in 100ns ticks.
const WINDOWS_TO_UNIX_TICKS: i64 = 116_444_736_000_000_000;

fn unix_ms(universal_time: i64) -> i64 {
    (universal_time - WINDOWS_TO_UNIX_TICKS) / 10_000
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
