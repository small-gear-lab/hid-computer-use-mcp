# Setup

What works today: capturing and controlling a **Windows** machine, either from a process on
that machine or from WSL2 on it, and the **USB HID device** (M5StickS3) as an input backend
(section 6). Linux (GNOME/Wayland) targets are not available yet (see the end).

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

## 6. The USB HID device (M5StickS3)

The device types and moves the pointer as a real keyboard and mouse, so it also works where
software cannot (UAC, the sign-in screen, firmware setup). It reaches only the monitor its absolute
pointer range is mapped onto (`hid_space`).

1. **Build and flash the firmware**: [firmware/toolchain.md](firmware/toolchain.md) (sections 3 and 4:
   building, the Windows build of `espflash` that needs no USB passthrough, how to enter the
   download mode, keeping a copy of the factory firmware).
2. **Plug it into the machine you want to control.** It shows up as a USB composite device with
   VID `1209`, PID `0001`: a serial port (COM*n* on Windows, `/dev/ttyACM*` on Linux), a keyboard and
   a mouse. The serial port is where the server talks to it; the keyboard and mouse are what the
   target sees.
3. **Check the serial port** (nothing is typed or moved by this):

   ```sh
   # Windows (PowerShell), from the repository
   $env:HID_SERIAL_PORT = 'COM5'; cargo test -p hid-serial -- --ignored
   ```

4. **Add a profile** (see `config.example.toml`):

   ```toml
   [profiles.hid.input]
   backend = "hid_serial"
   port = "COM5"
   hid_space = "primary"   # what the target maps the device's range onto
   layout = "us"           # or "jis": the keyboard layout set on the target
   ```

   The capture backend of that profile has to deliver screenshots of the target (the device cannot).
5. **Emergency stop**: one button stops all input from the device and another resumes it (KEY1 and
   KEY2; on the unit tried, the front button stopped and a second button resumed). A running
   client is told with an event (`docs/protocol.md`); while stopped the device still answers
   `ping` and refuses everything else with `stopped`.

Where the server runs on a different machine from the target, the serial port has to be reachable
from the server. From WSL2 that needs `usbipd` (or run the server on Windows); the device itself
needs nothing but the cable.

## Not available yet

- **Linux targets** (GNOME/Wayland): the resident-helper backends exist
  ([helper-session.md](helper-session.md)), but the portal helpers that use them are not
  finished; see the open issues.
