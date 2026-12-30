#!/usr/bin/env bash
# Windows Git Bash. Build the local checkout with the locked dependencies.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v cargo >/dev/null; then
  echo 'Rust is missing. Use the Windows x64 ZIP from the successful GitHub Actions run, or install Rust with its MSVC build tools.' >&2
  exit 1
fi
cargo build --release --locked
binary=target/release/salem-drop.exe
if [[ ! -f "$binary" ]]; then binary=target/release/salem-drop; fi
if [[ $# -eq 0 ]]; then set -- self-test; fi
exec "$binary" "$@"
