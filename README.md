# KeyPop 2FA

App 2FA siêu nhẹ viết bằng Rust: **tạo mã là chính, lưu là phụ**.

Mở bằng phím tắt toàn cục → một popup nhỏ chỉ có **1 ô nhập** → gõ vài chữ →
Enter → mã được copy, popup biến mất. Đồng thời chạy được như một **MCP server**
để Muse (và các AI client khác) tự lấy mã khi cần, thay vì phải chờ bạn đọc mã.

## Vì sao có dự án này

- Dùng 2FA rất nhiều mỗi ngày, mỗi lần mở điện thoại / app Authenticator là một lần đứt việc.
- Các app 2FA hiện có nặng, mở chậm, không có MCP, không có lịch sử chọn nhanh.
- Mã cũ từng nằm rải rác (Google Sheet + Apps Script ở `../2fa-sheet-tool/`) — dự án này là nơi gom về một chỗ, mã hoá đàng hoàng.

## Nguyên tắc thiết kế

1. **Tạo mã > lưu trữ.** Tính năng số 1 là lấy mã thật nhanh. Lưu trữ chỉ để phục vụ việc đó.
2. **Secret không bao giờ rời vault.** MCP chỉ trả **mã 6 số + số giây còn lại**, không bao giờ trả secret.
3. **History là metadata, không phải mã.** Lịch sử chỉ ghi: tài khoản nào, dùng lúc nào, bao nhiêu lần — để xếp hạng gợi ý (frecency). Không lưu mã đã sinh.
4. **Nhẹ và khởi động nhanh.** Một binary Rust tĩnh, popup chỉ là 1 ô input, không framework web, không runtime.
5. **Vault mã hoá tại chỗ.** Argon2id → XChaCha20-Poly1305. File vault mang đi nơi khác cũng vô dụng nếu không có mật khẩu chính.

## Cấu trúc

```
crates/
  keypop-core/   TOTP/HOTP (RFC 4226/6238), parse otpauth://, vault mã hoá, history/frecency
  keypop-cli/    CLI: add / list / code / recent / import / popup-data
  keypop-mcp/    MCP server (stdio, JSON-RPC): list_accounts / get_code / recent_accounts / add_account
  keypop-gui/    Popup egui đời đầu (đã thay bằng app native bên dưới, giữ lại để tham khảo)
native/
  KeyPopApp/     App macOS native (SwiftUI + NSVisualEffectView kính thật, Carbon hotkey,
                 gọi keypop serve thường trú) — popup chính thức trên macOS:
                 tìm tài khoản, thêm/sửa/xoá, chế độ Quick code dán secret ra mã ngay
docs/
  SPEC.md        Đặc tả đầy đủ (luồng dùng, phím tắt, bảo mật, roadmap)
  MCP.md         Cách đăng ký MCP cho Muse / Claude Code / Cursor
  SECURITY.md    Mô hình đe doạ và những gì dự án cố ý KHÔNG làm
```

## Dùng nhanh (CLI)

```bash
export KEYPOP_PASSWORD='…'            # mật khẩu chính (hoặc để CLI hỏi)
cargo run -p keypop-cli -- init
cargo run -p keypop-cli -- add --issuer GitHub --account kien@example.com --secret JBSWY3DPEHPK3PXP
cargo run -p keypop-cli -- add --uri 'otpauth://totp/GitHub:kien@example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub'
cargo run -p keypop-cli -- code git        # fuzzy tìm → in mã + copy nếu có pbcopy/xclip
cargo run -p keypop-cli -- recent          # tài khoản hay dùng / mới dùng, xếp theo frecency
cargo run -p keypop-cli -- list
```

## Popup

- Phím tắt mặc định: **Cmd+K** trên macOS / **Ctrl+K** nơi khác, và hỗ trợ cấu hình **Shift+K** — đổi được trong `~/.keypop/config.toml` (`hotkey = "cmd+k"`, `"shift+k"`, `"cmd+shift+k"`…).
- Mở lên: 1 ô input, danh sách gợi ý xếp theo frecency, gõ để lọc, ↑/↓ chọn, **Enter = copy mã + đóng**, Esc = đóng.
- Popup không hiện secret, chỉ hiện `issuer • account • ●●● ●●●` cho tới khi chọn xong mới copy mã.

## Đồng bộ qua iCloud

```bash
keypop sync icloud   # bật: vault chuyển vào iCloud Drive/KeyPop/
keypop sync status   # xem trạng thái + đường dẫn vault đang dùng
keypop sync off      # tắt: chép vault từ iCloud về máy (bản local cũ được sao lưu riêng)
```

- Chỉ file vault **đã mã hoá** nằm trên iCloud — Apple không bao giờ thấy secret hay mật khẩu. Mọi máy dùng chung một mật khẩu chính.
- Hai máy sửa cùng lúc không mất dữ liệu: mỗi lần ghi, KeyPop hợp nhất theo từng tài khoản (bản sửa mới nhất thắng), account đã xoá có "bia mộ" (tombstone) nên máy cũ không làm nó sống lại.
- App đang chạy tự nạp lại khi máy khác vừa ghi — mở popup lên là thấy tài khoản mới.
- Lịch sử dùng (frecency) và audit log ở yên trên từng máy, không đồng bộ.
- Lưu ý: nếu iCloud bật "Optimize Mac Storage", file có thể bị đẩy lên mây hoàn toàn — máy đang offline sẽ không mở được vault cho tới khi có mạng để tải về.

## MCP

Xem `docs/MCP.md`. Tóm tắt: đăng ký `keypop-mcp` như stdio server, Muse sẽ có tools:

| Tool | Trả về | Không bao giờ trả |
|---|---|---|
| `list_accounts` | issuer, account, id | secret |
| `get_code` | mã hiện tại, giây còn lại, account đã khớp | secret |
| `recent_accounts` | danh sách theo frecency | secret, mã cũ |
| `add_account` | id của tài khoản mới (cần vault đang mở khoá) | — |

## Trạng thái

- [x] Core TOTP khớp test vector RFC 6238 (có unit test, `cargo test` xanh)
- [x] Vault mã hoá Argon2id + XChaCha20-Poly1305 (có unit test round-trip + sai mật khẩu bị từ chối)
- [x] History / frecency (có unit test)
- [x] CLI add/list/code/recent/import otpauth
- [x] MCP server stdio, test được bằng JSON-RPC thô (xem `examples/mcp_smoke.sh`)
- [x] GUI popup egui + global hotkey (code xong, `scripts/install-mac.sh` để build/cài trên Mac — cần chạy thử trên máy Mac thật)
- [x] Đồng bộ vault qua iCloud Drive (`keypop sync icloud`) — merge theo từng tài khoản + tombstone chống hồi sinh, có unit test và test tích hợp hai máy
- [ ] Lưu master key vào macOS Keychain để MCP không cần mật khẩu trong file cấu hình
- [ ] Import hàng loạt từ Google Sheet cũ (`2fa-sheet-tool`) và từ file export Aegis / 2FAS
