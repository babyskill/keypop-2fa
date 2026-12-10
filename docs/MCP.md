# MCP — cho Muse / Claude Code / Cursor dùng KeyPop

KeyPop MCP server nói JSON-RPC 2.0 qua stdio (đúng chuẩn MCP), không mở cổng mạng nào.

## Build

```bash
cargo build --release -p keypop-mcp -p keypop-cli
# binary: target/release/keypop-mcp
```

## Đăng ký (ví dụ cấu hình client MCP)

```json
{
  "mcpServers": {
    "keypop": {
      "command": "/đường/dẫn/tới/keypop-mcp"
    }
  }
}
```

> Mở khoá vault: trên macOS, chạy `keypop keychain enable` một lần để lưu mật
> khẩu chính vào Keychain — MCP mở vault mà không cần mật khẩu trong file cấu
> hình. Đường cũ vẫn chạy: thêm `"env": { "KEYPOP_PASSWORD": "…" }` vào cấu
> hình (xem SECURITY.md rủi ro #2 về đánh đổi của mỗi cách).

## Tools

### `list_accounts`
Không tham số. Trả `[{id, issuer, account}]`. Không có secret.

### `get_code`
Tham số: `{ "query": "github" }` (fuzzy theo issuer/account/id).
- Khớp 1 tài khoản → `{ account_id, issuer, account, code, seconds_remaining }` và ghi history + audit.
- Khớp nhiều / không khớp → `{ candidates: [...] }` hoặc lỗi, **không** kèm mã.

### `recent_accounts`
Tham số tuỳ chọn `{ "limit": 5 }`. Trả danh sách xếp theo frecency kèm `use_count`, `last_used_at`.

### `add_account`
Tham số: `{ "uri": "otpauth://…" }` hoặc `{ "issuer": "...", "account": "...", "secret": "BASE32" }`.
Chỉ chạy khi vault mở khoá được ở phía server.

## Kiểm tra nhanh không cần client

```bash
bash examples/mcp_smoke.sh
```

Script này gửi `initialize`, `tools/list`, `tools/call get_code` vào stdin của server và in kết quả.
