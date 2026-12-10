# SPEC — KeyPop 2FA

## 1. Bài toán

Người dùng dùng 2FA rất nhiều lần trong ngày (đăng nhập dịch vụ, OAuth, console…).
Mỗi lần lấy mã hiện nay tốn: tìm điện thoại / mở app / tìm đúng tài khoản / đọc mã / gõ lại —
và khi AI agent cần mã thì cả luồng việc phải dừng chờ người dùng trả lời.

Mục tiêu: **từ lúc cần mã tới lúc mã nằm trong clipboard < 2 giây**, và agent có thể
tự lấy mã qua MCP trong phạm vi người dùng đã cho phép.

## 2. Luồng chính

### 2.1 Popup (người dùng)
1. Bấm phím tắt toàn cục (mặc định `Cmd+K`, cấu hình được: `shift+k`, `cmd+shift+k`, …).
2. Popup nhỏ (~420×110, frameless, always-on-top, giữa-trên màn hình) hiện ra, focus sẵn vào ô input.
3. Dưới ô input là tối đa 5 gợi ý xếp theo **frecency** (tần suất × độ mới) — mở lên là thấy ngay tài khoản hay dùng nhất.
4. Gõ vài ký tự → lọc fuzzy theo issuer + account.
5. `Enter` → sinh mã hiện tại, copy vào clipboard, ghi history, đóng popup.
6. `Esc` / mất focus → đóng, không sinh mã, không ghi history.

### 2.2 MCP (agent)
1. Agent gọi `get_code` với query (vd `"chatgpt"`, `"github kien"`).
2. Server khớp fuzzy: đúng 1 ứng viên → trả mã + số giây còn lại.
3. Nhiều ứng viên ngang nhau → trả danh sách ứng viên (không kèm mã) để agent hỏi lại / chọn theo issuer.
4. Mọi lần lấy mã đều ghi vào history (kênh `mcp`) và audit log (thời gian + tài khoản + kênh, **không** ghi mã).

### 2.3 CLI (dự phòng / script)
`keypop code <query>`, `keypop recent`, `keypop add …`, `keypop import <file>`.

## 3. Dữ liệu

### Account
`id` (slug ổn định), `issuer`, `account` (email/tên), `secret` (base32, chỉ trong vault mã hoá),
`digits` (6/7/8, mặc định 6), `period` (30), `algorithm` (SHA1 mặc định), `created_at`, `tags[]`.

### Vault — `~/.keypop/vault.enc`
Envelope JSON: `{ version, kdf: argon2id(salt, m, t, p), cipher: xchacha20poly1305(nonce, ciphertext) }`.
Plaintext bên trong là JSON danh sách account. Mật khẩu chính không bao giờ được ghi xuống đĩa.

### History — `~/.keypop/history.json` (plaintext, cố ý)
Chỉ metadata: `{ account_id, last_used_at, use_count, last_channel }`.
Đây là nguồn cho frecency. Không chứa secret, không chứa mã đã sinh — lộ file này chỉ lộ "hay dùng tài khoản nào".

### Config — `~/.keypop/config.toml`
```toml
hotkey = "cmd+k"        # cmd+k | shift+k | cmd+shift+k | ctrl+space …
copy_on_enter = true
auto_hide_seconds = 0   # 0 = đóng ngay sau Enter
mcp_require_unlock = true
```

## 4. Bảo mật (tóm tắt — chi tiết ở SECURITY.md)

- Secret chỉ tồn tại dạng rõ trong RAM khi vault đang mở khoá.
- MCP không có tool đọc secret, không có tool export.
- `add_account` qua MCP chỉ chạy khi vault đang mở khoá ở phiên người dùng — agent không tự mở khoá được bằng mật khẩu nó không có.
- Audit log tách khỏi history: `~/.keypop/audit.log` (thời gian, kênh, account_id, kết quả) — để người dùng soi lại agent đã lấy mã cho tài khoản nào, lúc nào.
- Giai đoạn 2 (ĐÃ XONG cho macOS): mật khẩu chính lưu trong macOS Keychain (`keypop keychain enable`), MCP server và popup mở khoá qua Keychain thay vì biến môi trường. Windows Credential Manager chưa làm.

## 5. Ngoài phạm vi (v1)

- Không đồng bộ cloud, không tài khoản người dùng, không telemetry.
- Không thay thế hoàn toàn app Authenticator trên điện thoại (điện thoại vẫn là bản sao dự phòng).
- Không hỗ trợ push-approval 2FA của riêng từng hãng (Microsoft/Google prompt) — chỉ TOTP/HOTP chuẩn.
- Không sinh mã cho tài khoản không có trong vault.

## 6. Roadmap

| Pha | Nội dung | Máy kiểm chứng |
|---|---|---|
| 0 | Core + vault + CLI + MCP (repo này) | VM này: `cargo test` |
| 1 | GUI popup egui + global hotkey, chạy thường trú nhẹ (tray) | MacBook của Kien |
| 2 | Keychain cho master key; MCP unlock theo phiên OS — ĐÃ XONG (macOS) | MacBook |
| 3 | Import: Google Sheet cũ, Aegis, 2FAS — ĐÃ XONG; còn lại otpauth migration của Google Authenticator (QR protobuf) | — |
| 4 | Đóng gói: 1 binary cho macOS (universal) + Linux; trang cài đặt 1 lệnh | Mac mini |

## 7. Tiêu chí nghiệm thu v1

- `cargo test` xanh, gồm test vector RFC 6238.
- MCP smoke test: `initialize` → `tools/list` → `get_code` trả đúng mã khớp với CLI ở cùng thời điểm.
- Popup trên Mac: từ phím tắt tới copy < 2 giây, RAM thường trú < 60 MB, CPU idle ~0%.
- Vault file copy sang máy khác, không mật khẩu → không đọc được gì ngoài envelope.
