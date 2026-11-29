# Setup

What works today: capturing and controlling a **Windows** machine, either from a process on
that machine or from WSL2 on it. The USB HID device and Linux targets are not available yet
(see the end).

## What you need

- A Rust toolchain on the machine that runs the server (stable, edition 2021).
- For a Windows target: a Rust toolchain **on Windows** (MSVC build tools) to build the two
  helpers, `capture.exe` and `input.exe`.
- An MCP client that can start a stdio server.

## 1. Build

Windows side (PowerShell), producing `capture.exe` and `input.exe`:

```powershell
cargo build --release -p capture-windows -p input-windows
```

Server side (Linux, macOS or Windows):

```sh
cargo build --release -p computer-use-mcp   # hid-computer-use-mcp
```

Building on Windows from a WSL2 checkout: `cargo.exe` cannot work in a `\\wsl.localhost\...`
directory, so map that share to a drive letter (for example `Z:`), run cargo from there, and
point the target directory at the Windows disk with `CARGO_TARGET_DIR`. `scripts/check.sh` does
the same for its Windows run (`WIN_DRIVE`, `WIN_TARGET_DIR`).

Copy the two `.exe` files somewhere stable, for example `C:\tools\`. From WSL2 that is
`/mnt/c/tools/`.

## 2. Try the helpers

```sh
/mnt/c/tools/capture.exe --list            # monitors as JSON: index, position, size, primary
/mnt/c/tools/capture.exe --monitor 0 > shot.png
/mnt/c/tools/input.exe cursor              # {"x":..,"y":..} in desktop pixels
```

`input.exe move X Y` moves the pointer, and reading it back with `cursor` is a good way to check
that a monitor is reached. Positions are virtual-desktop pixels, so a monitor above or to the
left of the primary one has negative coordinates.

## 3. Configure

Copy `config.example.toml` to `~/.config/hid-computer-use-mcp/config.toml` (or pass `--config`)
and edit the paths. The example has a profile that uses both helpers and a `look-only` profile
that refuses all input. Choose one with `--profile` or `HID_COMPUTER_USE_PROFILE`, or set
`default_profile`.

Unknown keys are errors, so a typo is reported rather than ignored.

## 4. Register the server with your MCP client

For a client that takes a JSON server list:

```json
{
  "mcpServers": {
    "computer-use": {
      "command": "/path/to/hid-computer-use-mcp",
      "args": ["--config", "/path/to/config.toml", "--profile", "windows-from-wsl"]
    }
  }
}
```

The server speaks MCP over stdout, so it writes its own diagnostics to stderr only.

## 5. First run

Start with the `look-only` profile: ask the model to `list_monitors` and take a `screenshot`.
When that works, switch to the profile with input. The model must take a screenshot before it
can point at anything, because coordinates refer to the latest screenshot.

Things to know:

- `input.exe` cannot reach the UAC prompt, the sign-in screen or elevated windows (a Windows
  limitation of injected input).
- It acts on the real desktop: whatever has focus receives the typing. Close anything that must
  not receive input while testing.
- Screenshots are downscaled (long edge 1568 by default); change it with `max_long_edge`.

## Not available yet

- **The USB HID device** (M5Stick): the host side and the protocol exist and are tested against
  a simulated device, but the firmware is not written, so there is nothing to flash or attach
  yet. When it exists, this guide will cover attaching its serial port to WSL2 with `usbipd`
  and flashing it.
- **Linux targets** (GNOME/Wayland): capture and input backends are still being researched
  (see the open issues).
