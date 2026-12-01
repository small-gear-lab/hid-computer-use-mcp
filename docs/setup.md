# Setup

What works today: capturing and controlling a **Windows** machine, either from a process on
that machine or from WSL2 on it, and the **USB HID device** (M5StickS3) as an input backend
(section 6). Ubuntu (GNOME/Wayland): capture, input, the UI tree, the window list and the IME state have run on a
real session (section 7).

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
/mnt/c/tools/input.exe foreground          # the focused window: pid, executable, title
/mnt/c/tools/input.exe ime                 # the IME of the focused window: {"open":false,"conversion":9}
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
    "hid-computer-use": {
      "command": "/path/to/hid-computer-use-mcp",
      "args": ["--config", "/path/to/config.toml", "--profile", "windows-from-wsl"]
    }
  }
}
```

The server speaks MCP over stdout, so it writes its own diagnostics to stderr only.

**With the USB device on a Windows machine**, the serial port is that machine's COM port, which a
server running in WSL2 cannot open (unless the device is passed through with `usbipd`). Run the
Windows build of the server instead (`cargo build --release -p computer-use-mcp` on Windows gives
`hid-computer-use-mcp.exe`); a client in WSL2 can start it through interop, and the Windows server
reads a configuration with Windows paths (write them as TOML literal strings, `'C:\tools\capture.exe'`,
so the backslashes need no escaping). For example, in Claude Code: `claude mcp add hid-computer-use --
/mnt/c/tools/hid-computer-use-mcp.exe --config C:\tools\config.toml --profile windows-via-hid`
(Claude Code reserves the name `computer-use`, so the server is registered as `hid-computer-use`).
Started this way, with a profile that has `hid_serial` input, `capture.exe` and `ime_command`, the server
answered `initialize`, listed its tools and ran `list_monitors` and `ime_state` over stdio.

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
   The device's USB serial number is the chip's own MAC address. After flashing a firmware that
   changed it (the first versions used a fixed `0001`), Windows sees a new device and may give it a
   different COM number: look it up in the Device Manager and update `port` in the profile.
3. **Check the serial port** (nothing is typed or moved by this; a COM port is opened by one program at a
   time, so with the MCP server running, which keeps the port once it has used it, this and the real-device
   tests fail with "access denied" until the server is stopped; with a server that several clients share, section
   8, that server is the one that has it):

   ```sh
   # Windows (PowerShell), from the repository
   $env:HID_SERIAL_PORT = 'COM5'; cargo test -p hid-serial -- --ignored
   ```

4. **Add a profile** (see `config.example.toml`):

   ```toml
   [profiles.hid.input]
   backend = "hid_serial"
   port = "COM5"
   hid_space = "primary"   # what the target maps the device's range onto ("virtual_desktop" with drivers/mousevdesk, "logical_desktop" on GNOME)
   layout = "us"           # or "jis": the keyboard layout set on the target
   ```

   The capture backend of that profile has to deliver screenshots of the target (the device cannot).
5. **Emergency stop**: one button stops all input from the device and another resumes it (KEY1 and
   KEY2; on the unit tried, the front button stopped and a second button resumed). A running
   client is told with an event (`docs/protocol.md`); while stopped the device still answers
   `ping` and refuses everything else with `stopped`.

   **Settings menu**: hold KEY1 and KEY2 together for two seconds and the screen turns dark blue and
   shows a menu. KEY1 moves the cursor (`>`), KEY2 chooses the row. Every screen ends with `EXIT`
   (leave the menu), and every screen but the first also has `< BACK` (one screen up). The menu has
   two settings: `ROTATION` (a screen of its own: `0 DEG` or `180 DEG`, the one in force marked `*`) and
   `BRIGHT` (a row on the first screen: each press of KEY2 steps the backlight to the next of 25, 50, 75
   and 100 %, and back to 25). A choice takes effect at once, and `EXIT` writes the settings to the
   device's flash if they changed, so they survive unplugging and a firmware update. The device is stopped while the menu is open and stays stopped
   when it is left (the screen is red again): press KEY2 to resume. The menu needs no host.

6. **Reaching more than one monitor (Windows target, optional)**: the absolute mouse covers the
   primary monitor only, and the relative mouse crosses over but is distorted by pointer
   acceleration (measurements in #27). The filter driver in [`drivers/mousevdesk`](../drivers/mousevdesk/README.md)
   makes the absolute range span the whole virtual desktop; then use `hid_space = "virtual_desktop"`.
   It needs test-signing mode and an administrator to install; the README has the steps.

7. **Japanese input**: `type_text` through the device sends ASCII only (a USB keyboard sends keys, not
   characters). Japanese is typed the way a person does it: press the IME keys and type romaji. The
   key names are `zenkakuhankaku` (半角/全角, aliases `zenkaku`, `hankaku`), `henkan` (変換),
   `muhenkan` (無変換), `katakanahiragana` (カタカナ/ひらがな, aliases `hiragana`, `kana`) and `eisu`
   (英数, the key in the place of Caps Lock), together with `space` and `enter` to convert and
   confirm. Set `layout = "jis"` in the profile for the symbols (checked on a unit against a Windows machine set up
   for a Japanese keyboard: all 95 printable ASCII characters came out as typed, `\`, `_` and `|` included;
   the ignored test `the_jis_symbols_are_typed_as_written`). To send Japanese text as such, choose
   a software backend for `type_text` with `via` (`input.exe` sends Unicode; `input-portal` on GNOME types printable
   ASCII only, section 7).
   The keyboard descriptor declares these keys (usages up to 0x91; a host ignores a usage the
   descriptor does not declare, which also dropped the JIS `_`, `\\` and `|` for a while) and says
   "Japan" in its HID country code. `zenkaku` on a target set to the US layout types a backtick. The
   software backend (`input.exe`) sends virtual keys for these keys, which is best effort: the device
   is the reference. If a Windows target does not pass them on although the descriptor declares them,
   look at its keyboard type: the PS/2 values (`HKLM\SYSTEM\CurrentControlSet\Services\i8042prt\Parameters`:
   `LayerDriver JPN` = `kbd106.dll`, `OverrideKeyboardIdentifier` = `PCAT_106KEY`,
   `OverrideKeyboardType` = 7, `OverrideKeyboardSubtype` = 2) are the documented way to say "Japanese
   106/109-key keyboard", and they apply to every keyboard of that machine. The real device test
   checks that the keys arrive with `HID_JIS_KEYS=1`. On a unit, all four keys arrived (the window saw them as key code 229, the IME's own). What
   they do to the IME: 無変換 and ひらがな changed its conversion mode (what it types) and left it
   off; 半角/全角 toggles it on and off (the first press after ひらがな did nothing). So the IME's
   state is to be read, not assumed: `input.exe ime` prints `{"open":true,"conversion":9}` for the
   window that has the focus (or `null` if it cannot be read), and the real device test uses it to
   switch the IME on and off again. The server offers the same to the model as the `ime_state` tool
   (`{"ime":"on"|"off"|"unknown","conversion":n}`): with a `sendinput` input it runs `input.exe ime` by
   itself; with the USB device as the default input, say where the helper is with `ime_command` in the
   profile (`config.example.toml`). Reading it needs software on the target, because the device that
   types is only a keyboard; on Linux that is `scripts/linux-ime/fcitx5-ime-state.sh` for fcitx5 with Mozc
   (section 7: it knows `off`, and says `unknown` otherwise, because Mozc's own mode is not shown). In the test window, a click after a key sequence that left the IME on
   was not counted, and after one that left it off it was.
   A key that sets a state is easier to drive than the toggle: `eisu` turned the IME off from on on a unit
   whose Google Japanese Input has 英数 mapped to "disable the IME" (its key settings, per input mode);
   with other settings or another IME it does something else.
   **`ime_state` and the new Windows Notepad** (issue #33): its text box (`RichEditD2DPT`) takes its input
   through TSF only, and the classic IME interface that `input.exe ime` asks answered `off` while the IME
   was on (typing `ka` made a composing か). The TSF global compartment, the language bar of that thread and
   the UI Automation text of the tray indicator were tried and give nothing. What works is the picture of the
   taskbar's input indicator (the `A` / `あ` by the clock), which the system draws from the real state: for
   windows of that kind (`plan::ime_unreadable`) `input.exe ime` finds the icon with UI Automation, remembers
   where it is (`%TEMP%\hid-computer-use-ime-indicator.txt`, so that later reads take about as long as the
   classic one), copies its 16x16 pixels and tells `A` from `あ` by whether the shape is left-right symmetric
   (`source` in the answer says which way it was read). It needs the indicator to be showing on the primary
   taskbar, and its button name to be in a known language (Japanese or English); otherwise the answer is
   `unknown` with a hint, and the check that works anywhere is to type a letter and look. That path has no
   `conversion`, and a full-width `Ａ` mode reads as off. An app of that kind that is not on the list can still
   read as `off` while the IME is on.

Where the server runs on a different machine from the target, the serial port has to be reachable
from the server. From WSL2 that needs `usbipd` (or run the server on Windows); the device itself
needs nothing but the cable.

## 7. Ubuntu (GNOME on Wayland)

**Status.** Both helpers, the UI tree (`a11y-atspi`, with the `window-locator` Shell extension), the window list and
the IME state have run on a real session (Ubuntu 26.04, GNOME 50.1, Wayland, four 1920x1080 monitors, two of them
rotated by 90; also with monitors at 1.25 and 1.5 next to others at 1.0, and with the USB device plugged into the same
machine): see below.

What the first real run of `input-portal` showed (issue #29), checked with a full-screen test window on each
monitor that logs what it receives (`scripts/gnome-input-check/`):

- It first failed to start: the ScreenCast `select_sources` call was given `persist_mode` and `restore_token`,
  and the portal answered "Remote desktop sessions cannot persist". For a RemoteDesktop session persistence is
  set in `select_devices` only (the documentation says the ScreenCast options "must not be used with a remote
  desktop session"), and the token comes back from `start`, once. Fixed.
- The permission dialog shows **once** (turn remote control on and share all monitors). The helper keeps the
  token (mode 0600), and the next start restored the session in 0.0 s with **no dialog**.
- All four monitors are reachable. The pointer lands exactly where aimed (0.00 logical pixels off, rotated
  monitors included); left, right, double and triple clicks arrive with the right button and count; discrete
  scrolling goes the right way (`dy` > 0 down, `dx` > 0 right, one event per notch); `type` and `key` arrive
  (`a`, `b`, `Return`, `Ctrl`+`a`). This first run had every monitor at 1.0; a monitor at a fractional scale was
  checked afterwards (the pointer notes below), and so were the Japanese keys.

What the first real run of `capture-portal` showed:

- The Screenshot portal asked for permission **once** (a dialog on the first screenshot, which took about
  6 s with the person approving). The answer is kept in the portal's permission store (table `screenshot`,
  an empty app id, `yes`), so later runs, in new processes, show no dialog and take about 0.8 s.
- It returns **one picture of the whole desktop**, whose size is the desktop's physical size (4080x2449 here);
  the helper crops each monitor out of it, and all four came out at the right size (1080x1920 for the
  rotated ones). That each crop shows the monitor it was asked for is checked without looking at the desktop:
  `scripts/gnome-input-check/capture_colors.py` puts a window of one solid colour on every monitor and compares the
  dominant colour and the shape (tall or wide) of each capture.
- With **fractional scales** (one monitor at 1.25, the others at 1.0) the picture is the **logical layout
  drawn at the largest scale**: 4080x2449 logical became 5100x3061. A monitor at a smaller scale is enlarged
  in it (a 1920x1080 monitor at 1.0 takes 2400x1350), and the gaps between monitors are black (98 %
  black, the monitors' regions 0-0.1 % black: measured without looking at the picture, with
  `cargo run --release -p helper-portal --example probe_screenshot`). The helper cuts each monitor's
  region out and brings it back to the monitor's own physical size (Lanczos), so the capture still has
  the size the server expects. This is slower: the portal took about 3.2 s for the 5100x3061 picture (about
  0.7 s at integer scales), plus about 0.6 s of the helper's own work, so about 4 s per capture.
- **Capturing one monitor at a time from a ScreenCast stream** (`cargo run --release -p helper-portal --example
  probe_screencast`, same session and stored token as `input-portal`, so no dialog): each monitor has a stream at
  its own resolution, and a frame arrives in about 0.1-0.2 s, but **only when the monitor's picture changes**; a
  monitor with nothing moving sent none in 15 s, six times over. So reading one frame on demand cannot replace
  the Screenshot portal alone. Drawing the pointer into the stream (`--cursor embedded`) and moving it by a pixel
  (`--nudge`) did make a still monitor send a frame (4 of 4, the current picture, 0.1-0.2 s after the move), but
  only for the monitor the pointer is on, with the pointer in the picture, and it needs input rights. A resident
  consumer that keeps the latest frame, with the portal as the fallback for a monitor that has sent none, is
  what `capture-portal --screencast` does (below, issue #67).
- A monitor that is **rotated** shows its mode on its side. Mutter reports the mode (1920x1080) and a
  `transform` (1 = 90) separately, and the helper used to ignore the transform, which made the desktop look
  wider than the picture and every capture fail. The values are Mutter's own (`gdctl`): 0 normal, 1 = 90,
  2 = 180, 3 = 270, 4 flipped, 5 flipped-90, **6 flipped-270, 7 flipped-180**; 1, 3, 5 and 6 trade width and
  height. That is not the order of Wayland's `wl_output`, so it is not to be assumed from there.

1. Build the helpers on the machine (a normal Rust toolchain; the D-Bus code needs no system
   libraries, only the optional ScreenCast capture below does): `cargo build --release -p helper-portal`. Put
   `capture-portal` and `input-portal` (in `target/release/`) on the `PATH`, or give their full paths in the profile.
2. Use the `gnome` profile of `config.example.toml`.
3. The first `input-portal` start shows the RemoteDesktop permission dialog (turn remote control on; it also
   asks which screens to share: choose all of them). Approve once. The helper keeps the token the portal
   returns in `$XDG_STATE_HOME/hid-computer-use-mcp/portal-restore-token` (mode 0600) and uses it
   next time, which should skip the dialog. It can come back (monitors changed, permission
   withdrawn, some GNOME versions); that is reported on the helper's stderr, never bypassed.
4. `capture-portal` uses the Screenshot portal without a dialog once permitted. If the very first
   screenshot shows a dialog or is refused, allow it once (a wrong click can block the app until
   the stored permission is reset; Flameshot's Wayland notes describe the reset).
   **Faster capture (optional, `capture-portal --screencast`, issue #67).** The Screenshot portal draws the whole
   desktop and the helper crops it: about 0.8 s at integer scales, about 4 s at a fractional scale. With
   `--screencast` the helper also keeps a ScreenCast stream per monitor (a PipeWire client in the helper) and
   answers from the latest frame of that monitor, at the monitor's own size: **about 0.1 s** on the four-monitor
   machine (two rotated), and every monitor came back with its own colour. Build it with
   `cargo build --release -p helper-portal --features screencast`, which needs `libpipewire-0.3-dev` and
   `libclang-dev` (Ubuntu: `sudo apt install libpipewire-0.3-dev libclang-dev`). The first start shows a "share
   screen" dialog; the helper keeps the new token in `$XDG_STATE_HOME/hid-computer-use-mcp/screencast-restore-token`
   (a separate file from the input helper's). A stream is damage-driven, so a monitor that has sent no frame
   yet, or a frame of another size than the monitor, is captured through the Screenshot portal as before; a
   ScreenCast that cannot start (declined, no PipeWire) is reported on the helper's stderr and leaves the
   Screenshot portal in use. `scripts/gnome-input-check/capture_timing.py` times it.
5. Check that it works: the `doctor` tool (nothing is sent) says what is wrong, and `echo $XDG_SESSION_TYPE` should
   be `wayland`. If a capture is refused, the helper says what size of picture the Screenshot portal returned and
   what it expected (the whole desktop in the layout drawn at the largest scale).
6. Register the server with your MCP client (section 4), for example
   `claude mcp add --scope user hid-computer-use -- /path/to/hid-computer-use-mcp --config
   ~/.config/hid-computer-use-mcp/config.toml --profile gnome-via-hid`; a client that is already running has to be
   restarted to see it.

Read-only probe to see what a machine offers (for a bug report):

```sh
echo $XDG_SESSION_TYPE $XDG_CURRENT_DESKTOP; gnome-shell --version
busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.RemoteDesktop | grep -E 'version|AvailableDeviceTypes|ConnectToEIS|NotifyPointerMotionAbsolute|NotifyKeyboard'
busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.Screenshot | grep -i version
gdbus call --session --dest org.gnome.Mutter.DisplayConfig --object-path /org/gnome/Mutter/DisplayConfig --method org.gnome.Mutter.DisplayConfig.GetCurrentState
```

To check input on a monitor-by-monitor basis, run `scripts/gnome-input-check/input_check.py` from a session you
are sitting at (see its header): it opens a test window on each monitor, moves the pointer, clicks, scrolls and
types into it, and compares what the window received with what was aimed at. It never sends a click before the
window has seen the pointer, and never types unless the window is the active one.

**Typing through the portal is printable ASCII only** (`type`: Enter and Tab too). GNOME's remote input takes a keysym
and **drops it without a word** when no key of the current keyboard layout types it: with a Japanese layout `é`, `ñ`,
half-width katakana and `あいう日本語` were all lost while the call answered ok, and `ABC` and spaces arrived. The helper
refuses such a text before typing any of it. The keys do work: `zenkakuhankaku`, `eisu`, `katakanahiragana`,
`muhenkan` and `henkan` all went through the portal and did what they do from the USB device (fcitx5 with Mozc: 半角/全角
turns the IME on and off, `eisu` makes it type Latin letters, `katakanahiragana` hiragana again). So Japanese is typed as
the keys of a person: turn the IME on, type the reading in romaji, convert with `henkan` and confirm with Enter.

### The UI tree on GNOME (AT-SPI)

`cargo build --release -p a11y-atspi`, turn accessibility on once (`gsettings set org.gnome.desktop.interface
toolkit-accessibility true`; it is the same switch as `org.a11y.Status.IsEnabled`), and name the helper in the
profile: `accessibility_command = ["a11y-atspi"]` (the server appends `[--app NAME] --max-nodes N`). It reads the
application that has the active window, or the one `--app` names, and prints roles, names, states, actions, values
(never a password) and positions.

What a real run showed (Ubuntu 26.04, GNOME 50.1, Wayland):

- Roles, names, states and actions come out for GTK 4 (a test window and GNOME Calculator: 45 buttons with the
  `Click` action) as the application says them (Calculator names most of its keys `0`: Python's Atspi says the
  same, it is the application).
- **AT-SPI's screen coordinates cannot be trusted on any toolkit.** A native Wayland window reports its window
  coordinates as screen coordinates (a window at (1080, 289) said (0, 0)); **GTK 4 does the same on X11** (an
  XWayland window at (1080, 1369) said (0, 0)); Qt and Electron give real ones. A real (0, 0) cannot be told from
  one that is not, so the helper does not use them: an element's desktop position is its window's position plus its
  position in the window, and the window's position comes from something that knows it. For a window on the X
  server (XWayland, or an X11 session) that is the X server, matched by process and title (and `_GTK_FRAME_EXTENTS`,
  the shadow a GTK window leaves inside its X window). For a **native Wayland window no ordinary client can tell**:
  `org.gnome.Shell.Introspect.GetWindows` is `Access denied` to an ordinary client and gnome-shell's own AT-SPI tree
  has no application windows. Without more, those elements get no position (the root says why), so the server refuses
  to click them by index and the model clicks them by their place in a screenshot. The GNOME Shell extension below
  (`window-locator`, [#49](https://github.com/small-gear-lab/hid-computer-use-mcp/issues/49)) gives them one.
- Checked end to end with `scripts/gnome-input-check/a11y_check.py`: a test window in four ways (Wayland and X11,
  full screen and an ordinary window), the helper's position of its label, the pointer sent there through
  `input-portal`, and where the window itself saw it. X11: exact (0 px off), including a floating window the window
  manager placed. Wayland: no position without the extension, as it must be (with it, see below).
- **Chrome needs `--force-renderer-accessibility`.** It builds the tree of a page only when asked to: without the flag
  a window is the frame and a few panels (9 nodes), however many accessibility modes `chrome://accessibility` shows
  ticked: those are held only while that page is open and are gone when it is opened again or closed. Start Chrome
  with `--force-renderer-accessibility` (put it in the launcher script of the machine). With it a Chrome window of
  2000 nodes is read in about half a second (the position, the actions and the rest of a node are asked for at once;
  asked one after the other it was 5 s).
- **Which window `ui_tree` reads.** Without `app` it reads the window that is **active and showing**: a minimized or
  off-screen window can keep saying `active` (a Chrome window did, with `minimized` and `offscreen` next to it) and
  cannot have the focus. With `app` it skips the title bars Mutter draws around X11 windows (an application named
  `mutter-x11-frames`, whose window has the client's title and only the minimize, maximize and close buttons), which
  `--app` used to find before the window itself.
- **What a click does to the tree** (checked with the real device, Wayland and X11 test windows, `ui_staleness_check.py`
  and `probe_ui.py`): an `element_index` of a snapshot that a later `ui_tree` replaced is refused; the indices of the
  tree that `include_tree` returns work at once. The tree that comes back with `settle_ms` 0 is read **before** the
  window has updated: a window that changes its UI at once still showed the old tree, and 50 ms was enough for it. A
  window that changes after a delay needs `settle_ms` longer than the delay. So `include_tree` waits 100 ms by default
  when no `settle_ms` is given (0 reads at once), and a slow window needs a `settle_ms` of its own. `ui_tree` takes 0.03 s on a small window, a click with its tree 0.16 to 0.26 s plus `settle_ms`.

### Positions for Wayland windows: the GNOME Shell extension (`window-locator`)

A native Wayland window has no position for AT-SPI (above), and the Shell is the one process that knows where it is.
`gnome-shell-extension/window-locator@small-gear-lab.com` is a small extension that tells **the programs you allow** where a
window is, and `a11y-atspi` asks it. **It is off until you turn it on**, and it answers nobody else.

```sh
scripts/gnome-shell-extension/install.sh        # copies it to ~/.local/share/gnome-shell/extensions
# log out and in once (Wayland reads a new extension at start), then
gnome-extensions enable window-locator@small-gear-lab.com
a11y-atspi allow                                  # a dialog in the Shell names the program and the hash of its file
a11y-atspi allow --list                           # the same, with "also list all windows" ticked beforehand
```

What it does and does not do:

- **Who may ask.** The extension asks the bus which process is calling (`GetConnectionCredentials`), resolves its
  executable and the SHA-256 of that file, and answers only an allowed one. The first call of an unknown program opens a
  dialog in the Shell (*Allow build* / *Allow path* / *Deny*; no answer in a minute is a
  *Deny*, and a *Deny* is not asked again for ten minutes). What is allowed is kept in
  `~/.config/hid-computer-use-mcp/window-locator.json` (0600; the extension writes it, and it can be edited by hand for
  a machine nobody sits at). An exact build stops being allowed when the file changes, so rebuilding asks again;
  *this path* does not.
- **Where the window starts.** The position is the origin of the toolkit's own window coordinates. For a window that
  draws its own frame (GTK) that is the visible window, the Shell's *frame* rectangle; Mutter's "client area" of such a
  window is the whole buffer, **shadow included**, and used as the origin it put every element 14 and 12 pixels too far
  up and left (measured with the pointer on a real session: the visible window was at (1640, 638) and the client area
  said (1626, 626); the headless Shell's rectangles for the same kind of window were frame 240,126 800x500 and buffer
  = client 226,114 828x529). So the extension takes the frame when the client area reaches beyond it, and the client
  area (inside the frame) when the compositor draws the frame. Full screen is the same either way.
- **What it tells.** `Locate(pid, title)` returns the position of **a window the caller already names** (it has the
  process and the title from AT-SPI) and nothing about any other window: an allowed program does not learn the titles
  of windows it did not ask about, and it is not shown any contents.
  The window is found by its process and its title. Chrome adds the profile name to a window's name in AT-SPI
  ("Chatwork - Google Chrome" is "Chatwork - Google Chrome - Marie"), so when no window has the very title, the one
  whose title is that name without " - profile" is taken, if exactly one is. Without that, a program with several
  windows such as Chrome got no position for any of them (measured: 0 of 2000 nodes had one).
- **Listing the windows is a permission of its own, per program** (`"list": true` in that program's entry in the
  configuration; off unless it is exactly `true`). `List()` returns every window a person would call one (normal
  windows and dialogs; not panels or popups) with its title, class, frame, focus and minimized state, which is
  more than a program that was allowed to ask where *its* window is should get without being asked about. So the
  dialog has a box, *Also let it list all windows, with their titles*, unticked unless the program asked for the
  list first (`a11y-atspi allow --list`, or a call of `List`: then it starts ticked, and the person can untick it).
  A program that is already allowed without the list and then asks for it gets a second dialog about the list alone
  (*Allow list* / *Deny*), and *Allow list* widens only that program's entry; a *Deny* there does not take away the
  positions, and is not asked again for ten minutes. There is no switch for everybody: the `list_enabled` of an
  earlier version of the file is not read, so nothing that was on for all is on for any. This is what
  `a11y-atspi windows` (the `window_list_command` of a Linux profile) needs.
- **What it does not protect against.** A process of the same user that can write the allowed program's path or the
  configuration file, or `ptrace` the program, can pass as it; the hash pin and a root-owned location make the first
  harder and nothing here stops the second. It keeps *unrelated programs* from reading where windows are, which GNOME
  hides from them on purpose; it does not stand against code that already runs as you. The process id of a caller
  could in principle be reused by another process between the bus's answer and the check of its executable (the
  check is repeated, so the gap is a few milliseconds).
- **Trying it without touching your session.** `scripts/gnome-shell-extension/run-headless.sh COMMAND` runs the command in
  a private session with a headless GNOME Shell that has the extension loaded (its own bus, a throw-away data and
  configuration directory, in-memory settings; the real dconf is not written), and `check-locate.sh` is such a command.
  On a real run it showed: the extension loads; `Ping` answers anyone; a program that is not allowed gets a dialog
  and `ConsentPending`, then `NotAllowed` once the dialog times out, and the error names the caller's executable
  (`/usr/bin/gdbus`); no configuration file is written unless someone allows; an allowed program is told the place of
  the window, and the same program with a different file hash is not. The decisions are tested with
  `gjs -m gnome-shell-extension/window-locator@small-gear-lab.com/test-policy.js`.

### The pointer of `input-portal` at a fractional scale

With a monitor at a fractional scale (HDMI-1 at 125 % next to monitors at 100 %) the portal says
a monitor's stream is its logical size (1536 x 864) but carries the frames at the physical size (1920 x 1080), and the
compositor takes `NotifyPointerMotionAbsolute` in the frames' pixels. The helper used to send the position in the
logical size and the pointer landed 0.8 of the way (the middle of the monitor sent as 768 of 1536 landed at 614): up
to 269 logical px off. It sends the physical offset into the monitor now, and all four monitors are 0.00 px off at
125 %. Clicks, scrolling and keys were right all along.
**A limit remains** (Mutter, not the conversion): the portal refuses a position (`Invalid position`) beyond the width
of the widest stream in logical pixels, whatever the monitor. With HDMI-1 at 125 % and the monitors beside it at
100 % the widest is the 1920 of a monitor at 100 %, and the whole of HDMI-1 is reachable; with a second monitor at
125 % or 150 % (widest 1536) a monitor of 1920 physical pixels can be aimed at only up to x = 1535, and the right
fifth of it cannot (a refused move is an error; nothing lands elsewhere). Measured on two layouts, one with a gap
beside the smaller monitor and one without (both monitors 1536 x 864 logical, stacked): the same limit, so it is
not the gap. Ways round it: keep one monitor at 100 % and as wide as the others, or use the USB device with
`hid_space = "logical_desktop"`, which reached the whole of every monitor at 125 % and 150 % mixed.

### Checking that a capture shows the monitor it was asked for

`scripts/gnome-input-check/capture_colors.py SERVER CONFIG PROFILE` opens a full-screen window of one solid colour on
every monitor (`probe_color.py`), captures each monitor through the server's `screenshot` and compares the dominant
colour and the shape (wide or tall) of every picture with what that monitor was given. The pictures are only counted
and deleted, so nobody has to look at a picture of the desktop, which holds the person's work. Measured on the four
monitors here (two of them rotated, scale 1.0): every capture was the colour of its own monitor (100 % of the picture),
and the two rotated monitors came back tall (882 x 1568 for 1080 x 1920).

### Do the portal helpers start without their dialogs after a reboot?

`scripts/gnome-input-check/restore_check.py INPUT_PORTAL CAPTURE_PORTAL` answers it: run it **right after logging in**,
before anything else has started `input-portal` (the restore token is used once and replaced, so an earlier start
would use it up). It prints the boot time, the session start and when the token file was written (a token older than the
boot was made before it), times `input-portal`'s `hello` (a few seconds: restored from the token with no dialog; longer: a
dialog was waiting) and one capture of `capture-portal` (about a second: the Screenshot permission in the portal's
store is still there), and ends with a verdict line for each. It types and clicks nothing.

### The IME state on Linux (`ime_state`, fcitx5 with Mozc)

`scripts/linux-ime/fcitx5-ime-state.sh` is the `ime_command` for a desktop whose input method is fcitx5 with Mozc
(checked on Ubuntu 26.04 / GNOME 50 with fcitx5 5.1, with **both** frontends: fcitx5's Wayland IM, which needs a Mutter that
serves `input-method-v2` (a local patch behind the experimental feature of that name here), and the IBus frontend that
stock GNOME uses, by switching that feature off: the same table below came out of both). It answers what is known and says
`unknown` for the rest, because **fcitx5 does not show Mozc's own mode**. Measured with the USB device and a window
with a text field, typing `ka`:

| after | `fcitx5-remote` | `ka` came out as |
|---|---|---|
| IME off | 1 | `ka` |
| 半角/全角 | 2 | `か` |
| 英数 (`eisu`) | **2** | **`ka`** (direct input) |
| ひらがな (`katakanahiragana`) | 2 | `か` |

So with an unpatched Mozc **1 is "off"** (the script prints `{"open":false}`) and **2 is "on or direct input"** (the script prints
`null`: the tool then tells the model to type a letter and look at the result). Nothing else is readable from outside:
`fcitx5-remote` has no more, the controller's `CurrentInputMethodInfo` has a fixed label, `DebugInfo` is the same in every
mode, and no panel (kimpanel) is in use with the Wayland IM, so no mode is sent to one. (fcitx5's `kimpanel` addon would
send the mode to `org.kde.impanel`, which the `kimpanel@kde.org` Shell extension owns here, but with a Wayland IM it made
the IBus popup and fcitx5's own popup compete and appear in odd places, so it is switched off.) The 半角/全角 key is the
fcitx5 trigger key here (it switches fcitx5 between active and inactive; Mozc's own mode stays), and the Eisu and Hiragana
keys are Mozc's.

**With a patched Mozc the mode can be read.** Mozc's fcitx5 engine knows its mode (`MozcState::GetCompositionMode`, per
input context) and tells it only to fcitx5's own user interface. `scripts/linux-ime/mozc-publish-composition-mode.patch`
makes `MozcEngine` also write the name of the mode (`mozc-mode-hiragana`, `mozc-mode-direct`, ...) to
`$XDG_RUNTIME_DIR/fcitx5-mozc-mode` when the mode changes and when an input context takes the focus. Add it to the Debian
packaging of `fcitx5-mozc` as the last quilt patch (it applies to Mozc 3.35.6354 with `0001-Support-fcitx.patch` of
phoepsilonix/mozc-deb, and the packaging's `build.sh build` picks it up from `debian/patches/series`). With it the script
prints on for Hiragana and the Katakana modes, and off for Direct and the two ASCII modes, which type letters as they are.
Measured on that build (`scripts/gnome-input-check/ime_mode_file_check.py`, the keys sent through `input-portal` to a test
window with a text field):

| after | `fcitx5-remote` | mode file |
|---|---|---|
| (the window takes the focus, IME off) | 1 | `hiragana` |
| 半角/全角 | 2 | `hiragana` |
| 英数 (`eisu`) | 2 | `alpha_half` |
| ひらがな (`katakanahiragana`) | 2 | `hiragana` |
| 半角/全角 | 1 | `hiragana` |

and with 2 and `hiragana`, typing `ka` gave か. So the two together are the answer: `fcitx5-remote` says whether fcitx5 passes
keys to Mozc, and the file says what Mozc then does with them. The file belongs to the input context that last took the
focus or changed its mode; after fcitx5 is restarted it does not exist again until that happens, and the script then says
`unknown`, as it does for an unpatched Mozc. Plain IBus with Mozc, without fcitx5, is out of scope (#31).

### The experimental features these measurements were made with

The fractional-scale results above (the capture of a monitor at 125 %, `logical_desktop`, XWayland at scale 2, the
portal's pointer limit) were measured with `org.gnome.mutter experimental-features` =
`['scale-monitor-framebuffer', 'xwayland-native-scaling', 'input-method-v2']`: the first two are Mutter's own
experiment for fractional scaling (without the first, GNOME offers only whole scales), the third is a local patch
(see above). Another set of features may give other numbers, the XWayland scale and the stream sizes in particular;
read them again with `gsettings get org.gnome.mutter experimental-features` before comparing.

### Using the USB device on this GNOME desktop itself

The device is a serial port and a keyboard and mouse at once, so it can be plugged into the machine that runs the
server: the desktop then is the target, which is how `ui_tree` -> `click` by `element_index` -> the device -> the click
was checked end to end (`scripts/gnome-input-check/hid_click_check.py`).

- **`hid_space = "logical_desktop"`.** On this desktop (Ubuntu 26.04, GNOME 50, Mutter) the device's absolute range
  covers the **whole desktop**, the bounding rectangle of all monitors **in the compositor's logical pixels**, not the
  primary monitor. With the default `primary` a click aimed at the middle of a window on the primary monitor landed
  396 px too low (x was right): the four monitors here span (0, 0) to (4080, 2450), and the middle of the primary one
  (y 289 to 1369) is not the middle of that. With `virtual_desktop` (the bounding rectangle of the project's desktop
  pixels) the click lands in the middle of the label, **0 px off**, **while every monitor has the same scale**. With
  HDMI-1 at 125 % next to monitors at 100 % it landed (+103.5, +90.5) px off: the desktop pixels are the logical
  positions times the largest scale (1.25) but each monitor keeps its physical size, so that rectangle (4830 x 2791)
  is not the logical one (4080 x 2449) times one number. `logical_desktop` takes the pixel to the logical layout
  through the monitor it is on (and that monitor's own scale) before it becomes a position in the device's range.
  `doctor` cannot tell the spaces apart (it reports `hid.space` as `ok` for all of them, because each matches a
  monitor). The `[profiles.gnome-via-hid]` example in `config.example.toml` has it.
- **Checked at 125 %.** With HDMI-1 at 125 % next to monitors at 100 % (one of them rotated), `logical_desktop` lands
  the click within 0.5 px of the middle on Wayland windows on every monitor, and exactly on X11 (XWayland) windows,
  full screen and ordinary, on HDMI-1 and eDP-1 ([#58](https://github.com/small-gear-lab/hid-computer-use-mcp/issues/58)).
  XWayland runs at an integer scale there (2) and the X server's coordinates are twice the logical ones (measured: the X
  root is 8160 x 4898 for a logical layout of 4080 x 2449; a window at logical (1080, 505) is at X (2160, 1010)), so
  `a11y-atspi` divides an X window's position by that scale (the X root's width over the logical layout's width), turns
  the logical position into desktop pixels through the monitor layout like a Wayland window's, and takes the unit of
  its elements from the window's size: GTK reports logical pixels (the X window is twice as wide as AT-SPI says), a
  toolkit that does not know about the scale reports X pixels (the same width); anything else has no position. One
  X11 ordinary-window click landed (+8.5, +58.5) px off once and did not in the four runs after it; the person at the
  desk thinks they may have touched the mouse during that run, which would do it (a real mouse moves the pointer
  between the device's move and its press), so keep your hands off the mouse while `hid_click_check.py` runs.
- **`layout` is the desktop's own layout.** The device sends key positions, and the desktop turns them into characters
  with whatever layout it is set to, so `layout` in the profile has to be that one, not the layout of the keyboard under
  your fingers (`gsettings get org.gnome.desktop.input-sources sources` says it: `jp` is `"jis"`, `us` is `"us"`).
  With the wrong one the letters and digits are right and the symbols are not: a profile with `"us"` on a JIS desktop
  typed `:` as `+`, `(` as `)` and `)` as `~`. With `"jis"` on that desktop all 94 printable ASCII characters
  (`!"#$%&'()*+,-./0-9:;<=>?@A-Z[\]^_\`a-z{|}~`) came out as typed in a test window with a text field
  (`probe_ime.py`; the IME off, `ime_state` says `off`).
- **The serial port needs a group or a rule.** `/dev/ttyACM*` is `root:dialout`, mode 660. Adding yourself to
  `dialout` works only for sessions that start after the user manager restarts: with lingering on (the user manager
  keeps running across log-outs) a fresh log-in still has the old groups; a reboot, or a udev rule that tags the device
  for the person at the seat, fixes that:
  `SUBSYSTEM=="tty", ATTRS{idVendor}=="1209", ATTRS{idProduct}=="0001", TAG+="uaccess"` in
  `/etc/udev/rules.d/70-hid-computer-use.rules`, then `sudo udevadm control --reload && sudo udevadm trigger`.
- **Do not start the server (or `a11y-atspi`) through `sg dialout`.** A process whose group was switched is not
  dumpable, so the Shell extension cannot read its `/proc/<pid>/exe` and answers `Failed`: no position for a Wayland
  window, no `list_windows`.

Other Linux desktops are not covered (the helpers use GNOME's Mutter for the monitor layout).

## 8. Several clients at once (`--serve` and `--connect`)

An MCP server that a client starts is one process per client, and the USB device's serial port can be opened by one
process only: a second client (a second Claude Code session, say) found it "busy". The portal helpers have the same
shape (`input-portal`'s restore token is single-use). So the server can run **once** and be shared (issue #80):

```sh
# the one resident server: it owns the device and the helpers
hid-computer-use-mcp --serve --config ~/.config/hid-computer-use-mcp/config.toml --profile gnome-via-hid

# what every client starts instead of the server (it needs no configuration)
claude mcp add --scope user hid-computer-use -- /path/to/hid-computer-use-mcp --connect
```

`--connect` is a relay: it copies what the client writes on stdin to the server and what the server answers to
stdout, so a client sees an ordinary stdio MCP server and nothing in it changes. The server listens on a **Unix
socket**, `$XDG_RUNTIME_DIR/hid-computer-use-mcp.sock` by default (`--endpoint` or `HID_COMPUTER_USE_ENDPOINT` to choose
another one; under `$TMPDIR` where there is no `XDG_RUNTIME_DIR`, as on macOS), and on Windows on a **named pipe**,
`\\.\pipe\hid-computer-use-mcp-<user>`. A Unix socket path can be about 100 bytes at most.

What is shared and what is not:

- **Shared**: the device, the helpers (so the permission dialogs and tokens are touched once), and the safeguards: the
  stop file, the rate limits (they count across clients, because it is one device), the confirm and blocked keys,
  `allow_windows`. A stop of the USB device reaches every client.
- **Each client's own**: the latest screenshot (coordinates are pixels of it) and the latest `ui_tree` snapshot. A
  client that has taken no screenshot cannot click by coordinates, whatever the others have done.
- **One at a time**: two clients driving one pointer at once would be a conflict, so an action (`mouse_move`, `click`,
  `drag`, `scroll`, `type_text`, `key`, `run_batch`) holds the input for as long as it runs, and a `run_batch` for all of
  its steps. Another client's action waits for its turn, up to 30 seconds, and then fails with "another client is using
  the input; try again". A person's confirmation of a key does not hold the input while they decide. Looking
  (`screenshot`, `zoom`, `list_monitors`, `list_windows`, `ui_tree`, `ime_state`) is never held up.

Who can use it: a client of the **same user** only. The socket file is mode 0600, a peer of another user is refused, and
a path that is not a socket is never removed (a socket that nobody listens on, left by a server that was killed, is).
The named pipe is created once (a second server, or a program that took the name first, makes creating it fail), rejects
clients from other machines and is not given to other users by its default permissions. Whoever can connect can do what
the server can do, which is what starting the server would let them do anyway.

`--serve` stops on Ctrl-C or SIGTERM and removes the socket. To keep it running, a user service does it
(`systemctl --user enable --now hid-computer-use-mcp.service`):

```ini
# ~/.config/systemd/user/hid-computer-use-mcp.service
[Unit]
Description=hid-computer-use-mcp, the one server that several MCP clients share (--connect)

[Service]
ExecStart=/path/to/hid-computer-use-mcp --serve --config %h/.config/hid-computer-use-mcp/config.toml --profile gnome-via-hid
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
```

Two things to know when it runs as a service:

- **The server reads its configuration when it starts.** A change to the profile (the `layout`, say) takes effect after
  `systemctl --user restart hid-computer-use-mcp.service`. That ends every client's connection: the relays exit, and a
  client has to connect again (in Claude Code, `/mcp`, then `hid-computer-use`).
- **It needs the environment of the desktop session**, which the user manager of a GNOME session has (`DISPLAY`,
  `WAYLAND_DISPLAY`, `XAUTHORITY`, the session bus). Without them the helpers cannot reach the portals and the window
  positions of X11 windows are not known.

Measured on the four-monitor GNOME machine with `scripts/gnome-input-check/shared_server_check.py`: two relays connected
at once and took a screenshot of every monitor each, a third client's click without a screenshot was refused, and the
second client kept working after the first had gone. Run as the user service above, `doctor` through a relay said
`ok` for all nine checks (the USB device, the IME state, the window list, the UI tree), two Claude Code sessions used the
one device at the same time, and the service was restarted and the sessions connected again. Not done yet: a relay that
starts the server when none is running, the operation log does not say which client did what, `doctor` does not list the
clients, the service has not been seen to come back after a reboot or a log-out, and the Windows named pipe has been
compiled and linted but not run on a Windows machine. With the USB device on a Windows
machine and a client in WSL2, the relay is the Windows build (`hid-computer-use-mcp.exe --connect`), started through
interop like the server is today.
