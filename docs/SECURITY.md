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
2. **Mật khẩu chính trong biến môi trường của MCP config** (cách dùng v1) bị lộ nếu file config bị lộ. ĐÃ CÓ đường thay thế: `keypop keychain enable` lưu mật khẩu vào macOS Keychain (đã kiểm chứng mở khoá trước khi lưu) để MCP/popup không cần biến môi trường nữa. Đánh đổi của Keychain: tiến trình chạy bằng user macOS của bạn khi Keychain đang mở khoá thì đọc được mục này — đổi lại mật khẩu không nằm trong bất kỳ file cấu hình nào. Nếu vẫn dùng biến môi trường: đặt quyền file `600`, đừng commit config lên git.
3. **Clipboard** giữ mã sau khi copy — các app khác trên máy đọc được clipboard. Popup có tuỳ chọn tự xoá clipboard sau 20 giây (bật mặc định trong config mẫu ở Pha 1).
4. **Agent được cấp MCP** đồng nghĩa agent lấy được mã của mọi tài khoản trong vault khi vault đang mở. Chỉ đăng ký MCP server này cho client mà bạn tin, và xem audit log định kỳ.

## Đồng bộ iCloud (tuỳ chọn, tắt mặc định)

- Bật bằng `keypop sync icloud`: file vault chuyển vào iCloud Drive. Thứ duy nhất rời khỏi máy là **bản mã hoá** (Argon2id + XChaCha20-Poly1305) — iCloud không có mật khẩu, không có khoá, không giải được gì. Đây là đồng bộ file mù, không phải "đồng bộ tiện lợi" kiểu gửi secret lên server.
- Mọi máy đồng bộ phải dùng **chung một mật khẩu chính** — máy nào đặt mật khẩu khác sẽ không mở được vault (AEAD từ chối).
- Hợp nhất khi hai máy ghi lệch nhau: theo từng tài khoản, bản có `updated_at` mới nhất thắng; lần xoá được ghi tombstone trong payload mã hoá (giữ 90 ngày) để máy cũ không hồi sinh tài khoản đã xoá. Tắt sync (`keypop sync off`) luôn chép bản iCloud — bản đang sống — về máy, bản local cũ được sao lưu thành `vault.local-backup.enc` thay vì âm thầm quay lại dữ liệu cũ.
- History và audit log **không** đồng bộ: chúng ở yên trên từng máy.
- Đánh đổi: vault thừa hưởng rủi ro của tài khoản iCloud ở mức file mã hoá (kẻ có file vẫn phải brute-force mật khẩu chính qua Argon2id), và phụ thuộc iCloud Drive còn hoạt động/tải được file về.

## Việc cố ý không làm
- Không gửi secret/mã qua mạng trong mọi trường hợp. MCP chạy stdio tại chỗ.
- Không đồng bộ dạng "tiện lợi" nào khác ngoài file vault đã mã hoá qua iCloud Drive ở trên.
- Không có cơ chế khôi phục mật khẩu chính — quên mật khẩu = vault mất, phải đặt lại 2FA ở từng dịch vụ (điện thoại vẫn giữ bản sao dự phòng vì lý do này).
