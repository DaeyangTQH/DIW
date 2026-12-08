# DIW

Dynamic Island nhẹ cho Windows: theo dõi nhạc đang phát, lời đồng bộ, Focus timer và lịch sử clipboard trong một notch nhỏ ở mép trên màn hình.

## Tính năng

- **Media** — đọc Now Playing qua GSMTC (Spotify, Chrome, YouTube Music…), play/pause/prev/next, tua trên thanh tiến độ, chỉnh âm lượng hệ thống
- **Lời bài hát** — tìm lời đồng bộ (LRCLIB và các nguồn khác), highlight dòng đang hát, chọn bản lời khác
- **Focus** — Pomodoro / timer nhanh, tùy chọn tiếng chuông khi hết phiên
- **Clipboard** — lịch sử copy gần đây (text, link, ảnh), giữ trong RAM
- **UI** — pill nhỏ khi nghỉ, hover để mở; màu theo artwork; tray icon trong Hidden icons; không hiện trên taskbar

## Yêu cầu

- Windows 10/11
- [Rust](https://rustup.rs/) (để build từ source)

## Chạy từ source

```bash
cargo run
```

Bản release:

```bash
cargo build --release
# binary: target/release/diw.exe
```

## Dùng nhanh

1. Bật nhạc trên một app hỗ trợ SMTC
2. Notch hiện ở giữa mép trên — hover để mở Media / Focus / Clip
3. Bấm nút quote để mở cột lời; kéo thanh tiến độ để tua
4. Icon DIW nằm trong khu vực **Hidden icons** trên khay hệ thống; menu có mục **Thoát**

## Kiến trúc ngắn

| Phần | Công nghệ |
|------|-----------|
| Shell | Tauri 2 + WebView tĩnh (`ui/`) |
| Media / tray / volume / wave | Rust + WinRT / WASAPI |
| Lyrics | HTTP providers (LRCLIB, …) |

## Ghi chú

- Clipboard history không lưu mật khẩu được Windows đánh dấu private
- `_ref/` (nếu có trên máy local) là tài liệu tham khảo, không nằm trong repo
- Không commit `.env`, key hay credential

## Giấy phép

Mã nguồn DIW trong repo này — dùng / sửa tùy bạn. Không sao chép nguyên mã các dự án GPL tham khảo.
