#!/usr/bin/env bash
# Smoke-test the KeyPop MCP server with raw JSON-RPC over stdio.
# Usage: KEYPOP_PASSWORD=... bash examples/mcp_smoke.sh [query]
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p keypop-cli -p keypop-mcp
BIN="$PWD/target/debug/keypop-mcp"
QUERY="${1:-github}"
{
  printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}'
  printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/initialized"}'
  printf '%s\n' '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
  printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"get_code\",\"arguments\":{\"query\":\"$QUERY\"}}}"
  sleep 1
} | "$BIN"
