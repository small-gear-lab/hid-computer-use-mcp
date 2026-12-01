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

# The GNOME Shell extension's decisions (who is allowed, which window is meant) are plain JS, tested with gjs
# where it is installed; CI does not have it. The extension itself is tried in a headless Shell by hand
# (scripts/gnome-shell-extension/run-headless.sh).
if command -v gjs >/dev/null 2>&1; then
  step "gjs: gnome-shell-extension policy tests"
  (cd gnome-shell-extension/window-locator@small-gear-lab.com && gjs -m test-policy.js)
else
  printf '\n==> skipped the extension policy tests (gjs not found)\n' >&2
fi

# The Linux IME helper is a shell script; its test uses a stand-in fcitx5-remote
step "sh: scripts/linux-ime/fcitx5-ime-state.sh"
sh scripts/linux-ime/test-fcitx5-ime-state.sh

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

# Firmware (firmware/, its own workspace for the Xtensa target). It needs the `esp` toolchain,
# built from esp-rs/rust (see docs/firmware/toolchain.md), and a linker named
# xtensa-esp32s3-elf-gcc on PATH, so it runs only where those exist and CI skips it.
# Formatting uses stable rustfmt (the esp toolchain has none); there is no clippy for it yet.
if rustup toolchain list 2>/dev/null | grep -q '^esp' && command -v xtensa-esp32s3-elf-gcc >/dev/null 2>&1; then
  step "[firmware] cargo fmt --check"
  (cd firmware && cargo +stable fmt --check)
  step "[firmware] cargo build --release (xtensa-esp32s3-none-elf)"
  (cd firmware && cargo build --release)
else
  printf '\n==> skipped the firmware build (needs the esp toolchain and xtensa-esp32s3-elf-gcc on PATH)\n' >&2
fi

printf '\nAll checks passed.\n'
