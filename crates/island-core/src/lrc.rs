//! LRC parsing, including the enhanced (word-timed) variant.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub at_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub at_ms: u64,
    /// When the line stops being sung. Sources that know this let the UI fade a
    /// line out when it ends instead of holding it until the next one starts,
    /// which matters during instrumental gaps. `None` for plain LRC, which only
    /// records start times.
    pub end_ms: Option<u64>,
    pub text: String,
    /// Per-word timings, from enhanced LRC (`<00:12.34>`) or a Lyricsfile.
    /// Empty when the source is line-timed only.
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lyrics {
    /// Sorted by `at_ms`.
    pub lines: Vec<LyricLine>,
    /// From the `[offset:]` tag, in milliseconds. Positive shows lines earlier.
    pub offset_ms: i64,
    pub title: Option<String>,
    pub artist: Option<String>,
}

impl Lyrics {
    pub fn parse(src: &str) -> Self {
        let mut out = Lyrics::default();

        for raw in src.lines() {
            // A line is zero or more leading `[..]` groups followed by text.
            // Groups are either timestamps (several, when a line repeats) or
            // `key:value` metadata.
            let mut rest = raw.trim();
            let mut stamps = Vec::new();
            while let Some(close) = bracket_group(rest) {
                let inner = &rest[1..close];
                match parse_timestamp(inner) {
                    Some(ms) => stamps.push(ms),
                    None => out.take_tag(inner),
                }
                rest = rest[close + 1..].trim_start();
            }

            if stamps.is_empty() {
                continue;
            }
            let (text, words) = split_word_timings(rest);
            for at_ms in stamps {
                out.lines.push(LyricLine {
                    at_ms,
                    end_ms: None,
                    text: text.clone(),
                    words: words.clone(),
                });
            }
        }

        out.lines.sort_by_key(|l| l.at_ms);
        out
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Playback position translated into lyrics time.
    ///
    /// `user_offset_ms` is a manual nudge on top of the file's own offset;
    /// positive shows lines earlier. It exists because reported positions drift
    /// by a few hundred milliseconds depending on the player.
    pub fn effective_ms(&self, position_ms: u64, user_offset_ms: i64) -> u64 {
        (position_ms as i64 + self.offset_ms + user_offset_ms).max(0) as u64
    }

    /// Index of the line that should be showing at `position_ms`.
    pub fn active_index(&self, position_ms: u64, user_offset_ms: i64) -> Option<usize> {
        let t = self.effective_ms(position_ms, user_offset_ms);
        self.lines.partition_point(|l| l.at_ms <= t).checked_sub(1)
    }

    pub fn active(&self, position_ms: u64, user_offset_ms: i64) -> Option<&LyricLine> {
        self.lines
            .get(self.active_index(position_ms, user_offset_ms)?)
    }

    /// Index of the word being sung within `line_index`, for a karaoke-style
    /// highlight. `None` when the line has no word timings.
    pub fn active_word(
        &self,
        line_index: usize,
        position_ms: u64,
        user_offset_ms: i64,
    ) -> Option<usize> {
        let line = self.lines.get(line_index)?;
        let t = self.effective_ms(position_ms, user_offset_ms);
        line.words
            .partition_point(|w| w.at_ms <= t)
            .checked_sub(1)
            .filter(|_| !line.words.is_empty())
    }

    fn take_tag(&mut self, inner: &str) {
        let Some((key, value)) = inner.split_once(':') else {
            return;
        };
        let value = value.trim();
        match key.trim().to_lowercase().as_str() {
            "ti" => self.title = Some(value.to_string()),
            "ar" => self.artist = Some(value.to_string()),
            // `i64` rejects a leading plus, which `[offset:+500]` uses.
            "offset" => {
                if let Ok(ms) = value.trim_start_matches('+').parse::<i64>() {
                    self.offset_ms = ms;
                }
            }
            _ => {}
        }
    }
}

/// Byte index of the `]` closing a group at the start of `s`.
fn bracket_group(s: &str) -> Option<usize> {
    s.starts_with('[').then(|| s.find(']')).flatten()
}

/// `mm:ss`, `mm:ss.xx`, `mm:ss:cc` or `hh:mm:ss.xx` to milliseconds.
fn parse_timestamp(inner: &str) -> Option<u64> {
    if !inner.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let (head, frac) = match inner.split_once('.') {
        Some((h, f)) => (h, f),
        None => (inner, ""),
    };

    let nums: Vec<u64> = head
        .split(':')
        .map(|p| p.trim().parse::<u64>().ok())
        .collect::<Option<_>>()?;

    let mut ms = match nums.as_slice() {
        [m, s] => m * 60_000 + s * 1_000,
        // Three fields with no `.` is the old `[mm:ss:cc]` form, where the last
        // is centiseconds. LRC files carrying a real hour field do not occur.
        [m, s, cc] if frac.is_empty() => return Some(m * 60_000 + s * 1_000 + cc * 10),
        [h, m, s] => h * 3_600_000 + m * 60_000 + s * 1_000,
        _ => return None,
    };

    let digits: String = frac.chars().take_while(char::is_ascii_digit).collect();
    if !digits.is_empty() {
        let value: u64 = digits.parse().ok()?;
        ms += match digits.len() {
            1 => value * 100,
            2 => value * 10,
            n => value / 10u64.pow(n as u32 - 3),
        };
    }
    Some(ms)
}

/// Pull `<mm:ss.xx>` word stamps out of a line, returning the plain text and
/// the per-word timings.
fn split_word_timings(s: &str) -> (String, Vec<Word>) {
    if !s.contains('<') {
        return (s.trim().to_string(), Vec::new());
    }

    let mut text = String::with_capacity(s.len());
    // (timestamp, byte offset in `text` where that word starts)
    let mut stamps: Vec<(u64, usize)> = Vec::new();
    let mut rest = s;

    while let Some(open) = rest.find('<') {
        let Some(close) = rest[open..].find('>').map(|i| open + i) else {
            break;
        };
        match parse_timestamp(&rest[open + 1..close]) {
            Some(at_ms) => {
                text.push_str(&rest[..open]);
                stamps.push((at_ms, text.len()));
            }
            // Not a timestamp, so the angle brackets belong to the lyric.
            None => text.push_str(&rest[..=close]),
        }
        rest = &rest[close + 1..];
    }
    text.push_str(rest);

    let words = stamps
        .iter()
        .enumerate()
        .map(|(i, &(at_ms, start))| Word {
            at_ms,
            text: text
                .get(start..stamps.get(i + 1).map_or(text.len(), |&(_, next)| next))
                .unwrap_or_default()
                .to_string(),
        })
        .collect();

    (text.trim().to_string(), words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_timestamp_forms() {
        assert_eq!(parse_timestamp("00:12"), Some(12_000));
        assert_eq!(parse_timestamp("01:23.4"), Some(83_400));
        assert_eq!(parse_timestamp("01:23.45"), Some(83_450));
        assert_eq!(parse_timestamp("01:23.456"), Some(83_456));
        assert_eq!(parse_timestamp("01:23:45"), Some(83_450));
        assert_eq!(parse_timestamp("01:02:03.50"), Some(3_723_500));
        assert_eq!(parse_timestamp("ar"), None);
        assert_eq!(parse_timestamp("offset:+500"), None);
    }

    #[test]
    fn reads_tags_and_repeated_stamps() {
        let lrc = "[ar:Sơn Tùng M-TP]\n[ti:Chúng Ta Của Hiện Tại]\n[offset:+250]\n\
                   [00:10.00][01:10.00]điệp khúc\n[00:20.50]câu hai\n";
        let l = Lyrics::parse(lrc);
        assert_eq!(l.artist.as_deref(), Some("Sơn Tùng M-TP"));
        assert_eq!(l.title.as_deref(), Some("Chúng Ta Của Hiện Tại"));
        assert_eq!(l.offset_ms, 250);
        assert_eq!(l.lines.len(), 3);
        assert_eq!(l.lines[0].at_ms, 10_000);
        assert_eq!(l.lines[1].at_ms, 20_500);
        assert_eq!(l.lines[2].at_ms, 70_000);
        assert_eq!(l.lines[2].text, "điệp khúc");
    }

    #[test]
    fn negative_offset_tag() {
        assert_eq!(Lyrics::parse("[offset:-300]\n[00:01.00]a\n").offset_ms, -300);
    }

    #[test]
    fn finds_active_line_with_offset() {
        let l = Lyrics::parse("[00:10.00]a\n[00:20.00]b\n[00:30.00]c\n");
        assert_eq!(l.active_index(0, 0), None);
        assert_eq!(l.active_index(9_999, 0), None);
        assert_eq!(l.active_index(10_000, 0), Some(0));
        assert_eq!(l.active_index(25_000, 0), Some(1));
        assert_eq!(l.active_index(99_000, 0), Some(2));
        // A positive offset pulls the next line forward.
        assert_eq!(l.active_index(19_500, 600), Some(1));
        assert_eq!(l.active_index(10_200, -500), None);
    }

    #[test]
    fn splits_enhanced_word_timings() {
        let l = Lyrics::parse("[00:10.00]<00:10.00>Hello <00:10.50>world\n");
        let line = &l.lines[0];
        assert_eq!(line.text, "Hello world");
        assert_eq!(line.words.len(), 2);
        assert_eq!(line.words[0].at_ms, 10_000);
        assert_eq!(line.words[0].text, "Hello ");
        assert_eq!(line.words[1].at_ms, 10_500);
        assert_eq!(line.words[1].text, "world");
    }

    #[test]
    fn keeps_non_timestamp_angle_brackets() {
        let l = Lyrics::parse("[00:10.00]a <3 b\n");
        assert_eq!(l.lines[0].text, "a <3 b");
        assert!(l.lines[0].words.is_empty());
    }

    #[test]
    fn ignores_unsynced_lines() {
        let l = Lyrics::parse("just a plain lyric line\n[00:01.00]synced\n");
        assert_eq!(l.lines.len(), 1);
    }
}
