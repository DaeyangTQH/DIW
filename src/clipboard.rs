//! In-memory clipboard history. Text, links, and pictures only.
//! Password-manager payloads are skipped when Windows marks them private.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use arboard::{Clipboard, ImageData};
use serde::Serialize;

const MAX_ITEMS: usize = 24;
const MAX_IMAGE_PIXELS: usize = 900_000;

#[derive(Clone, Serialize)]
pub struct ClipItem {
    pub id: u64,
    pub kind: String,
    pub text: String,
    pub width: u32,
    pub height: u32,
    /// PNG data URL for pictures. Empty for text.
    pub image: String,
    pub ago: String,
}

struct Stored {
    id: u64,
    kind: String,
    text: String,
    width: u32,
    height: u32,
    image: String,
    rgba: Vec<u8>,
    seen: std::time::Instant,
}

pub struct ClipHub {
    items: Arc<Mutex<Vec<Stored>>>,
}

impl ClipHub {
    pub fn new() -> Self {
        let items = Arc::new(Mutex::new(Vec::new()));
        let next_id = Arc::new(Mutex::new(1u64));
        let slot = items.clone();
        let ids = next_id.clone();
        thread::spawn(move || watch(slot, ids));
        Self { items }
    }

    pub fn list(&self) -> Vec<ClipItem> {
        let Ok(items) = self.items.lock() else {
            return Vec::new();
        };
        items
            .iter()
            .map(|item| ClipItem {
                id: item.id,
                kind: item.kind.clone(),
                text: item.text.clone(),
                width: item.width,
                height: item.height,
                image: item.image.clone(),
                ago: ago(item.seen.elapsed()),
            })
            .collect()
    }

    pub fn copy_back(&self, id: u64) -> Result<(), String> {
        let (kind, text, width, height, rgba) = {
            let items = self.items.lock().map_err(|_| "clipboard lock".to_string())?;
            let item = items
                .iter()
                .find(|item| item.id == id)
                .ok_or_else(|| "clip is gone".to_string())?;
            (
                item.kind.clone(),
                item.text.clone(),
                item.width,
                item.height,
                item.rgba.clone(),
            )
        };
        let mut board = Clipboard::new().map_err(|err| err.to_string())?;
        if kind == "image" && !rgba.is_empty() {
            return board
                .set_image(ImageData {
                    width: width as usize,
                    height: height as usize,
                    bytes: Cow::Owned(rgba),
                })
                .map_err(|err| err.to_string());
        }
        board.set_text(text).map_err(|err| err.to_string())
    }

    pub fn dismiss(&self, id: u64) {
        if let Ok(mut items) = self.items.lock() {
            items.retain(|item| item.id != id);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut items) = self.items.lock() {
            items.clear();
        }
    }
}

fn watch(items: Arc<Mutex<Vec<Stored>>>, next_id: Arc<Mutex<u64>>) {
    let mut last_signature = String::new();
    loop {
        if let Some(incoming) = read_clip() {
            if incoming.signature != last_signature {
                last_signature = incoming.signature;
                if let Ok(mut id) = next_id.lock() {
                    let stored = Stored {
                        id: *id,
                        kind: incoming.kind,
                        text: incoming.text,
                        width: incoming.width,
                        height: incoming.height,
                        image: incoming.image,
                        rgba: incoming.rgba,
                        seen: std::time::Instant::now(),
                    };
                    *id += 1;
                    if let Ok(mut list) = items.lock() {
                        list.insert(0, stored);
                        list.truncate(MAX_ITEMS);
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(700));
    }
}

struct Incoming {
    signature: String,
    kind: String,
    text: String,
    width: u32,
    height: u32,
    image: String,
    rgba: Vec<u8>,
}

fn read_clip() -> Option<Incoming> {
    if private_clipboard() {
        return None;
    }
    let mut board = Clipboard::new().ok()?;
    if let Ok(image) = board.get_image() {
        let pixels = image.width * image.height;
        if pixels == 0 || pixels > MAX_IMAGE_PIXELS {
            return None;
        }
        if let Some(incoming) = prepare_image(image.width as u32, image.height as u32, &image.bytes)
        {
            return Some(incoming);
        }
    }
    let text = board.get_text().ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 20_000 {
        return None;
    }
    let kind = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        "link"
    } else {
        "text"
    };
    Some(Incoming {
        signature: format!("txt:{trimmed}"),
        kind: kind.into(),
        text: trimmed.to_string(),
        width: 0,
        height: 0,
        image: String::new(),
        rgba: Vec::new(),
    })
}

fn prepare_image(width: u32, height: u32, rgba: &[u8]) -> Option<Incoming> {
    let raw = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let mut picture = image::DynamicImage::ImageRgba8(raw);
    if width as usize * height as usize > 480_000 {
        picture = picture.thumbnail(800, 800);
    }
    let stored = picture.to_rgba8();
    let (w, h) = stored.dimensions();
    let thumb = picture.thumbnail(96, 96).to_rgba8();
    let png = encode_png(thumb.width(), thumb.height(), thumb.as_raw())?;
    Some(Incoming {
        signature: format!("img:{w}x{h}:{}", checksum(stored.as_raw())),
        kind: "image".into(),
        text: format!("Ảnh {w}×{h}"),
        width: w,
        height: h,
        image: format!("data:image/png;base64,{}", base64_encode(&png)),
        rgba: stored.into_raw(),
    })
}

fn checksum(bytes: &[u8]) -> u64 {
    let mut hash = bytes.len() as u64;
    for (index, byte) in bytes.iter().enumerate().step_by(64) {
        hash = hash
            .wrapping_mul(131)
            .wrapping_add(u64::from(*byte))
            .wrapping_add(index as u64);
    }
    hash
}

fn private_clipboard() -> bool {
    use windows::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
    unsafe {
        if OpenClipboard(None).is_err() {
            return true;
        }
        let excluded = format_available("ExcludeClipboardContentFromMonitorProcessing");
        let _ = CloseClipboard();
        excluded
    }
}

fn format_available(name: &str) -> bool {
    use windows::Win32::System::DataExchange::IsClipboardFormatAvailable;
    named_format(name).is_some_and(|fmt| unsafe { IsClipboardFormatAvailable(fmt).is_ok() })
}

fn named_format(name: &str) -> Option<u32> {
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::core::HSTRING;
    let fmt = unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) };
    if fmt == 0 { None } else { Some(fmt) }
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let raw = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(raw)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .ok()?;
    Some(cursor.into_inner())
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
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

fn ago(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    if secs < 5 {
        "Vừa xong".into()
    } else if secs < 60 {
        format!("{secs} giây")
    } else if secs < 3600 {
        format!("{} phút", secs / 60)
    } else {
        format!("{} giờ", secs / 3600)
    }
}
