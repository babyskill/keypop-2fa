# SECURITY — mô hình đe doạ

## Tài sản cần bảo vệ
Secret TOTP của các tài khoản. Mất secret = kẻ tấn công tự sinh mã 2FA mãi mãi cho tới khi chủ tài khoản đặt lại 2FA.

## KeyPop bảo vệ bằng gì
- **Mã hoá lúc nghỉ:** vault dùng Argon2id (m=64MiB, t=3, p=2) dẫn xuất khoá từ mật khẩu chính, mã hoá XChaCha20-Poly1305 (AEAD — sửa file là phát hiện được).
- **Tách dữ liệu:** history/config/audit không chứa secret và không chứa mã đã sinh.
- **MCP tối thiểu:** không tồn tại tool nào trả secret hay export vault. Agent chỉ nhận mã hiện hành (vốn tự hết hạn sau ≤30 giây).
- **Audit:** mọi lần sinh mã (popup, CLI, MCP) ghi 1 dòng audit không chứa mã.

## Những rủi ro còn lại — nói thẳng
1. **Máy đã bị chiếm quyền người dùng** thì mọi app 2FA trên máy đó đều thua, KeyPop không ngoại lệ. Đây là đánh đổi có ý thức để lấy tốc độ và MCP.
2. **Mật khẩu chính trong biến môi trường của MCP config** (cách dùng v1) bị lộ nếu file config bị lộ. Giảm thiểu ở Pha 2 bằng Keychain của OS. Trong lúc chờ: đặt quyền file `600`, đừng commit config lên git.
3. **Clipboard** giữ mã sau khi copy — các app khác trên máy đọc được clipboard. Popup có tuỳ chọn tự xoá clipboard sau 20 giây (bật mặc định trong config mẫu ở Pha 1).
4. **Agent được cấp MCP** đồng nghĩa agent lấy được mã của mọi tài khoản trong vault khi vault đang mở. Chỉ đăng ký MCP server này cho client mà bạn tin, và xem audit log định kỳ.

## Việc cố ý không làm
- Không gửi secret/mã qua mạng trong mọi trường hợp. MCP chạy stdio tại chỗ.
- Không "đồng bộ tiện lợi" lên cloud.
- Không có cơ chế khôi phục mật khẩu chính — quên mật khẩu = vault mất, phải đặt lại 2FA ở từng dịch vụ (điện thoại vẫn giữ bản sao dự phòng vì lý do này).
