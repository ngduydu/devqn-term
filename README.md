# DevQN Term

Trình quản lý phiên SSH, SFTP và RDP. Mã nguồn mở, không giới hạn số phiên. Viết bằng Rust, Tauri 2 và Svelte 5 để chạy trên Windows, macOS và Linux.

*Open-source SSH, SFTP and RDP session manager built with Rust, Tauri 2 and Svelte 5. No session limit. The interface is in Vietnamese.*

> Bản 0.2, còn mới. Hãy thử với server không quan trọng trước.

## Có gì

- Cây phiên có thư mục: thêm, sửa, nhân bản, kéo thả, tìm theo tên, IP, user, ghi chú
- SSH bằng mật khẩu, private key hoặc OTP; terminal của máy này trong cùng cửa sổ
- SFTP cạnh terminal: kéo thả để tải lên, tải cả thư mục, sửa file ngay trong app
- RDP trong tab, viết hoàn toàn bằng Rust (IronRDP), có NLA và đổi độ phân giải theo cửa sổ
- Gõ một lần cho nhiều máy SSH
- Nhập phiên SSH/RDP từ `MobaXterm.ini` hoặc `.mxtsessions` (không đọc mật khẩu)

Chưa có: SSH tunnel, macro, VNC, Telnet, X server, clipboard dạng file cho RDP.

## Phím tắt

| Phím | Việc |
|---|---|
| Bôi đen / chuột phải | Copy / dán |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy / dán |
| `Ctrl+Shift+F` | Tìm trong terminal |
| `Ctrl+Shift+N` / `P` / `W` | Phiên mới / tìm phiên / đóng tab |
| `Ctrl+Tab` | Đổi tab (khi không ở trong RDP) |
| `Ctrl` + lăn chuột, `Ctrl+0` | Đổi cỡ chữ, về mặc định |
| `Ctrl+Alt+Enter` | RDP toàn màn hình |
| `R` | Kết nối lại khi phiên đã ngắt |

## Build

Cần Node 22, Rust bản stable và các gói theo [hướng dẫn của Tauri](https://tauri.app/start/prerequisites/). Windows cần thêm CMake và NASM.

```
npm ci
npm run tauri dev      # chạy thử
npm run tauri build    # tạo bộ cài cho hệ điều hành đang dùng
```

Test: `cargo test` trong `src-tauri`. Test với server thật chỉ chạy khi đặt `DQT_SSH` hoặc `DQT_RDP` dạng `user:matkhau@host:port`, và `DQT_KEY` là đường dẫn private key.

## Dữ liệu và bảo mật

- Phiên nằm ở `%APPDATA%\DevQNTerm` (Windows), `~/Library/Application Support/DevQNTerm` (macOS), `~/.config/DevQNTerm` (Linux). Có thư mục `data` cạnh file chạy thì app dùng thư mục đó.
- Mật khẩu nằm trong kho của hệ điều hành: Windows Credential Manager, macOS Keychain hoặc Linux Secret Service. Không ghi vào file phiên.
- App ghi nhớ khóa SSH và chứng chỉ RDP của từng máy, cảnh báo khi chúng thay đổi.

## Giấy phép

MIT. Các thư viện chính: Tauri, russh, IronRDP, xterm.js, CodeMirror, Svelte.
Dự án độc lập, không liên quan tới Mobatek hay MobaXterm.
