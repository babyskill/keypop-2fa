# KeyPop 2FA

A featherweight 2FA app written in Rust: **generating codes is the point, storage is just the means**.

Press a global hotkey → a small popup with **one input field** → type a few letters →
Enter → the code is copied and the popup disappears. It also runs as an **MCP server**,
so Muse (and other AI clients) can fetch a code on their own instead of waiting for you to read one out.

## Download

Prebuilt binaries for **macOS** (universal: Apple Silicon + Intel, native SwiftUI popup) and **Windows** (x86_64, popup + CLI + MCP) are on the [Releases page](https://github.com/babyskill/keypop-2fa/releases), built by GitHub Actions from the tagged source. Install steps are in each release's notes. The macOS app is not notarized yet, so the first launch needs right-click → Open.

## Why this exists

- 2FA prompts show up many times a day; reaching for a phone or an Authenticator app every time breaks your flow.
- Existing 2FA apps are heavy, slow to open, have no MCP support, and no quick-pick history.
- Codes used to live scattered around (a Google Sheet + Apps Script, see `../2fa-sheet-tool/`) — this project gathers them into one place, properly encrypted.

## Design principles

1. **Generation > storage.** The #1 feature is getting a code, fast. Storage only serves that.
2. **Secrets never leave the vault.** MCP returns only the **6-digit code + seconds remaining**, never a secret.
3. **History is metadata, not codes.** History records which account was used, when, and how often — to rank suggestions (frecency). Generated codes are never stored.
4. **Light and instant.** A single static Rust binary; the popup is one input field. No web framework, no runtime.
5. **Encrypted at rest.** Argon2id → XChaCha20-Poly1305. A copied vault file is useless without the master password.

## Layout

```
crates/
  keypop-core/   TOTP/HOTP (RFC 4226/6238), otpauth:// parsing, encrypted vault,
                 history/frecency, iCloud sync merge, Keychain, bulk import
  keypop-cli/    CLI: init / add / list / search / code / recent / import / sync / keychain / serve
  keypop-mcp/    MCP server (stdio, JSON-RPC): list_accounts / get_code / recent_accounts / add_account
  keypop-gui/    First-generation egui popup (superseded by the native app below, kept for reference)
native/
  KeyPopApp/     Native macOS app (SwiftUI over a real NSVisualEffectView glass panel,
                 Carbon global hotkey, talks to a resident `keypop serve` process) —
                 the real popup on macOS: account search, add/edit/delete,
                 and Quick code mode (paste a secret, get a code, nothing is saved)
docs/
  SPEC.md        Full spec (flows, hotkeys, security, roadmap)
  MCP.md         How to register the MCP server with Muse / Claude Code / Cursor
  SECURITY.md    Threat model and what the project deliberately does NOT do
```

## Quick start (CLI)

```bash
export KEYPOP_PASSWORD='…'            # master password (or let the CLI prompt)
cargo run -p keypop-cli -- init
cargo run -p keypop-cli -- add --issuer GitHub --account kien@example.com --secret JBSWY3DPEHPK3PXP
cargo run -p keypop-cli -- add --uri 'otpauth://totp/GitHub:kien@example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub'
cargo run -p keypop-cli -- code git        # fuzzy search → print the code + copy if pbcopy/xclip exists
cargo run -p keypop-cli -- recent          # most used / most recent accounts, frecency-ranked
cargo run -p keypop-cli -- list
```

## Popup

- Default hotkey: **Cmd+K** on macOS / **Ctrl+K** elsewhere, also configurable as **Shift+K** — set it in `~/.keypop/config.toml` (`hotkey = "cmd+k"`, `"shift+k"`, `"cmd+shift+k"`, …).
- The popup opens on **Quick code** by default: paste any base32 secret (or a full `otpauth://` URI) and the current code appears immediately — copy it, clear it, done. Quick secrets live in memory only and are never written to disk.
- In **Accounts** mode: type to filter the frecency-ranked list, ↑/↓ to move — the selected row shows its live code and countdown — **Enter = copy the code + close**, Esc = close, click-away = hide (state is kept; the hotkey brings it back). The list shows 8 rows and scrolls, so every account stays reachable however many you store; a position indicator (`21 of 50`) appears when the list is long.
- Accounts can be added, edited, and deleted right in the popup. The popup never displays a secret.

## Master password in the macOS Keychain

```bash
keypop keychain enable    # verify the password against the vault, then store it in the Keychain
keypop keychain status
keypop keychain disable   # remove it again
```

With the password in the login Keychain (service `KeyPop`, account `master`), the MCP server and the popup unlock with **no password in any config file and no environment variable**. Unlock order: `KEYPOP_PASSWORD` env → Keychain → interactive prompt. This is opt-in; the trade-off is the usual one — anything running as your macOS user with an unlocked Keychain can read the item, in exchange for never writing the password down in a config. macOS only.

## Sync via iCloud

```bash
keypop sync icloud   # on: the vault moves into iCloud Drive/KeyPop/
keypop sync status   # state + which vault path is active
keypop sync off      # off: copy the iCloud vault back (the stale local copy is backed up separately)
```

- Only the **encrypted** vault file sits in iCloud — Apple never sees a secret or the password. Every machine must use the same master password.
- Two machines editing at once lose nothing: every write merges per account (newest edit wins), and deletions leave a tombstone so a stale machine cannot resurrect a deleted account.
- A running app reloads automatically when another machine writes — open the popup and the new account is just there.
- Usage history (frecency) and the audit log stay on each machine; they are not synced.
- Caveat: with "Optimize Mac Storage" on, iCloud may evict the file to the cloud — an offline machine then cannot open the vault until the file downloads again.

## Import

```bash
keypop import accounts.txt      # one otpauth:// URI per line
keypop import aegis-export.json # Aegis plain (unencrypted) JSON export
keypop import 2fas-backup.json  # 2FAS unprotected JSON backup
keypop import sheet.csv         # CSV export of the old Google Sheet tool
```

The format is auto-detected from the file content. Bad entries never abort the import — valid accounts are imported and every skipped entry is reported. Encrypted Aegis vaults and password-protected 2FAS backups are rejected with guidance to export an unprotected file. The Sheet format expects the old layout: email in column B, base32 secret in column E (spaces every 4 characters are fine); duplicate rows collapse into one account.

## MCP

See `docs/MCP.md`. In short: register `keypop-mcp` as a stdio server and Muse gets these tools:

| Tool | Returns | Never returns |
|---|---|---|
| `list_accounts` | issuer, account, id | secrets |
| `get_code` | current code, seconds remaining, matched account | secrets |
| `recent_accounts` | frecency-ranked list | secrets, old codes |
| `add_account` | id of the new account (vault must be unlocked) | — |

## Status

- [x] TOTP core matches the RFC 6238 test vectors (unit-tested, `cargo test` green)
- [x] Encrypted vault: Argon2id + XChaCha20-Poly1305 (round-trip + wrong-password tests)
- [x] History / frecency ranking (unit-tested)
- [x] CLI add/list/search/code/recent/import
- [x] MCP stdio server, testable with raw JSON-RPC (see `examples/mcp_smoke.sh`)
- [x] Native macOS popup (SwiftUI + real glass), global hotkey, account CRUD, Quick code mode
- [x] iCloud Drive vault sync (`keypop sync icloud`) — per-account merge + deletion tombstones, unit-tested plus a two-machine integration test
- [x] Master password in the macOS Keychain (`keypop keychain enable`) — MCP needs no password in its config
- [x] Bulk import from the old Google Sheet (CSV), Aegis, and 2FAS exports
- [x] Scrollable account list (every match, frecency-ranked)
- [x] macOS + Windows release builds on GitHub Releases (Actions, on tag)

## License

MIT — see `LICENSE`.
