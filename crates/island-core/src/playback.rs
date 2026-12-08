use std::time::Instant;

/// A playback position that keeps running between updates.
///
/// Media sessions only republish their timeline on events (track change, seek,
/// pause), so reading the raw position gives a value that is stale by up to a
/// few seconds. Every sample is stamped with an `Instant` and the position is
/// extrapolated from it, which is what makes lyrics land on the beat.
#[derive(Debug, Clone)]
pub struct Playback {
    pub playing: bool,
    pub duration_ms: u64,
    position_ms: u64,
    sampled_at: Instant,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            playing: false,
            duration_ms: 0,
            position_ms: 0,
            sampled_at: Instant::now(),
        }
    }
}

impl Playback {
    pub fn sample(playing: bool, position_ms: u64, duration_ms: u64) -> Self {
        Self {
            playing,
            duration_ms,
            position_ms,
            sampled_at: Instant::now(),
        }
    }

    /// Position extrapolated to this instant.
    pub fn position_ms(&self) -> u64 {
        let mut pos = self.position_ms;
        if self.playing {
            pos += self.sampled_at.elapsed().as_millis() as u64;
        }
        if self.duration_ms > 0 {
            pos = pos.min(self.duration_ms);
        }
        pos
    }

    /// Fold in a fresh reading, ignoring ones that only differ by the drift we
    /// already extrapolated. Without this guard the UI jitters every poll, as
    /// the session's own rounding fights the local clock.
    pub fn update(&mut self, playing: bool, position_ms: u64, duration_ms: u64) {
        let drifted = self.position_ms().abs_diff(position_ms) > RESYNC_THRESHOLD_MS;
        if playing != self.playing || drifted || duration_ms != self.duration_ms {
            *self = Self::sample(playing, position_ms, duration_ms);
        }
    }
}

/// Below this, a reported position is treated as agreeing with the local clock.
const RESYNC_THRESHOLD_MS: u64 = 1_000;
