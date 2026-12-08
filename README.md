# DIW

A lightweight Dynamic Island for Windows: now playing, synced lyrics, a focus timer, and clipboard history in a small notch at the top of the screen.

## Features

- **Media** — reads Now Playing via GSMTC (Spotify, Chrome, YouTube Music, and more), play/pause/prev/next, scrub the progress bar, adjust system volume
- **Lyrics** — fetches synced lyrics (LRCLIB and other providers), highlights the current line, lets you pick another lyric version
- **Focus** — quick Pomodoro-style timer with an optional end chime
- **Clipboard** — recent copies (text, links, images) kept in memory
- **UI** — compact idle pill, hover to expand; colors follow album art; tray icon stays in Hidden icons; no taskbar button

## Requirements

- Windows 10/11
- [Rust](https://rustup.rs/) (to build from source)

## Run from source

```bash
cargo run
```

Release build:

```bash
cargo build --release
# binary: target/release/diw.exe
```

## Quick start

1. Play music in an SMTC-capable app
2. The notch appears at the top center — hover to open Media / Focus / Clip
3. Use the quote button for lyrics; drag the progress bar to seek
4. Find **DIW** under system tray **Hidden icons**; the menu includes **Quit** (`Thoát`)

## Architecture

| Layer | Stack |
|-------|--------|
| Shell | Tauri 2 + static WebView (`ui/`) |
| Media / tray / volume / wave | Rust + WinRT / WASAPI |
| Lyrics | HTTP providers (LRCLIB, …) |

## Notes

- Clipboard history skips Windows-marked private content (e.g. password managers)
- Local `_ref/` checkouts are reference-only and are not in this repository
- Do not commit `.env`, keys, or credentials

## License

DIW source in this repository — use and modify as you like. Do not copy GPL reference projects wholesale into this tree.
