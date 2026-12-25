# DevQN Term

Một cửa sổ cho mọi server: SSH, RDP, SFTP, FTP, VNC, Telnet, serial và terminal trên máy.
Miễn phí, mã nguồn mở (MIT), không giới hạn số phiên. Dùng cho Windows, macOS và Linux.

[English](README.md)

## Tải về

**[Tải bản cho Windows](https://github.com/ngduydu/devqn-term/releases/latest/download/DevQN-Term-setup.exe)** · [Mọi phiên bản](https://github.com/ngduydu/devqn-term/releases)

Bản cài chưa ký số nên Windows có thể cảnh báo: chọn *More info*, rồi *Run anyway*.
Trên macOS và Linux hiện cần [tự build](README.md#build).

## Có gì

- Phiên xếp theo thư mục, kéo thả, đánh dấu màu (ví dụ PROD màu đỏ), ghi chú
- `Ctrl+Shift+P` tìm mọi phiên, tab và lệnh, gõ không dấu cũng ra
- SSH kèm khung file, sửa file ngay trên server, thanh CPU/RAM/ổ đĩa/mạng, tunnel, đi qua máy trung gian, tự kết nối lại
- Quản lý file hai khung như FileZilla cho SFTP, FTP, FTPS và cả phiên SSH: kéo thả, hàng đợi có tốc độ và tạm dừng, đứt mạng thì truyền tiếp, đồng bộ thư mục, so sánh file, chép thẳng từ server này sang server kia
- **Hoàn tác cho server**: đẩy nhầm, sửa nhầm hay xóa nhầm thì bấm một nút là trở lại như cũ, chạy cả qua FTP, không cài gì lên server
- Tự đẩy file: lưu trên máy là lên server ngay
- Gõ vào mọi tab SSH cùng lúc, hoặc chạy một lệnh trên nhiều server rồi xem kết quả từng máy
- Lệnh mẫu có ô hỏi giá trị `{{tên}}`, ghi lại thao tác gõ
- RDP dùng bộ riêng của app (IronRDP) trên mọi hệ điều hành: copy/dán cả chữ và file, tiếng, đổi cỡ, toàn màn hình. Trên Windows mọi phím tắt và bộ gõ tiếng Việt đều chạy thẳng trên server, kéo thả được file từ Explorer
- Bật server HTTP, FTP, TFTP để chia sẻ một thư mục trên máy, không giới hạn thời gian
- VNC, FTP/FTPS, Telnet, serial, PowerShell, CMD, WSL
- Quét port, tra DNS, ping, traceroute, bật máy từ xa, tạo SSH key và cài lên server
- Chia 2 hoặc 4 khung, giao diện sáng/tối, tiếng Việt và tiếng Anh

## Nhập phiên từ tool khác

MobaXterm, PuTTY, KiTTY, WinSCP, mRemoteNG, RDCMan, FileZilla, Xshell, SecureCRT, Remmina, electerm, `~/.ssh/config`, `.rdp`, CSV.

App chỉ đọc tên, thư mục, host, port, user và đường dẫn key. **Không đọc mật khẩu đã lưu.**

## Bảo mật

Mật khẩu nằm trong kho mật khẩu của hệ điều hành, chỉ lưu khi bạn chọn. Có thể đặt thêm mật khẩu chủ để mã hóa. App không gửi dữ liệu đi đâu ngoài các server bạn mở.

Cách build và đóng góp: xem [README.md](README.md) và [CONTRIBUTING.md](CONTRIBUTING.md) (tiếng Anh).
