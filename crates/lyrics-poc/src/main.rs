//! Live lyrics in the terminal, to check how well SMTC positions line up with
//! LRCLIB timings before any of this goes behind a UI.
//!
//! Left/Right nudge the offset by 50 ms, Up/Down by 250 ms, `0` resets it and
//! `q` quits. Whatever offset reads right here is the default the island
//! should ship with.

use std::io::{Write, stdout};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEventKind};
use crossterm::style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor};
use crossterm::{cursor, event, execute, queue, terminal};
use island_core::{Lyrics, Playback, TrackId};
use island_lyrics::{LyricsClient, Outcome};
use island_win::MediaWatcher;

/// How often to ask SMTC for the timeline. Between these, the position comes
/// from the local clock in `Playback`.
const POLL_PLAYING: Duration = Duration::from_millis(500);
const POLL_IDLE: Duration = Duration::from_millis(1500);
/// Redraw rate. Fast enough that a line lands on the beat.
const FRAME: Duration = Duration::from_millis(50);
/// Lines of context drawn either side of the active one.
const CONTEXT: usize = 3;

fn main() -> Result<()> {
    let (track_tx, lyrics_rx) = spawn_lyrics_worker()?;

    let mut watcher = MediaWatcher::new();
    let mut ui = Ui::new()?;

    let mut track = TrackId::default();
    let mut app_id = String::new();
    let mut playback = Playback::default();
    let mut lyrics: Option<Outcome> = None;
    let mut offset_ms: i64 = 0;
    let mut next_poll = Instant::now();

    loop {
        if Instant::now() >= next_poll {
            let snapshot = watcher.read().ok().flatten();
            match snapshot {
                Some(s) => {
                    if s.track != track {
                        track = s.track.clone();
                        lyrics = None;
                        let _ = track_tx.send(s.track.clone());
                    }
                    app_id = s.app_id;
                    playback.update(s.playing, s.position_ms, s.track.duration_ms);
                    next_poll = Instant::now()
                        + if s.playing { POLL_PLAYING } else { POLL_IDLE };
                }
                None => {
                    track = TrackId::default();
                    playback = Playback::default();
                    lyrics = None;
                    next_poll = Instant::now() + POLL_IDLE;
                }
            }
        }

        match lyrics_rx.try_recv() {
            Ok((for_track, outcome)) if for_track == track => lyrics = Some(outcome),
            Ok(_) => {}
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }

        ui.draw(&track, &app_id, &playback, lyrics.as_ref(), offset_ms)?;

        if event::poll(FRAME)?
            && let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => break,
                KeyCode::Left => offset_ms -= 50,
                KeyCode::Right => offset_ms += 50,
                KeyCode::Down => offset_ms -= 250,
                KeyCode::Up => offset_ms += 250,
                KeyCode::Char('0') => offset_ms = 0,
                _ => {}
            }
        }
    }
    Ok(())
}

/// Lookups run off the render thread: LRCLIB takes a second or two and would
/// otherwise stall the display at every track change.
fn spawn_lyrics_worker() -> Result<(Sender<TrackId>, Receiver<(TrackId, Outcome)>)> {
    let (track_tx, track_rx) = channel::<TrackId>();
    let (out_tx, out_rx) = channel::<(TrackId, Outcome)>();
    let mut client = LyricsClient::new()?;

    std::thread::spawn(move || {
        while let Ok(track) = track_rx.recv() {
            if track.is_empty() {
                continue;
            }
            let outcome = client.get(&track).cloned().unwrap_or(Outcome::Missing);
            if out_tx.send((track, outcome)).is_err() {
                break;
            }
        }
    });

    Ok((track_tx, out_rx))
}

struct Ui {
    out: std::io::Stdout,
}

impl Ui {
    fn new() -> Result<Self> {
        terminal::enable_raw_mode()?;
        let mut out = stdout();
        execute!(out, terminal::EnterAlternateScreen, cursor::Hide)?;
        Ok(Self { out })
    }

    fn draw(
        &mut self,
        track: &TrackId,
        app_id: &str,
        playback: &Playback,
        lyrics: Option<&Outcome>,
        offset_ms: i64,
    ) -> Result<()> {
        queue!(
            self.out,
            terminal::Clear(terminal::ClearType::All),
            cursor::MoveTo(0, 0)
        )?;

        if track.is_empty() {
            self.dim("  no media session — start playing something\r\n")?;
            self.footer(offset_ms)?;
            return self.out.flush().map_err(Into::into);
        }

        let position = playback.position_ms();
        queue!(
            self.out,
            SetAttribute(Attribute::Bold),
            Print(format!("  {}\r\n", track.title)),
            SetAttribute(Attribute::Reset),
        )?;
        self.dim(&format!(
            "  {}  ·  {}\r\n\r\n",
            track.artist,
            short_app(app_id)
        ))?;
        self.dim(&format!(
            "  {} / {}  {}  {}\r\n\r\n",
            clock(position),
            clock(track.duration_ms),
            bar(position, track.duration_ms),
            if playback.playing { "▶" } else { "❚❚" },
        ))?;

        match lyrics {
            None => self.dim("  looking up lyrics…\r\n")?,
            Some(Outcome::Missing) => self.dim("  no lyrics found on LRCLIB\r\n")?,
            Some(Outcome::Instrumental) => self.dim("  instrumental\r\n")?,
            Some(Outcome::Plain(_)) => {
                self.dim("  only unsynced lyrics available for this track\r\n")?
            }
            Some(Outcome::Synced(l)) => self.draw_synced(l, position, offset_ms)?,
        }

        self.footer(offset_ms)?;
        self.out.flush()?;
        Ok(())
    }

    fn draw_synced(&mut self, lyrics: &Lyrics, position: u64, offset_ms: i64) -> Result<()> {
        let active = lyrics.active_index(position, offset_ms);
        // Before the first line there is no active index, so anchor the window
        // at the top instead of hiding the upcoming lines.
        let anchor = active.unwrap_or(0);
        let first = anchor.saturating_sub(CONTEXT);
        let last = (anchor + CONTEXT).min(lyrics.lines.len().saturating_sub(1));

        for i in first..=last {
            let line = &lyrics.lines[i];
            let text = if line.text.trim().is_empty() {
                "♪"
            } else {
                &line.text
            };
            if Some(i) == active {
                queue!(
                    self.out,
                    SetForegroundColor(Color::Cyan),
                    SetAttribute(Attribute::Bold),
                    Print(format!("  ▸ {text}\r\n")),
                    SetAttribute(Attribute::Reset),
                    ResetColor,
                )?;
            } else {
                self.dim(&format!("    {text}\r\n"))?;
            }
        }

        // The gap to the next line is the clearest signal of a bad offset: it
        // should hit zero exactly as you hear the words.
        if let Some(next) = lyrics.lines.get(active.map_or(0, |i| i + 1)) {
            let t = (position as i64 + lyrics.offset_ms + offset_ms).max(0) as u64;
            self.dim(&format!(
                "\r\n  next in {:>5}ms\r\n",
                next.at_ms.saturating_sub(t)
            ))?;
        }
        Ok(())
    }

    fn footer(&mut self, offset_ms: i64) -> Result<()> {
        self.dim(&format!(
            "\r\n  offset {offset_ms:+}ms   ←/→ 50ms   ↑/↓ 250ms   0 reset   q quit\r\n"
        ))?;
        Ok(())
    }

    fn dim(&mut self, s: &str) -> Result<()> {
        queue!(
            self.out,
            SetForegroundColor(Color::DarkGrey),
            Print(s),
            ResetColor
        )?;
        Ok(())
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = execute!(self.out, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn bar(position: u64, duration: u64) -> String {
    const WIDTH: usize = 24;
    let filled = if duration == 0 {
        0
    } else {
        (position as f64 / duration as f64 * WIDTH as f64).round() as usize
    };
    let filled = filled.min(WIDTH);
    format!("{}{}", "━".repeat(filled), "─".repeat(WIDTH - filled))
}

/// `Spotify.exe` and `308046B0AF4A39CB` alike reduced to something readable.
fn short_app(app_id: &str) -> String {
    let tail = app_id
        .rsplit(['\\', '!'])
        .next()
        .unwrap_or(app_id)
        .trim_end_matches(".exe");
    if tail.is_empty() { "unknown" } else { tail }.to_string()
}
