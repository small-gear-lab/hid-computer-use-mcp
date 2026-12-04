# hid-computer-use-mcp

An [MCP](https://modelcontextprotocol.io) server that lets an AI model use a computer the way a
person does: look at the screen, move the mouse, click, scroll, type and press keys.

How the screen is captured and how input is delivered are **swappable backends**, so the same
server can drive the machine it runs on, a Windows machine from WSL2, or any machine through a
small USB device that shows up to it as an ordinary keyboard and mouse.

> **Status: early.** Screen capture and input on Windows (including from WSL2) work, and so does
> the USB HID device (M5StickS3 firmware in `firmware/`): it has been run on a unit against a
> Windows machine, on two monitors, with Japanese keyboard keys. On Linux/GNOME (Ubuntu 26.04, Wayland, four
> monitors) capture, input (the RemoteDesktop portal or the USB device), the UI tree with the positions of Wayland
> windows, the window list and, for fcitx5 with Mozc, whether the IME is on or off (off only, without a small Mozc
> patch) have all run on a real session. What
> has not run on a real Windows session is listed in the
> [issues](https://github.com/small-gear-lab/hid-computer-use-mcp/issues).

## Tools

| Tool | What it does |
| --- | --- |
| `list_monitors` | Monitors with position and size in desktop pixels, scale factor, primary flag |
| `screenshot` | One monitor as a PNG, downscaled (long edge 1568 by default), with metadata |
| `zoom` | A region of the latest screenshot, captured again and cropped at full resolution |
| `mouse_move`, `click`, `drag`, `scroll` | Pointer operations at positions in the latest screenshot; `click` also takes an `element_index` of the latest `ui_tree` |
| `type_text`, `key` | Type text; press `enter`, `ctrl+c`, `alt+f4`, `meta+d`, ... |
| `run_batch` | Up to 20 of the steps above (and `wait`, `screenshot`, `zoom`, `ui_tree`, `list_windows`) in one call, with an `intent` and, for a key that needs confirmation, a purpose; a person approves the whole batch once. `on_error` chooses between stopping at a failed step and going on |
| `doctor` | A read-only check that the setup works, without sending any input: the monitors, what each input reaches, whether a monitor can really be grabbed (one is, and the picture is dropped), whether the USB device answers and its emergency stop is released, whether the stop file is engaged, whether the focused window is allowed, and whether the helpers on the target (IME, window list, UI tree) answer |
| `list_windows` | The windows of the target machine: title, executable, class, position, which one has the focus, whether it is minimized or elevated (read on the target; Windows with the `sendinput` helper, or a `window_list_command`; on GNOME `a11y-atspi windows`) |
| `ui_tree` | The UI tree of the focused application (or `app`) from the accessibility API: roles, names, states, actions and positions, with a `snapshot_id`; filter with `query` / `role` (needs an `accessibility_command`, see below) |
| `ime_state` | Whether the focused window's IME is on, off or unknown (read on the target; Windows with the `sendinput` helper, or an `ime_command`; on Linux `scripts/linux-ime/fcitx5-ime-state.sh` for fcitx5 with Mozc: `off` is known, and `on` with the Mozc patch next to it) |
| `wait` | Wait up to 30 s for the screen to settle |

Every action tool (`mouse_move`, `click`, `drag`, `scroll`, `type_text`, `key`) can also hand back
what the screen looks like afterwards in the same call: `return_screenshot` (a fresh screenshot) and,
when the profile has an `accessibility_command`, `include_tree` (the UI tree, which becomes the latest
snapshot, with `tree_max_nodes` to cap it). `settle_ms` waits first (100 ms by default with `include_tree`: an
application has not updated its tree the instant after a change).

Coordinates are always **pixels of the latest screenshot (or zoom)**. The screenshot metadata
carries what is needed to map them back:

```json
{"monitor": 0,
 "source": {"x": 1920, "y": -1513, "width": 3840, "height": 2160},
 "image":  {"width": 1568, "height": 882},
 "derived": {"scale": {"x": 0.40833, "y": 0.40833}}}
```

`source` and `image` are the authoritative integer sizes; `derived` is for reference only.
Desktop positions can be negative (a monitor above or to the left of the primary one), and
input is refused, not misdirected, when the chosen input backend cannot reach that monitor.

## Backends

Three pillars, each behind its own trait in `core`: **capture** (what the screen looks like),
**accessibility** (what the UI says about itself) and **input** (how keys and the pointer get
there, including the USB HID device). The accessibility backend only reads: an element's centre
is clicked through the input backend, so every safeguard on input applies to it unchanged.

| | Capture | Input |
| --- | --- | --- |
| Windows (also from WSL2) | `capture.exe` (command backend) | `input.exe`, `SendInput` (command backend) |
| USB HID device | n/a (capture is separate) | `hid_serial`: the host side of the M5Stick (ESP32-S3) keyboard + mouse, protocol in [docs/protocol.md](docs/protocol.md); the firmware is in `firmware/` and has been run on a unit |
| Linux / GNOME | `capture-portal` (Screenshot portal; optionally a resident ScreenCast stream, `--screencast`, about 0.1 s a capture) | `input-portal` (RemoteDesktop portal), or the USB device plugged into the same machine; all have run on a real GNOME session (#16, #29, #67) |

The accessibility backend is a helper command that prints the UI tree as JSON
(`accessibility_command`, format in `crates/mcp-server/src/accessibility.rs`). The server side
(`ui_tree`, `click` by `element_index`) is done and tested against a mock. The Windows helper
(`input.exe tree`, UI Automation) has run on a real Windows session, with `ui_tree` and `click` by
`element_index` through the USB device on a 100 % and a 125 % monitor
([#34](https://github.com/small-gear-lab/hid-computer-use-mcp/issues/34),
[#39](https://github.com/small-gear-lab/hid-computer-use-mcp/issues/39)); an elevated window, a password
field and a browser-sized tree are not checked yet. An element whose centre is under another window
is marked `covered` (the accessibility API does not say so itself) and `click` refuses it. The Linux helper (`a11y-atspi`, AT-SPI) has
run on a real GNOME session: it gives an element a position only when it can know it: for an X11 window from the X server,
and for a native Wayland window from a small GNOME Shell extension (`window-locator`) that tells the programs you
allow where a window is ([docs/setup.md](docs/setup.md#the-ui-tree-on-gnome-at-spi)); without it a Wayland window's
elements have no position.

`SendInput` reaches every monitor but, like any injected input, not the UAC prompt, the sign-in
screen or elevated windows. A real HID device reaches those and works on any operating system,
which is what the firmware is for.

## Quick start (Windows, from WSL2)

Build the two helpers on the Windows side and the server where you run your MCP client:

```powershell
cargo build --release -p capture-windows -p input-windows   # capture.exe, input.exe
```

```sh
cargo build --release -p computer-use-mcp                    # hid-computer-use-mcp
```

Copy `config.example.toml` to `~/.config/hid-computer-use-mcp/config.toml` and point the paths
at the helpers. Then register the server with your MCP client, for example:

```json
{
  "mcpServers": {
    "hid-computer-use": {
      "command": "/path/to/hid-computer-use-mcp",
      "args": ["--config", "/path/to/config.toml", "--profile", "windows-from-wsl"]
    }
  }
}
```

A configuration holds named **profiles**, one per machine setup; each picks a capture backend
and an input backend. `--profile` / `HID_COMPUTER_USE_PROFILE` chooses one, else
`default_profile`. Unknown keys are errors. The `look-only` profile in the example refuses all
input.

## Quick start (Linux, GNOME on Wayland)

Build the helpers and the server on the machine itself (add `--features screencast` to `helper-portal` for the
faster capture; it needs `libpipewire-0.3-dev` and `libclang-dev`):

```sh
cargo build --release -p helper-portal -p a11y-atspi -p computer-use-mcp
```

Take the `gnome` or `gnome-via-hid` profile of `config.example.toml` (the second types and clicks through the USB
device) and point its paths at `target/release/`. For the USB device, set `layout` to the layout the **desktop** is set to
(`gsettings get org.gnome.desktop.input-sources sources`: `jp` is `"jis"`), or the symbols come out as other symbols. The
first start shows a permission dialog or two; approve them once. Then register the server, for example with Claude Code:

```sh
claude mcp add --scope user hid-computer-use -- /path/to/hid-computer-use-mcp \
  --config ~/.config/hid-computer-use-mcp/config.toml --profile gnome-via-hid
```

What each part needs (accessibility, the window-locator extension, the IME helper, the udev rule for the serial
port) is in [docs/setup.md](docs/setup.md#7-ubuntu-gnome-on-wayland).

### Several clients at once

A client normally starts its own server, and the USB device's serial port can be opened by one process only. To share
one setup between clients, run the server once (`hid-computer-use-mcp --serve`) and give every client
`hid-computer-use-mcp --connect` as its command: a relay to the server over a Unix socket (a named pipe on Windows).
Each client has its own screenshot, one action at a time drives the input, and the safeguards are shared. See
[docs/setup.md](docs/setup.md#8-several-clients-at-once---serve-and---connect).

## Safety

This gives a model control of a real machine. Run it only on machines and accounts where that
is acceptable, prefer a `look-only` profile until you trust the setup, and watch what it does.

Every profile has safeguards that are on by default: an operation log (optional file), rate
limits, key combinations that need a person's confirmation (`alt+f4`, `ctrl+alt+delete`,
`meta+l`, ...; asked through the MCP client) or are always refused, and a stop file that halts all
input while it exists. They are configured in the profile's `safety`
section; see `config.example.toml` and [docs/architecture.md](docs/architecture.md#safeguards).

## Layout

| Crate | Role |
| --- | --- |
| `core` | Coordinate conversion, key parser, backend traits, capabilities, mocks |
| `command-runner` | Runs an external command with a timeout |
| `capture-command`, `input-command` | Backends that drive helper programs |
| `helper-session` | Backends and server loop for a resident helper (GNOME portals), see [docs/helper-session.md](docs/helper-session.md) |
| `helper-portal` | `capture-portal` and `input-portal`: the GNOME/Wayland helpers (Screenshot, ScreenCast and RemoteDesktop portals); both have run on a real session |
| `hid-serial` | The USB HID device: protocol, client, simulated device, `HidInput` backend |
| `hid-device-core` | The device's logic as a `no_std` state machine (protocol, emergency stop, HID reports, the screen, the settings menu); runs on the chip and in host tests |
| `capture-windows`, `input-windows` | The Windows helpers `capture.exe` and `input.exe` (`input.exe tree` and `windows` are the accessibility and window-list helpers) |
| `a11y-atspi` | The Linux accessibility helper: the AT-SPI tree of an application as the JSON `accessibility_command` expects |
| `mcp-server` | The MCP server and its configuration |

Outside the workspace: `firmware/` (the M5StickS3 firmware, built with the Xtensa Rust toolchain, see
[docs/firmware/toolchain.md](docs/firmware/toolchain.md)), `drivers/mousevdesk/` (a Windows filter
driver that lets the device's absolute mouse reach every monitor, see its README) and
`gnome-shell-extension/window-locator@small-gear-lab.com` (the GNOME Shell extension that tells allowed programs where a
window is; `scripts/gnome-shell-extension/` installs and tests it).

## Development

```sh
scripts/check.sh   # fmt, clippy (all features, -D warnings), tests; also natively on Windows from WSL2
```

CI runs the same checks on Linux and Windows. On Linux they build every feature, so `libpipewire-0.3-dev`,
`libclang-dev` and `pkg-config` must be installed. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT)
at your option.
