#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod lyrics;
mod media;
mod volume;
mod wave;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewWindow};

use clipboard::ClipHub;
use lyrics::Lyrics;
use media::{MediaState, MediaWatcher};

struct AppState {
    clips: ClipHub,
}

#[derive(Clone, Serialize)]
struct PlaybackDto {
    status: String,
    message: String,
    title: String,
    artist: String,
    album: String,
    app: String,
    playing: bool,
    position_ms: u64,
    duration_ms: u64,
    track_id: String,
}

#[derive(Clone, Serialize)]
struct ArtworkDto {
    track_id: String,
    data_url: String,
    accent: String,
    surface: String,
}

#[derive(Clone, Serialize)]
struct LyricDto {
    track_id: String,
    source: String,
    synced: bool,
    instrumental: bool,
    file_offset_ms: i64,
    lines: Vec<LyricLineDto>,
}

#[derive(Clone, Serialize)]
struct LyricLineDto {
    at_ms: u32,
    text: String,
}

#[derive(Clone, Serialize)]
struct LyricHitDto {
    title: String,
    artist: String,
    duration_ms: u64,
    synced: bool,
    source: String,
    instrumental: bool,
    file_offset_ms: i64,
    lines: Vec<LyricLineDto>,
}

#[derive(Clone, Serialize)]
struct LyricHitsDto {
    track_id: String,
    hits: Vec<LyricHitDto>,
}

#[derive(Clone, Serialize)]
struct BatteryDto {
    percent: u8,
    charging: bool,
    present: bool,
}

fn main() {
    tauri::Builder::default()
        .manage(AppState {
            clips: ClipHub::new(),
        })
        .setup(|app| {
            if let Some(window) = app.get_webview_window("notch") {
                let _ = window.set_skip_taskbar(true);
                hide_from_taskbar(&window);
                let _ = place(&window, 420.0, 72.0);
            }
            let _ = install_tray(app.handle());
            bury_tray_icon();
            let tray = app.handle().clone();
            thread::spawn(move || {
                for delay in [400, 1200, 2500, 5000] {
                    thread::sleep(Duration::from_millis(delay));
                    bury_tray_icon();
                }
                // Recreate once after Windows has registered the icon, then bury again.
                reseat_tray(&tray);
                for delay in [300, 1000, 2500] {
                    thread::sleep(Duration::from_millis(delay));
                    bury_tray_icon();
                }
            });
            let media = app.handle().clone();
            let clips = media.clone();
            let wave = media.clone();
            thread::spawn(move || media_loop(media));
            thread::spawn(move || clip_loop(clips));
            thread::spawn(move || wave::run(wave));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            media_action,
            seek_media,
            fit_notch,
            clips,
            copy_clip,
            dismiss_clip,
            clear_clips,
            battery,
            stay_awake,
            volume,
            set_volume,
            search_lyrics
        ])
        .run(tauri::generate_context!())
        .expect("notch window failed");
}

fn media_loop(handle: AppHandle) {
    let mut watcher = MediaWatcher::new();
    let client = lyrics::client();
    let ticket = Arc::new(AtomicU64::new(0));
    let mut fetching_for = String::new();
    let mut armed = String::new();
    let mut armed_at = Instant::now();
    let mut art_key = String::new();
    loop {
        let state = watcher.poll();
        let playback = playback_dto(&state);
        let key = if playback.title.trim().is_empty() {
            String::new()
        } else {
            format!("{}|{}", playback.title, playback.artist)
        };
        if key.is_empty() {
            armed.clear();
            fetching_for.clear();
        } else if key != fetching_for {
            if key != armed {
                armed = key.clone();
                armed_at = Instant::now();
            } else if armed_at.elapsed() >= Duration::from_millis(450) {
                fetching_for = key.clone();
                if let MediaState::Track(track) = &state {
                    let app = handle.clone();
                    let client = client.clone();
                    let id = playback.track_id.clone();
                    let track = track.clone();
                    let ticket = ticket.clone();
                    let mine = ticket.fetch_add(1, Ordering::Relaxed) + 1;
                    thread::spawn(move || {
                        let query = lyrics::query_from_parts(
                            &track.title,
                            &track.artist,
                            &track.album,
                            track.duration_ms,
                        );
                        let hits = lyrics::search_hits(&client, &query).unwrap_or_default();
                        if ticket.load(Ordering::Relaxed) != mine {
                            return;
                        }
                        let _ = app.emit("lyric-hits", hits_dto(&id, &hits));
                        let dto = match hits.first() {
                            Some(hit) => lyric_from_hit(&id, hit),
                            None => LyricDto {
                                track_id: id,
                                source: String::new(),
                                synced: false,
                                instrumental: false,
                                file_offset_ms: 0,
                                lines: Vec::new(),
                            },
                        };
                        if ticket.load(Ordering::Relaxed) != mine {
                            return;
                        }
                        let _ = app.emit("lyrics", dto);
                    });
                }
            }
        }

        let art = watcher.artwork();
        let key = match &art {
            Some(found) if found.track_id == playback.track_id => {
                format!("{}:{}", found.track_id, found.data_url.len())
            }
            None if playback.track_id.is_empty() => "empty".to_string(),
            _ => "pending".to_string(),
        };
        if key != "pending" && key != art_key {
            art_key = key;
            let dto = art
                .filter(|found| found.track_id == playback.track_id)
                .map(|found| ArtworkDto {
                    track_id: found.track_id,
                    data_url: found.data_url,
                    accent: found.accent,
                    surface: found.surface,
                })
                .unwrap_or(ArtworkDto {
                    track_id: playback.track_id.clone(),
                    data_url: String::new(),
                    accent: String::new(),
                    surface: String::new(),
                });
            let _ = handle.emit("artwork", dto);
        }

        let _ = handle.emit("playback", playback);
        thread::sleep(Duration::from_millis(200));
    }
}

fn clip_loop(handle: AppHandle) {
    loop {
        if let Some(app_state) = handle.try_state::<AppState>() {
            let list = app_state.clips.list();
            let _ = handle.emit("clips", list);
        }
        thread::sleep(Duration::from_millis(800));
    }
}

fn playback_dto(state: &MediaState) -> PlaybackDto {
    match state {
        MediaState::Connecting => PlaybackDto {
            status: "connecting".into(),
            message: "Đang nối Windows media…".into(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            app: String::new(),
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            track_id: String::new(),
        },
        MediaState::Failed(reason) => PlaybackDto {
            status: "failed".into(),
            message: reason.clone(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            app: String::new(),
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            track_id: String::new(),
        },
        MediaState::Empty => PlaybackDto {
            status: "empty".into(),
            message: "Không có nhạc đang phát.".into(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            app: String::new(),
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            track_id: String::new(),
        },
        MediaState::Track(track) => PlaybackDto {
            status: "track".into(),
            message: String::new(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            app: track.app.clone(),
            playing: track.playing,
            position_ms: track.position_ms,
            duration_ms: track.duration_ms,
            track_id: track.identity(),
        },
    }
}

#[tauri::command]
fn search_lyrics(app: AppHandle, query: String) {
    thread::spawn(move || {
        let client = lyrics::client();
        let hits = lyrics::search_text(&client, &query).unwrap_or_default();
        let _ = app.emit("lyric-hits", hits_dto("", &hits));
        if let Some(hit) = hits.first() {
            let _ = app.emit("lyrics", lyric_from_hit("", hit));
        }
    });
}

fn hits_dto(track_id: &str, hits: &[lyrics::LyricHit]) -> LyricHitsDto {
    LyricHitsDto {
        track_id: track_id.to_string(),
        hits: hits.iter().map(hit_dto).collect(),
    }
}

fn hit_dto(hit: &lyrics::LyricHit) -> LyricHitDto {
    LyricHitDto {
        title: hit.title.clone(),
        artist: hit.artist.clone(),
        duration_ms: hit.duration_ms,
        synced: hit.lyrics.synced,
        source: hit.lyrics.source.clone(),
        instrumental: hit.lyrics.instrumental,
        file_offset_ms: hit.lyrics.file_offset_ms,
        lines: line_dtos(&hit.lyrics),
    }
}

fn lyric_from_hit(track_id: &str, hit: &lyrics::LyricHit) -> LyricDto {
    LyricDto {
        track_id: track_id.to_string(),
        source: hit.lyrics.source.clone(),
        synced: hit.lyrics.synced,
        instrumental: hit.lyrics.instrumental,
        file_offset_ms: hit.lyrics.file_offset_ms,
        lines: line_dtos(&hit.lyrics),
    }
}

fn line_dtos(lyrics: &Lyrics) -> Vec<LyricLineDto> {
    lyrics
        .lines
        .iter()
        .take(400)
        .map(|line| LyricLineDto {
            at_ms: line.at_ms,
            text: line.text.clone(),
        })
        .collect()
}

#[tauri::command]
fn media_action(action: String) -> Result<(), String> {
    media::transport(&action)
}

#[tauri::command]
fn seek_media(position_ms: u64) -> Result<(), String> {
    media::seek(position_ms)
}

#[tauri::command]
fn volume() -> Result<volume::Level, String> {
    volume::get()
}

#[tauri::command]
fn set_volume(level: f32, muted: bool) -> Result<volume::Level, String> {
    volume::set(level, muted)
}

#[tauri::command]
fn fit_notch(window: WebviewWindow, width: f64, height: f64) -> Result<(), String> {
    let height = height.clamp(52.0, 680.0);
    let mut width = width.max(160.0);
    if let Some(monitor) = window.primary_monitor().map_err(|err| err.to_string())? {
        let monitor_width = monitor.size().width as f64 / monitor.scale_factor();
        width = width.min((monitor_width - 4.0).max(160.0));
    }
    place(&window, width, height).map_err(|err| err.to_string())
}

#[tauri::command]
fn clips(state: State<AppState>) -> Vec<clipboard::ClipItem> {
    state.clips.list()
}

#[tauri::command]
fn copy_clip(state: State<AppState>, id: u64) -> Result<(), String> {
    state.clips.copy_back(id)
}

#[tauri::command]
fn dismiss_clip(state: State<AppState>, id: u64) {
    state.clips.dismiss(id);
}

#[tauri::command]
fn clear_clips(state: State<AppState>) {
    state.clips.clear();
}

#[tauri::command]
fn battery() -> BatteryDto {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    unsafe {
        let mut status = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut status).is_err() || status.BatteryLifePercent == 255 {
            return BatteryDto {
                percent: 0,
                charging: false,
                present: false,
            };
        }
        let flags = status.BatteryFlag;
        BatteryDto {
            percent: status.BatteryLifePercent,
            charging: flags & 8 != 0,
            present: true,
        }
    }
}

#[tauri::command]
fn stay_awake(on: bool) {
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    unsafe {
        if on {
            let _ = SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
        } else {
            let _ = SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

fn place(window: &WebviewWindow, width: f64, height: f64) -> tauri::Result<()> {
    let Some(monitor) = window.primary_monitor()? else {
        return Ok(());
    };
    let scale = monitor.scale_factor();
    let origin = monitor.position();
    let monitor_width = monitor.size().width as f64 / scale;
    let x = origin.x as f64 / scale + (monitor_width - width) / 2.0;
    let y = origin.y as f64 / scale + 10.0;
    window.set_size(LogicalSize::new(width, height))?;
    window.set_position(LogicalPosition::new(x, y))?;
    Ok(())
}

fn hide_from_taskbar(window: &WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    let Ok(hwnd_raw) = window.hwnd() else {
        return;
    };
    let hwnd = HWND(hwnd_raw.0);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        if let Ok(taskbar) = CoCreateInstance::<_, ITaskbarList>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
        {
            let _ = taskbar.HrInit();
            let _ = taskbar.DeleteTab(hwnd);
        }
    }
}

fn reseat_tray(app: &AppHandle) {
    let _ = app.remove_tray_by_id("diw");
    bury_tray_icon();
    let _ = install_tray(app);
    bury_tray_icon();
}

fn install_tray(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;

    let quit = MenuItem::with_id(app, "quit", "Thoát", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&quit])?;
    let icon = tray_image();
    TrayIconBuilder::with_id("diw")
        .icon(icon)
        .tooltip("DIW")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| {
            if event.id.as_ref() == "quit" {
                app.exit(0);
            }
        })
        .build(app)?;
    Ok(())
}

fn tray_image() -> tauri::image::Image<'static> {
    let img = image::load_from_memory(include_bytes!("../icons/tray.png"))
        .expect("tray icon")
        .into_rgba8();
    let (w, h) = img.dimensions();
    tauri::image::Image::new_owned(img.into_raw(), w, h)
}

/// Windows 11 keeps a new tray icon in the overflow when IsPromoted is 0.
fn bury_tray_icon() {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, RegCloseKey, RegEnumKeyExW,
        RegOpenKeyExW, RegSetValueExW,
    };
    use windows::core::{PCWSTR, PWSTR, w};

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe = exe.to_string_lossy().to_ascii_lowercase();
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\NotifyIconSettings"),
            None,
            KEY_READ,
            &mut root,
        )
        .is_err()
        {
            return;
        }
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 260];
            let mut name_len = (name.len() - 1) as u32;
            let status = RegEnumKeyExW(
                root,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            );
            if status != ERROR_SUCCESS {
                break;
            }
            index += 1;
            let mut child = HKEY::default();
            if RegOpenKeyExW(
                root,
                PCWSTR(name.as_ptr()),
                None,
                KEY_READ | KEY_SET_VALUE,
                &mut child,
            )
            .is_err()
            {
                continue;
            }
            if registry_path_is_ours(child, &exe) {
                let zero = 0u32.to_le_bytes();
                let _ = RegSetValueExW(child, w!("IsPromoted"), None, REG_DWORD, Some(&zero));
            }
            let _ = RegCloseKey(child);
        }
        let _ = RegCloseKey(root);
    }
}

fn registry_path_is_ours(key: windows::Win32::System::Registry::HKEY, exe: &str) -> bool {
    use windows::Win32::System::Registry::RegQueryValueExW;
    use windows::core::w;
    unsafe {
        let mut size = 0u32;
        if RegQueryValueExW(key, w!("ExecutablePath"), None, None, None, Some(&mut size)).is_err()
            || size < 2
        {
            return false;
        }
        let mut buf = vec![0u16; (size as usize / 2) + 1];
        let mut got = size;
        if RegQueryValueExW(
            key,
            w!("ExecutablePath"),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut got),
        )
        .is_err()
        {
            return false;
        }
        let stored = String::from_utf16_lossy(&buf)
            .trim_matches('\0')
            .to_ascii_lowercase();
        stored == exe || stored.ends_with("\\diw.exe") && exe.ends_with("\\diw.exe")
    }
}
