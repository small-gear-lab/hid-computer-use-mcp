#!/usr/bin/env bash
# Standard checks: fmt, clippy (all features, -D warnings) and tests.
# Run on the host, and also natively on Windows when cargo.exe is reachable
# (WSL2) so that cfg(windows) code is compiled, linted and tested for real.
set -euo pipefail
cd "$(dirname "$0")/.."

step() { printf '\n==> %s\n' "$*"; }

step "cargo fmt --check"
cargo fmt --all -- --check

step "cargo clippy (all features, -D warnings)"
cargo clippy --workspace --all-targets --all-features -- -D warnings

step "cargo test (all features)"
cargo test --workspace --all-features

# Native Windows run, through PowerShell (pwsh 7 if present, else Windows PowerShell).
# The repo must be reachable as a drive letter (WSL's \\wsl.localhost share mapped to Z:),
# because cargo.exe does not work with a UNC working directory.
WIN_DRIVE="${WIN_DRIVE:-Z:}"
WIN_TARGET_DIR="${WIN_TARGET_DIR:-/mnt/c/Users/${USER}/cargo-target/hid-computer-use-mcp}"  # WSL path
PS="$(command -v pwsh.exe || command -v powershell.exe || true)"
if [ -n "$PS" ] && command -v wslpath >/dev/null 2>&1; then
  win_dir="$(wslpath -w "$PWD" | sed -E 's#^\\\\wsl(\.localhost|\$)\\[^\\]+#'"$WIN_DRIVE"'#')"
  win_target="$(wslpath -w "$WIN_TARGET_DIR")"
  win() {
    "$PS" -NoProfile -NonInteractive -Command \
      "\$ErrorActionPreference='Continue'; Set-Location '$win_dir'; \$env:CARGO_TARGET_DIR='$win_target'; cargo $*; exit \$LASTEXITCODE"
  }
  step "[windows] cargo clippy (all features, -D warnings)"
  win clippy --workspace --all-targets --all-features -- -D warnings
  step "[windows] cargo test (all features)"
  win test --workspace --all-features
else
  printf '\n==> skipped the native Windows run (PowerShell / wslpath not found)\n' >&2
fi

printf '\nAll checks passed.\n'
