//! Now-playing state from Windows Global System Media Transport Controls.
//!
//! The session timeline is not pushed every tick. While a track is playing we
//! project `Position` forward from `LastUpdatedTime`, which shares the FILETIME
//! clock (100 ns ticks since 1601-01-01).

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

const TICKS_PER_MS: i64 = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
}

impl NowPlaying {
    pub fn identity(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.app, self.title, self.artist, self.duration_ms / 1000
        )
    }
}

#[derive(Clone, Debug)]
pub enum MediaState {
    /// `RequestAsync` has not returned yet.
    Connecting,
    Failed(String),
    /// Connected, and nothing is playing.
    Empty,
    Track(NowPlaying),
}

/// Cover image for the current track, plus a progress color sampled from it.
#[derive(Clone, Debug)]
pub struct Artwork {
    pub track_id: String,
    pub data_url: String,
    /// Progress color, light enough to read on the darkened cover.
    pub accent: String,
    /// Pill fill. Same hue as the cover, dark enough for white text.
    pub surface: String,
}

pub struct MediaWatcher {
    latest: Arc<Mutex<MediaState>>,
    artwork: Arc<Mutex<Option<Artwork>>>,
}

impl MediaWatcher {
    pub fn new() -> Self {
        let latest = Arc::new(Mutex::new(MediaState::Connecting));
        let artwork = Arc::new(Mutex::new(None));
        let slot = latest.clone();
        let art = artwork.clone();
        thread::spawn(move || media_thread(slot, art));
        Self { latest, artwork }
    }

    pub fn artwork(&self) -> Option<Artwork> {
        self.artwork.lock().ok().and_then(|guard| guard.clone())
    }

    pub fn poll(&mut self) -> MediaState {
        self.latest
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or(MediaState::Failed("lock".into()))
    }
}

fn media_thread(slot: Arc<Mutex<MediaState>>, art_slot: Arc<Mutex<Option<Artwork>>>) {
    // MTA: the completion handler runs on the thread pool and signals `join`.
    // On an STA thread that same handler is queued back to us, and `join`
    // never pumps the queue, so the call deadlocks.
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let manager = match SessionManager::RequestAsync().and_then(|op| op.join()) {
        Ok(manager) => manager,
        Err(err) => {
            if let Ok(mut guard) = slot.lock() {
                *guard = MediaState::Failed(err.to_string());
            }
            return;
        }
    };
    let mut art_for = String::new();
    let mut art_polls = 0u32;
    let mut art_done = false;
    let mut last_position = 0u64;
    let mut last_move = std::time::Instant::now() - Duration::from_secs(30);
    loop {
        let next = match read_current(&manager) {
            Ok(Some(track)) => {
                let id = track.identity();
                if id != art_for {
                    art_for = id.clone();
                    art_polls = 0;
                    art_done = false;
                    if let Ok(mut guard) = art_slot.lock() {
                        *guard = None;
                    }
                }
                if !art_done {
                    art_polls += 1;
                    if art_polls == 1 || art_polls % 5 == 0 {
                        let tries = art_polls / 5 + 1;
                        if let Some(art) = read_artwork(&manager, &id) {
                            let found = !art.data_url.is_empty();
                            if let Ok(mut guard) = art_slot.lock() {
                                *guard = Some(art);
                            }
                            if found || tries >= 8 {
                                art_done = true;
                            }
                        } else if tries >= 8 {
                            art_done = true;
                        }
                    }
                }
                let mut track = track;
                if track.position_ms > last_position.saturating_add(40) {
                    last_move = std::time::Instant::now();
                }
                if track.position_ms != last_position {
                    last_position = track.position_ms;
                }
                if last_move.elapsed() < Duration::from_secs(6) {
                    track.playing = true;
                }
                MediaState::Track(track)
            }
            Ok(None) => {
                art_for.clear();
                art_done = false;
                if let Ok(mut guard) = art_slot.lock() {
                    *guard = None;
                }
                MediaState::Empty
            }
            Err(err) => MediaState::Failed(err.to_string()),
        };
        if let Ok(mut guard) = slot.lock() {
            *guard = next;
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn read_current(manager: &SessionManager) -> windows::core::Result<Option<NowPlaying>> {
    let Some(session) = pick_session(manager)? else {
        return Ok(None);
    };
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let title = hstring_to_string(&props.Title()?);
    if title.trim().is_empty() {
        return Ok(None);
    }

    let info = session.GetPlaybackInfo()?;
    let timeline = session.GetTimelineProperties()?;
    let updated = timeline.LastUpdatedTime()?.universal_time;
    let age = filetime_now().saturating_sub(updated);
    // Some players keep the status on Paused while the song is still going.
    // A timeline that was touched in the last moment means the song is moving.
    let playing = info.PlaybackStatus()? == PlaybackStatus::Playing || age < 15_000_000;

    let start = timeline.StartTime()?.duration;
    let end = timeline.EndTime()?.duration;
    let duration_ms = ticks_to_ms(end.saturating_sub(start));

    let mut position = timeline.Position()?.duration;
    if playing {
        let updated = timeline.LastUpdatedTime()?.universal_time;
        let now = filetime_now();
        if now > updated {
            position = position.saturating_add(now - updated);
        }
    }
    let mut position_ms = ticks_to_ms(position.saturating_sub(start));
    if duration_ms > 0 {
        position_ms = position_ms.min(duration_ms);
    }

    let app_id = session
        .SourceAppUserModelId()
        .map(|id| hstring_to_string(&id))
        .unwrap_or_default();

    Ok(Some(NowPlaying {
        title,
        artist: hstring_to_string(&props.Artist()?),
        album: hstring_to_string(&props.AlbumTitle()?),
        app: friendly_app(&app_id),
        playing,
        position_ms,
        duration_ms,
    }))
}

/// A session that is actually playing wins. Otherwise use the one Windows
/// marks as current, so a paused Spotify stays visible over a closed browser tab.
fn pick_session(manager: &SessionManager) -> windows::core::Result<Option<Session>> {
    let sessions = manager.GetSessions()?;
    for session in &sessions {
        let playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .is_ok_and(|status| status == PlaybackStatus::Playing);
        if playing {
            return Ok(Some(session));
        }
    }
    Ok(manager.GetCurrentSession().ok())
}

fn ticks_to_ms(ticks: i64) -> u64 {
    ticks.max(0) as u64 / TICKS_PER_MS as u64
}

fn filetime_now() -> i64 {
    let ft = unsafe { GetSystemTimePreciseAsFileTime() };
    (((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64) as i64
}

fn hstring_to_string(value: &windows::core::HSTRING) -> String {
    value.to_string_lossy()
}

fn friendly_app(app_id: &str) -> String {
    let id = app_id.to_ascii_lowercase();
    const KNOWN: &[(&str, &str)] = &[
        ("spotify", "Spotify"),
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("applemusic", "Apple Music"),
        ("zunemusic", "Media Player"),
        ("vlc", "VLC"),
        ("music.youtube", "YouTube Music"),
    ];
    for (needle, name) in KNOWN {
        if id.contains(needle) {
            return (*name).to_string();
        }
    }
    app_id
        .rsplit(['\\', '!', '/'])
        .next()
        .unwrap_or(app_id)
        .trim_end_matches(".exe")
        .to_string()
}

/// Play, pause, or skip. Runs on a fresh MTA thread so the call does not
/// deadlock the window's STA message pump.
pub fn transport(action: &str) -> Result<(), String> {
    let action = action.to_string();
    thread::spawn(move || transport_on_mta(&action))
        .join()
        .map_err(|_| "transport thread stopped".to_string())?
}

/// Seek the current session to a position in milliseconds from the track start.
pub fn seek(position_ms: u64) -> Result<(), String> {
    thread::spawn(move || seek_on_mta(position_ms))
        .join()
        .map_err(|_| "seek thread stopped".to_string())?
}

fn transport_on_mta(action: &str) -> Result<(), String> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let manager = SessionManager::RequestAsync()
        .and_then(|op| op.join())
        .map_err(|err| err.to_string())?;
    let session = pick_session(&manager)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| "no media session".to_string())?;
    let result = match action {
        "toggle" => session.TryTogglePlayPauseAsync().and_then(|op| op.join()),
        "next" => session.TrySkipNextAsync().and_then(|op| op.join()),
        "previous" => session.TrySkipPreviousAsync().and_then(|op| op.join()),
        _ => return Err(format!("unknown action {action}")),
    };
    result.map(|_| ()).map_err(|err| err.to_string())
}

fn seek_on_mta(position_ms: u64) -> Result<(), String> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let manager = SessionManager::RequestAsync()
        .and_then(|op| op.join())
        .map_err(|err| err.to_string())?;
    let session = pick_session(&manager)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| "no media session".to_string())?;
    let timeline = session
        .GetTimelineProperties()
        .map_err(|err| err.to_string())?;
    let start = timeline
        .StartTime()
        .map_err(|err| err.to_string())?
        .duration;
    let end = timeline.EndTime().map_err(|err| err.to_string())?.duration;
    let max_ms = ticks_to_ms(end.saturating_sub(start));
    let clamped = if max_ms > 0 {
        position_ms.min(max_ms)
    } else {
        position_ms
    };
    let target = start.saturating_add((clamped as i64).saturating_mul(TICKS_PER_MS));
    session
        .TryChangePlaybackPositionAsync(target)
        .and_then(|op| op.join())
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn read_artwork(manager: &SessionManager, track_id: &str) -> Option<Artwork> {
    let session = pick_session(manager).ok()??;
    let props = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
    let reference = props.Thumbnail().ok()?;
    let stream = reference.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 6_000_000 {
        return Some(empty_art(track_id));
    }
    let reader = windows::Storage::Streams::DataReader::CreateDataReader(
        &stream.GetInputStreamAt(0).ok()?,
    )
    .ok()?;
    reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    artwork_from_bytes(&bytes, track_id).or_else(|| Some(empty_art(track_id)))
}

fn empty_art(track_id: &str) -> Artwork {
    Artwork {
        track_id: track_id.to_string(),
        data_url: String::new(),
        accent: String::new(),
        surface: String::new(),
    }
}

fn artwork_from_bytes(bytes: &[u8], track_id: &str) -> Option<Artwork> {
    let img = image::load_from_memory(bytes).ok()?;
    let colors = palette_from(&img);
    let thumb = img.thumbnail(280, 280);
    let mut jpeg = Vec::new();
    {
        let mut cursor = std::io::Cursor::new(&mut jpeg);
        thumb
            .write_to(&mut cursor, image::ImageFormat::Jpeg)
            .ok()?;
    }
    Some(Artwork {
        track_id: track_id.to_string(),
        data_url: format!("data:image/jpeg;base64,{}", base64_encode(&jpeg)),
        accent: colors.accent,
        surface: colors.surface,
    })
}

struct Palette {
    accent: String,
    surface: String,
}

/// Colors taken from the cover. A gray cover stays neutral charcoal, not blue.
fn palette_from(img: &image::DynamicImage) -> Palette {
    let small = img.thumbnail(36, 36).to_rgb8();
    let mut sum = [[0u64; 3]; 12];
    let mut sat = [0f32; 12];
    let mut count = [0u32; 12];
    for pixel in small.pixels() {
        let (h, s, l) = rgb_to_hsl(pixel[0], pixel[1], pixel[2]);
        if s < 0.16 || l < 0.08 || l > 0.92 {
            continue;
        }
        let bin = ((h / 30.0) as usize).min(11);
        sum[bin][0] += u64::from(pixel[0]);
        sum[bin][1] += u64::from(pixel[1]);
        sum[bin][2] += u64::from(pixel[2]);
        sat[bin] += s;
        count[bin] += 1;
    }
    let mut best: Option<usize> = None;
    let mut best_score = 0f32;
    for i in 0..12 {
        if count[i] == 0 {
            continue;
        }
        let score = count[i] as f32 * (sat[i] / count[i] as f32);
        if score > best_score {
            best_score = score;
            best = Some(i);
        }
    }
    let Some(i) = best else {
        return Palette {
            accent: "#f2f2f2".to_string(),
            surface: "#161616".to_string(),
        };
    };
    let n = u64::from(count[i]);
    let (h, s, _) = rgb_to_hsl(
        (sum[i][0] / n) as u8,
        (sum[i][1] / n) as u8,
        (sum[i][2] / n) as u8,
    );
    let accent = hsl_to_rgb(h, s.clamp(0.45, 0.8), 0.68);
    // ~45% black / 55% artwork hue for both the idle pill and open panel.
    let surface = hsl_to_rgb(h, (s * 0.55).clamp(0.16, 0.38), 0.12);
    Palette {
        accent: hex(accent),
        surface: hex(surface),
    }
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let r = f32::from(r) / 255.0;
    let g = f32::from(g) / 255.0;
    let b = f32::from(b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-5 {
        (g - b) / d
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    if h < 0.0 {
        h += 360.0;
    }
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let a = u32::from(chunk[0]);
        let b = u32::from(chunk.get(1).copied().unwrap_or(0));
        let c = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (a << 16) | (b << 8) | c;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod accent_tests {
    use super::palette_from;

    fn solid(r: u8, g: u8, b: u8) -> image::DynamicImage {
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            12,
            12,
            image::Rgb([r, g, b]),
        ))
    }

    fn channel(hex: &str, index: usize) -> u8 {
        u8::from_str_radix(&hex[1 + index * 2..3 + index * 2], 16).unwrap()
    }

    #[test]
    fn red_cover_stays_red() {
        let colors = palette_from(&solid(186, 42, 38));
        assert!(channel(&colors.surface, 0) > channel(&colors.surface, 2), "{}", colors.surface);
        assert!(channel(&colors.accent, 0) > channel(&colors.accent, 2), "{}", colors.accent);
    }

    #[test]
    fn blue_cover_stays_blue() {
        let colors = palette_from(&solid(36, 72, 176));
        assert!(channel(&colors.surface, 2) > channel(&colors.surface, 0), "{}", colors.surface);
    }

    #[test]
    fn gray_cover_is_not_forced_blue() {
        let colors = palette_from(&solid(40, 40, 42));
        assert_eq!(colors.accent, "#f2f2f2");
        assert_eq!(colors.surface, "#161616");
    }
}
