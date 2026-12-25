# DevQN Term

Trình quản lý phiên SSH và RDP cho Windows. Mã nguồn mở, không giới hạn số phiên.

*Open-source SSH/RDP/SFTP session manager for Windows. No session limit. The interface is in Vietnamese.*

> Bản 0.1, còn mới. Hãy thử với server không quan trọng trước.

## Có gì

- Cây phiên có thư mục: thêm, sửa, nhân bản, kéo thả, tìm theo tên, IP, user
- SSH bằng mật khẩu, private key hoặc OTP
- SFTP cạnh terminal: kéo thả để tải lên, tải xuống cả thư mục, sửa file trên server bằng Notepad
- RDP ngay trong tab
- Gõ một lần cho nhiều máy
- Nhập phiên SSH/RDP từ file `MobaXterm.ini` hoặc `.mxtsessions` (tự tìm file Moba đang dùng, không đọc mật khẩu, nhập lại không bị trùng)

## Phím tắt

| Phím | Việc |
|---|---|
| Bôi đen / chuột phải | Copy / dán |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy / dán |
| `Ctrl+Shift+F` | Tìm trong terminal |
| `Ctrl+Tab` | Đổi tab (khi đang ở terminal) |
| `Ctrl` + lăn chuột, `Ctrl+0` | Đổi cỡ chữ, về mặc định |
| `R` | Kết nối lại khi phiên đã ngắt |

## Build

Cần Windows 10 trở lên và .NET SDK 10. Chạy `build.cmd`, file chạy nằm ở `dist\DevQNTerm.exe`.
Terminal cần WebView2 Runtime, thường có sẵn trên Windows 10/11.

Test: `dotnet test tests/DevQNTerm.Tests`. Phần test với server SSH thật chỉ chạy khi đặt biến `DQT_SSH=user@host:port` và `DQT_KEY=đường-dẫn-private-key`.

## Dữ liệu và bảo mật

- Phiên lưu ở `%APPDATA%\DevQNTerm`. Tạo thư mục `data` cạnh file exe để chạy kiểu portable.
- Mật khẩu mã hóa bằng DPAPI, chỉ tài khoản Windows đã lưu mới giải mã được. Chép sang máy khác thì phải nhập lại.
- App nhớ khóa của từng server SSH và cảnh báo khi khóa thay đổi.
- File mở để sửa nằm tạm trong `%TEMP%\DevQNTerm`, xóa khi đóng tab.

## Giấy phép

MIT. Có dùng [xterm.js](https://github.com/xtermjs/xterm.js) (MIT), [SSH.NET](https://github.com/sshnet/SSH.NET) (MIT) và Microsoft WebView2 SDK.
Dự án độc lập, không liên quan tới Mobatek hay MobaXterm.
