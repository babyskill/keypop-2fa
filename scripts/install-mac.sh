#!/usr/bin/env bash
# KeyPop — build & install on macOS (MacBook / Mac mini)
# Installs: keypop (CLI), keypop-mcp, keypop-gui into ~/.local/bin
# Data dir:  ~/.keypop/ (vault.enc, history.json, audit.log, config.toml)
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null; then
  echo "cargo not found — install Rust: https://rustup.rs" >&2
  exit 1
fi

cargo build --release -p keypop-cli -p keypop-mcp -p keypop-gui

mkdir -p "$HOME/.local/bin" "$HOME/.keypop"
install -m 755 target/release/keypop "$HOME/.local/bin/keypop"
install -m 755 target/release/keypop-mcp "$HOME/.local/bin/keypop-mcp"
install -m 755 target/release/keypop-gui "$HOME/.local/bin/keypop-gui"

if [ ! -f "$HOME/.keypop/config.toml" ]; then
  cp examples/config.toml "$HOME/.keypop/config.toml"
  chmod 600 "$HOME/.keypop/config.toml"
fi

cat <<'EOF'

✅ KeyPop installed.

First run:
  export PATH="$HOME/.local/bin:$PATH"
  keypop init            # create the encrypted vault (asks for master password)
  keypop add --issuer GitHub --account you@mail --secret BASE32SECRET
  keypop-gui &           # resident popup; press Cmd+K anywhere (config: ~/.keypop/config.toml)

Notes:
- The popup registers its global hotkey via Carbon — no Accessibility
  permission needed for the hotkey itself.
- To let Muse use your codes, register the MCP server (see docs/MCP.md)
  with command ~/.local/bin/keypop-mcp.
- Optional auto-start at login: create a LaunchAgent pointing at
  ~/.local/bin/keypop-gui (RunAtLoad), or just leave it running in a
  terminal while testing.
EOF
