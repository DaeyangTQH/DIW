//! Lyrics from the sources in the ytm-rs menu, first hit wins:
//! Better Lyrics, QQ Music (Portato, word times collapsed to lines),
//! BiniLyrics, LRCLIB synced, then LRCLIB plain. YouTube Music's own unsynced
//! text stays inside that player; SMTC does not include it.
//!
//! QQ and Better Lyrics are `api.betterlyrics.org`. A cache miss there is
//! `401` without an API key, so the chain moves on. BiniLyrics is lrc.red.

use std::time::Duration;

use serde::Deserialize;

#[derive(Clone, Debug)]
pub struct LyricLine {
    pub at_ms: u32,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    /// `[offset:]` inside the LRC file, in milliseconds. Applied before the user's nudge.
    pub file_offset_ms: i64,
    pub instrumental: bool,
    pub synced: bool,
    pub source: String,
}

#[derive(Clone, Debug)]
pub struct TrackQuery {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
}

#[derive(Clone, Debug)]
pub struct LyricHit {
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub lyrics: Lyrics,
}

/// Several lyric matches for one song. LRCLIB answers first so a track change
/// does not wait on every other provider. The slow chain runs only on a miss.
pub fn search_hits(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Vec<LyricHit>, String> {
    let mut hits = lrclib_list(client, query)?;
    if hits.is_empty() && !query.artist.is_empty() {
        let mut loose = query.clone();
        loose.artist.clear();
        hits = lrclib_list(client, &loose)?;
    }
    if hits.is_empty() {
        if let Ok(lyrics) = fetch(client, query) {
            if lyrics.instrumental || !lyrics.lines.is_empty() {
                hits.push(LyricHit {
                    title: query.title.clone(),
                    artist: query.artist.clone(),
                    duration_ms: query.duration_ms,
                    lyrics,
                });
            }
        }
    }
    Ok(hits)
}

pub fn search_text(client: &reqwest::blocking::Client, text: &str) -> Result<Vec<LyricHit>, String> {
    let text = clean_media_text(text);
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let query = if let Some((left, right)) = text.split_once(" - ") {
        let left = left.trim();
        let right = right.trim();
        if !left.is_empty() && !right.is_empty() {
            TrackQuery {
                title: right.to_string(),
                artist: left.to_string(),
                album: String::new(),
                duration_ms: 0,
            }
        } else {
            TrackQuery {
                title: text,
                artist: String::new(),
                album: String::new(),
                duration_ms: 0,
            }
        }
    } else {
        TrackQuery {
            title: text,
            artist: String::new(),
            album: String::new(),
            duration_ms: 0,
        }
    };
    search_hits(client, &query)
}

pub fn fetch(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Lyrics, String> {
    let providers = [
        better_lyrics as fn(&reqwest::blocking::Client, &TrackQuery) -> Result<Option<Lyrics>, String>,
        qq_music,
        binilyrics,
        lrclib_synced,
        lrclib_plain,
    ];
    let mut last_error = String::new();
    for provider in providers {
        match provider(client, query) {
            Ok(Some(lyrics)) if lyrics.instrumental || !lyrics.lines.is_empty() => return Ok(lyrics),
            Ok(_) => {}
            Err(err) => last_error = err,
        }
    }
    if last_error.is_empty() {
        Err("Không có lời trên QQ Music, Better Lyrics, BiniLyrics hay LRCLIB".into())
    } else {
        Err(last_error)
    }
}

/// Index of the line that should be on screen at `time_ms`, if any line has started.
pub fn current_index(lines: &[LyricLine], time_ms: i64) -> Option<usize> {
    if time_ms < 0 {
        return None;
    }
    let time = time_ms as u32;
    lines
        .iter()
        .rposition(|line| line.at_ms <= time)
}

fn get_exact(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Option<LrcRecord>, String> {
    let duration = query.duration_ms / 1000;
    let response = client
        .get("https://lrclib.net/api/get")
        .query(&[
            ("track_name", query.title.as_str()),
            ("artist_name", query.artist.as_str()),
            ("album_name", query.album.as_str()),
            ("duration", &duration.to_string()),
        ])
        .send()
        .map_err(|err| err.to_string())?;

    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("LRCLIB {}", response.status()));
    }
    response.json().map(Some).map_err(|err| err.to_string())
}

fn search_best(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Option<LrcRecord>, String> {
    let response = client
        .get("https://lrclib.net/api/search")
        .query(&[
            ("track_name", query.title.as_str()),
            ("artist_name", query.artist.as_str()),
        ])
        .send()
        .map_err(|err| err.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("LRCLIB search {}", response.status()));
    }
    let records: Vec<LrcRecord> = response.json().map_err(|err| err.to_string())?;
    let wanted = query.duration_ms / 1000;
    let best = records.into_iter().min_by_key(|record| {
        let delta = (record.duration - wanted as f64).abs();
        let synced_bias = if record.synced_lyrics.as_deref().is_some_and(|text| !text.is_empty()) {
            0
        } else {
            10_000
        };
        (delta.round() as i64) + synced_bias
    });
    Ok(best)
}

fn lrclib_synced(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Option<Lyrics>, String> {
    lrclib(client, query, true)
}

fn lrclib_plain(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Option<Lyrics>, String> {
    lrclib(client, query, false)
}

fn lrclib(
    client: &reqwest::blocking::Client,
    query: &TrackQuery,
    synced_only: bool,
) -> Result<Option<Lyrics>, String> {
    let label = if synced_only { "LRCLIB" } else { "LRCLIB plain" };
    if let Some(record) = get_exact(client, query)? {
        if let Some(lyrics) = record.to_lyrics(label, synced_only) {
            return Ok(Some(lyrics));
        }
    }
    Ok(search_best(client, query)?
        .and_then(|record| record.to_lyrics(label, synced_only)))
}

fn lrclib_list(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Vec<LyricHit>, String> {
    let response = client
        .get("https://lrclib.net/api/search")
        .query(&[
            ("track_name", query.title.as_str()),
            ("artist_name", query.artist.as_str()),
        ])
        .send()
        .map_err(|err| err.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    if !response.status().is_success() {
        return Err(format!("LRCLIB search {}", response.status()));
    }
    let mut records: Vec<LrcRecord> = response.json().map_err(|err| err.to_string())?;
    let wanted = query.duration_ms as f64 / 1000.0;
    records.sort_by_key(|record| lyric_rank(record, wanted));
    let hits = records
        .into_iter()
        .filter_map(|record| {
            let title = if record.track_name.is_empty() {
                query.title.clone()
            } else {
                record.track_name.clone()
            };
            let artist = record.artist_name.clone();
            let duration_ms = (record.duration.max(0.0) * 1000.0) as u64;
            let lyrics = record.to_lyrics("LRCLIB", false)?;
            Some(LyricHit {
                title,
                artist,
                duration_ms,
                lyrics,
            })
        })
        .take(6)
        .collect();
    Ok(hits)
}

fn lyric_rank(record: &LrcRecord, wanted_seconds: f64) -> i64 {
    let synced = record
        .synced_lyrics
        .as_ref()
        .is_some_and(|text| !text.trim().is_empty());
    let bias = if synced { 0 } else { 50_000 };
    let delta = if wanted_seconds <= 0.0 {
        0
    } else {
        (record.duration - wanted_seconds).abs().round() as i64
    };
    bias + delta
}

fn qq_music(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Option<Lyrics>, String> {
    let Some(payload) = better_get(client, "/qq/getLyrics", query)? else {
        return Ok(None);
    };
    let Some(xml) = payload.lyrics.filter(|text| !text.trim().is_empty()) else {
        return Ok(None);
    };
    let (lines, file_offset_ms) = parse_qrc(&xml, &query.title, &query.artist);
    if lines.is_empty() {
        return Ok(None);
    }
    Ok(Some(Lyrics {
        lines,
        file_offset_ms,
        instrumental: false,
        synced: true,
        source: "QQ Music (Portato)".into(),
    }))
}

fn better_lyrics(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Option<Lyrics>, String> {
    let Some(payload) = better_get(client, "/getLyrics", query)? else {
        return Ok(None);
    };
    let Some(ttml) = payload.ttml.filter(|text| !text.trim().is_empty()) else {
        return Ok(None);
    };
    let lines = parse_ttml(&ttml);
    if lines.is_empty() {
        return Ok(None);
    }
    Ok(Some(Lyrics {
        lines,
        file_offset_ms: 0,
        instrumental: false,
        synced: true,
        source: "Better Lyrics".into(),
    }))
}

fn better_get(
    client: &reqwest::blocking::Client,
    path: &str,
    query: &TrackQuery,
) -> Result<Option<ProviderLyrics>, String> {
    let duration = (query.duration_ms / 1000).to_string();
    let response = client
        .get(format!("https://api.betterlyrics.org{path}"))
        .header(
            "user-agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 DIW/0.1",
        )
        .header("origin", "https://music.youtube.com")
        .header("referer", "https://music.youtube.com/")
        .query(&[
            ("s", query.title.as_str()),
            ("a", query.artist.as_str()),
            ("al", query.album.as_str()),
            ("d", duration.as_str()),
        ])
        .send()
        .map_err(|err| err.to_string())?;
    // A cache miss without an API key is 401. That is "try the next source", not a hard failure.
    if response.status() == reqwest::StatusCode::UNAUTHORIZED
        || response.status() == reqwest::StatusCode::NOT_FOUND
        || response.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY
    {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(format!("Better Lyrics {path} {}", response.status()));
    }
    response.json().map(Some).map_err(|err| err.to_string())
}

fn binilyrics(client: &reqwest::blocking::Client, query: &TrackQuery) -> Result<Option<Lyrics>, String> {
    let response = client
        .get("https://lrc.red/api/v1")
        .query(&[
            ("track", query.title.as_str()),
            ("artist", query.artist.as_str()),
        ])
        .send()
        .map_err(|err| err.to_string())?;
    if !response.status().is_success() {
        return Err(format!("BiniLyrics {}", response.status()));
    }
    let payload: BiniResponse = response.json().map_err(|err| err.to_string())?;
    let Some(hit) = pick_bini(&payload.results, query) else {
        return Ok(None);
    };
    let ttml = client
        .get(&hit.lyrics_url)
        .send()
        .map_err(|err| err.to_string())?
        .error_for_status()
        .map_err(|err| err.to_string())?
        .text()
        .map_err(|err| err.to_string())?;
    let lines = parse_ttml(&ttml);
    if lines.is_empty() {
        return Ok(None);
    }
    Ok(Some(Lyrics {
        lines,
        file_offset_ms: 0,
        instrumental: false,
        synced: true,
        source: "BiniLyrics".into(),
    }))
}

fn pick_bini<'a>(hits: &'a [BiniHit], query: &TrackQuery) -> Option<&'a BiniHit> {
    let wanted = query.duration_ms / 1000;
    hits.iter()
        .filter(|hit| titles_match(&hit.track_name, &query.title))
        .min_by_key(|hit| {
            let duration_gap = if wanted == 0 {
                0
            } else {
                (hit.duration.round() as i64 - wanted as i64).abs()
            };
            let artist_gap = if query.artist.is_empty()
                || fold(&hit.artist_name).contains(&fold(&query.artist))
                || fold(&hit.track_name).contains(&fold(&query.artist))
            {
                0
            } else {
                1_000
            };
            let extra = hit.track_name.chars().count() as i64;
            (duration_gap, artist_gap, extra)
        })
}

fn titles_match(candidate: &str, wanted: &str) -> bool {
    let candidate = fold(candidate);
    let wanted = fold(wanted);
    !wanted.is_empty() && (candidate.contains(&wanted) || wanted.contains(&candidate))
}

fn fold(text: &str) -> String {
    text.chars()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| !c.is_whitespace())
        .collect()
}

pub fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .user_agent("DIW/0.1 (personal Windows Dynamic Island lyrics proof)")
        .timeout(Duration::from_secs(8))
        .build()
        .expect("reqwest client")
}

/// YouTube and some browsers leave the artist blank and stuff "Artist - Title" into the title.
pub fn query_from_parts(title: &str, artist: &str, album: &str, duration_ms: u64) -> TrackQuery {
    let title = clean_media_text(title);
    let artist = clean_media_text(artist)
        .trim_end_matches(" - Topic")
        .trim()
        .to_string();
    if !artist.is_empty() {
        return TrackQuery {
            title,
            artist,
            album: album.trim().to_string(),
            duration_ms,
        };
    }
    if let Some((left, right)) = title.split_once(" - ") {
        let left = left.trim();
        let right = right.trim();
        if !left.is_empty() && !right.is_empty() {
            return TrackQuery {
                title: right.to_string(),
                artist: left.to_string(),
                album: album.trim().to_string(),
                duration_ms,
            };
        }
    }
    TrackQuery {
        title,
        artist: String::new(),
        album: album.trim().to_string(),
        duration_ms,
    }
}

fn clean_media_text(input: &str) -> String {
    let mut text = input.trim().to_string();
    if let Some(rest) = text.strip_prefix('(') {
        if let Some((inside, after)) = rest.split_once(')') {
            if inside.chars().all(|c| c.is_ascii_digit()) {
                text = after.trim().to_string();
            }
        }
    }
    for suffix in [" - YouTube Music", " - YouTube"] {
        if let Some(stripped) = text.strip_suffix(suffix) {
            text = stripped.trim().to_string();
        }
    }
    strip_noise_parentheticals(&text)
}

fn strip_noise_parentheticals(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('(') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start + 1..].find(')') else {
            out.push_str(&rest[start..]);
            return collapse_space(&out);
        };
        let inside = &rest[start + 1..start + 1 + end];
        let lower = inside.to_lowercase();
        let noise = lower.contains("official")
            || lower.contains(" of ")
            || lower.contains("lyric")
            || lower.contains("audio")
            || lower.contains("video")
            || lower.starts_with("feat");
        if !noise {
            out.push('(');
            out.push_str(inside);
            out.push(')');
        }
        rest = &rest[start + 1 + end + 1..];
    }
    out.push_str(rest);
    collapse_space(&out)
}

fn collapse_space(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Deserialize)]
struct ProviderLyrics {
    #[serde(default)]
    lyrics: Option<String>,
    #[serde(default)]
    ttml: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BiniResponse {
    #[serde(default)]
    results: Vec<BiniHit>,
}

#[derive(Debug, Deserialize)]
struct BiniHit {
    #[serde(default)]
    artist_name: String,
    #[serde(default)]
    duration: f64,
    #[serde(default, rename = "lyricsUrl")]
    lyrics_url: String,
    #[serde(default)]
    track_name: String,
}

#[derive(Debug, Deserialize)]
struct LrcRecord {
    #[serde(default, rename = "trackName")]
    track_name: String,
    #[serde(default, rename = "artistName")]
    artist_name: String,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    instrumental: bool,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
}

impl LrcRecord {
    fn to_lyrics(self, source: &str, synced_only: bool) -> Option<Lyrics> {
        if self.instrumental {
            return Some(Lyrics {
                lines: Vec::new(),
                file_offset_ms: 0,
                instrumental: true,
                synced: false,
                source: source.to_string(),
            });
        }
        if let Some(synced) = self.synced_lyrics.filter(|text| !text.trim().is_empty()) {
            let (lines, file_offset_ms) = parse_lrc(&synced);
            if !lines.is_empty() {
                return Some(Lyrics {
                    lines,
                    file_offset_ms,
                    instrumental: false,
                    synced: true,
                    source: source.to_string(),
                });
            }
        }
        if synced_only {
            return None;
        }
        let lines = self
            .plain_lyrics
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|text| LyricLine {
                at_ms: 0,
                text: text.to_string(),
            })
            .collect::<Vec<_>>();
        if lines.is_empty() {
            return None;
        }
        Some(Lyrics {
            lines,
            file_offset_ms: 0,
            instrumental: false,
            synced: false,
            source: source.to_string(),
        })
    }
}

pub fn parse_lrc(src: &str) -> (Vec<LyricLine>, i64) {
    let mut file_offset_ms = 0i64;
    let mut lines = Vec::new();
    for raw in src.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(inner) = tagged(line, "offset") {
            file_offset_ms = inner.parse().unwrap_or(0);
            continue;
        }
        let (stamps, text) = split_stamps(line);
        if stamps.is_empty() || text.is_empty() {
            continue;
        }
        for at_ms in stamps {
            lines.push(LyricLine {
                at_ms,
                text: text.clone(),
            });
        }
    }
    lines.sort_by_key(|line| line.at_ms);
    (lines, file_offset_ms)
}

fn tagged<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let rest = line.strip_prefix('[')?.strip_prefix(name)?;
    let rest = rest.strip_prefix(':')?;
    rest.strip_suffix(']')
}

fn split_stamps(line: &str) -> (Vec<u32>, String) {
    let mut stamps = Vec::new();
    let mut rest = line;
    while let Some(end) = rest.strip_prefix('[').and_then(|body| body.find(']')) {
        let tag = &rest[1..end + 1];
        let Some(at_ms) = parse_timestamp(tag) else {
            break;
        };
        stamps.push(at_ms);
        rest = &rest[end + 2..];
    }
    (stamps, rest.trim().to_string())
}

/// `mm:ss`, `mm:ss.xx`, or `mm:ss.xxx`.
fn parse_timestamp(tag: &str) -> Option<u32> {
    let (minutes, seconds) = tag.split_once(':')?;
    if !minutes.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let minutes: u32 = minutes.parse().ok()?;
    let (whole, frac) = match seconds.split_once(['.', ':']) {
        Some((whole, frac)) => (whole, frac),
        None => (seconds, ""),
    };
    let whole: u32 = whole.parse().ok()?;
    let millis = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().filter(|c| c.is_ascii_digit()).take(3).collect();
        if digits.is_empty() {
            0
        } else {
            format!("{digits:0<3}").parse().unwrap_or(0)
        }
    };
    Some(minutes.saturating_mul(60_000) + whole.saturating_mul(1000) + millis)
}

fn parse_ttml(src: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut rest = src;
    while let Some(start) = find_paragraph(rest) {
        let after = &rest[start..];
        let Some(tag_end) = after.find('>') else { break };
        let open = &after[..=tag_end];
        rest = &after[tag_end + 1..];
        if open.ends_with("/>") {
            continue;
        }
        let Some(begin) = attr_value(open, "begin") else { continue };
        let Some(close) = rest.to_ascii_lowercase().find("</p>") else { break };
        let inner = &rest[..close];
        rest = &rest[close + 4..];
        let text = strip_tags(inner);
        if text.is_empty() {
            continue;
        }
        if let Some(at_ms) = parse_ttml_time(&begin) {
            lines.push(LyricLine { at_ms, text });
        }
    }
    lines
}

fn find_paragraph(src: &str) -> Option<usize> {
    let lower = src.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("<p") {
        let at = from + rel;
        let next = lower[at + 2..].chars().next();
        if matches!(next, Some(' ' | '\t' | '\n' | '\r' | '>' | '/')) {
            return Some(at);
        }
        from = at + 2;
    }
    None
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let key = format!("{name}=\"");
    let start = lower.find(&key)? + key.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(decode_entities(&rest[..end]))
}

fn parse_ttml_time(raw: &str) -> Option<u32> {
    let raw = raw.trim();
    if let Some(ms) = raw.strip_suffix("ms") {
        return ms.trim().parse::<f64>().ok().map(|n| n.round() as u32);
    }
    if let Some(seconds) = raw.strip_suffix('s') {
        if !seconds.contains(':') {
            return seconds
                .trim()
                .parse::<f64>()
                .ok()
                .map(|n| (n * 1000.0).round() as u32);
        }
    }
    if raw.contains(':') {
        let parts: Vec<&str> = raw.trim_end_matches('s').split(':').collect();
        let (hours, minutes, seconds) = match parts.as_slice() {
            [minutes, seconds] => (0.0, minutes.parse::<f64>().ok()?, seconds.parse::<f64>().ok()?),
            [hours, minutes, seconds] => (
                hours.parse::<f64>().ok()?,
                minutes.parse::<f64>().ok()?,
                seconds.parse::<f64>().ok()?,
            ),
            _ => return None,
        };
        return Some(((hours * 3600.0 + minutes * 60.0 + seconds) * 1000.0).round() as u32);
    }
    raw.parse::<f64>().ok().map(|seconds| (seconds * 1000.0).round() as u32)
}

fn parse_qrc(xml: &str, title: &str, artist: &str) -> (Vec<LyricLine>, i64) {
    let body = qrc_body(xml);
    let mut file_offset_ms = 0i64;
    let mut lines = Vec::new();
    for raw in body.lines() {
        let line = raw.trim();
        if let Some(inner) = tagged(line, "offset") {
            file_offset_ms = inner.parse().unwrap_or(0);
            continue;
        }
        let Some(rest) = line.strip_prefix('[') else { continue };
        let Some((nums, after)) = rest.split_once(']') else { continue };
        let Some((start, _)) = nums.split_once(',') else { continue };
        let Ok(at_ms) = start.parse::<u32>() else { continue };
        let text = strip_qrc_words(after);
        if text.is_empty() || is_credit(&text) || is_singer_tag(&text) || is_title_echo(&text, title, artist) {
            continue;
        }
        lines.push(LyricLine { at_ms, text });
    }
    (lines, file_offset_ms)
}

fn qrc_body(xml: &str) -> String {
    let key = "LyricContent=\"";
    let Some(start) = xml.find(key) else {
        return decode_entities(xml);
    };
    let mut body = String::new();
    for c in xml[start + key.len()..].chars() {
        if c == '"' {
            break;
        }
        body.push(c);
    }
    decode_entities(&body)
}

fn strip_qrc_words(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('(') {
        let after = &rest[start + 1..];
        if let Some(end) = after.find(')') {
            let token = &after[..end];
            let timing = token.split_once(',').is_some_and(|(left, right)| {
                !left.is_empty()
                    && !right.is_empty()
                    && left.chars().all(|c| c.is_ascii_digit())
                    && right.chars().all(|c| c.is_ascii_digit())
            });
            if timing {
                out.push_str(&rest[..start]);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(&rest[..=start]);
        rest = &rest[start + 1..];
    }
    out.push_str(rest);
    collapse_space(&out)
}

fn is_credit(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.starts_with("lyrics by")
        || lower.starts_with("composed by")
        || lower.starts_with("arranged by")
        || lower.starts_with("produced by")
        || lower.starts_with("producer")
        || text.contains("作词")
        || text.contains("作曲")
        || text.contains("编曲")
        || text.contains("制作人")
}

fn is_singer_tag(text: &str) -> bool {
    let text = text.trim();
    (text.ends_with(':') || text.ends_with('：')) && text.chars().count() < 40
}

fn is_title_echo(text: &str, title: &str, artist: &str) -> bool {
    let text = fold(text);
    let title = fold(title);
    let artist = fold(artist);
    if title.is_empty() {
        return false;
    }
    text == title || (!artist.is_empty() && (text == format!("{title}-{artist}") || text == format!("{artist}-{title}")))
}

fn strip_tags(input: &str) -> String {
    let mut out = String::new();
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c == '<' {
            for next in chars.by_ref() {
                if next == '>' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    collapse_space(&decode_entities(&out))
}

fn decode_entities(input: &str) -> String {
    input
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_centiseconds_and_shared_timestamps() {
        let (lines, offset) = parse_lrc(
            "[offset:+250]\n[00:01.50][00:04.2] hello\n[ar:someone]\n[00:09.005] next\n",
        );
        assert_eq!(offset, 250);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].at_ms, 1_500);
        assert_eq!(lines[1].at_ms, 4_200);
        assert_eq!(lines[2].at_ms, 9_005);
        assert_eq!(lines[0].text, "hello");
    }

    #[test]
    fn current_line_is_the_latest_started_one() {
        let lines = vec![
            LyricLine { at_ms: 0, text: "a".into() },
            LyricLine { at_ms: 1_000, text: "b".into() },
            LyricLine { at_ms: 2_000, text: "c".into() },
        ];
        assert_eq!(current_index(&lines, -1), None);
        assert_eq!(current_index(&lines, 0), Some(0));
        assert_eq!(current_index(&lines, 999), Some(0));
        assert_eq!(current_index(&lines, 1_500), Some(1));
        assert_eq!(current_index(&lines, 9_000), Some(2));
    }

    #[test]
    fn splits_youtube_style_titles_when_artist_is_missing() {
        let query = query_from_parts(
            "(14) Thịnh Suy - Ca Theo Đàn (10 of Thinhsuynghi) - YouTube",
            "",
            "",
            180_000,
        );
        assert_eq!(query.artist, "Thịnh Suy");
        assert_eq!(query.title, "Ca Theo Đàn");
    }

    #[test]
    fn ttml_uses_paragraph_begin_and_drops_word_spans() {
        let lines = parse_ttml(
            r#"<p begin="18.358" end="21.834">Tôi nhận <span begin="18.4s">ra</span></p>"#,
        );
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].at_ms, 18_358);
        assert_eq!(lines[0].text, "Tôi nhận ra");
    }

    #[test]
    fn qrc_keeps_the_line_and_drops_credits() {
        let xml = r#"<Lyric_1 LyricContent="[offset:40]
[5767,324]Wanderlust (5767,100)- (5867,100)The (5967,100)Weeknd
[6091,2858]Lyrics (6091,125)by (6216,117)QUENNEVILLE
[12765,2000]Let (12765,100)it (12865,100)come
"/>"#;
        let (lines, offset) = parse_qrc(xml, "Wanderlust", "The Weeknd");
        assert_eq!(offset, 40);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].at_ms, 12_765);
        assert_eq!(lines[0].text, "Let it come");
    }

    #[test]
    fn bini_prefers_the_duration_match() {
        let hits = vec![
            BiniHit {
                artist_name: "Tùng".into(),
                duration: 299.0,
                lyrics_url: "live".into(),
                track_name: "Ca Theo Đàn – live".into(),
            },
            BiniHit {
                artist_name: "Thịnh Suy".into(),
                duration: 288.0,
                lyrics_url: "studio".into(),
                track_name: "Ca Theo Đàn".into(),
            },
        ];
        let query = TrackQuery {
            title: "Ca Theo Đàn".into(),
            artist: "Thịnh Suy".into(),
            album: String::new(),
            duration_ms: 288_000,
        };
        assert_eq!(pick_bini(&hits, &query).unwrap().lyrics_url, "studio");
    }
}
