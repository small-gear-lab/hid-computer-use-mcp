# Architecture

This document explains how the pieces fit together and why. The README has the short version;
[protocol.md](protocol.md) specifies the wire format between the host and the USB device.

## The idea

A model that uses a computer needs two things: to **see** the screen and to **act** on it. This
project keeps those two apart, behind small traits (a third, read-only one for the UI tree is below), so that each
can be done in whatever way suits the machine being controlled:

```
                         MCP client (the model)
                                 |
                      MCP over stdio (rmcp)
                                 |
                       +---------+---------+
                       |     mcp-server    |   tools, coordinates, config
                       +----+---------+----+
                            |         |
                  CaptureBackend   InputBackend         (traits in `core`)

 CaptureBackend
   +-- capture-command     runs capture.exe                     (capture-windows)
   +-- helper-session      a resident capture-portal            (GNOME)

 InputBackend
   +-- input-command       runs input.exe, SendInput            (input-windows)
   +-- hid-serial          the USB HID device                   (M5Stick firmware: protocol.md, hid-device-core)
   +-- helper-session      a resident input-portal              (GNOME)
   +-- NoInput             look-only
```

`helper-session` is the backend for a **resident helper** process (the GNOME portals, below): `capture-portal`
looks, `input-portal` types and clicks, each started once and kept.

The server never knows which backend it has. Everything specific to one way of capturing or
injecting lives behind a trait; everything about *what the tools mean* lives in the server.

The accessibility backend is a third, read-only pillar (`AccessibilityBackend` in `core`,
`CommandAccessibility` in `mcp-server`): the server asks it for a snapshot of the UI tree and
keeps the latest one under a `snapshot_id`. `click` with an `element_index` resolves it to the
centre of the element's bounds (desktop pixels), checks that the input backend reaches that
monitor, and then sends an ordinary move and click through the input backend, so the safeguards
apply as to any click. A snapshot that a later `ui_tree` replaced, an element that is disabled or
has no position, and a position outside every monitor are refused before anything is sent.
An action can return the tree it leaves behind (`include_tree`, next to `return_screenshot`): it is
read after `settle_ms` (100 ms when `include_tree` is on and none is given), replaces the latest snapshot like a `ui_tree` call, and is refused up front
when no tree can be read. A tree that fails to read after the action has happened comes back as
`ui_tree_error` in its place, because the action cannot be undone and the call must not claim it failed.
Acting through the platform's own actions (invoke, set value) would bypass the input backend, so
it is not part of this pillar; if it is ever added it is opt-in per profile and off by default.

## Checking the setup

The `doctor` tool asks each part what it can say about itself and sends no input. An input backend
answers through `InputBackend::checks` (default: nothing): the USB device through a ping and its
emergency stop, the safeguards (`SafeInput`) through the stop file and the `allow_windows` rule against
the window that has the focus now. The server adds the capture backend, which monitors each input
reaches, and one read of each helper on the target (IME state, window list, a one-node UI tree).
Statuses are `ok`, `warn` (works, but may not do what is expected: a monitor the input cannot reach, a
focused window that is not allowed), `fail` and `off` (not set up in this profile); the answer's `ok`
is false only when something failed. The slow helpers run side by side, each under its own timeout.

## Terms

- **Desktop pixels**: positions on the target's virtual desktop in physical pixels. The origin
  is the primary monitor's top-left, and a monitor placed above or to the left has negative
  coordinates. This is the one coordinate space backends talk in.
- **Image pixels**: positions in the screenshot the model sees. The model only ever uses these.
- **Source**: the rectangle of the desktop a screenshot shows (a whole monitor, or the cropped
  region of a `zoom`).
- **Latest screenshot**: the most recent image returned by `screenshot` or `zoom` (or by an
  action with `return_screenshot`). Pointer tools interpret coordinates against it.
- **HID space**: the desktop rectangle that an absolute HID device's range (0..=32767) is mapped
  onto by the target operating system (the primary monitor unless configured otherwise; the whole
  virtual desktop on Windows with `drivers/mousevdesk` installed, `hid_space = "virtual_desktop"`; on GNOME
  (Mutter) the bounding rectangle of the monitors in the compositor's *logical* pixels,
  `hid_space = "logical_desktop"`).
- **Reach**: the monitors an input backend can address (`Capabilities::monitors`).
- **Profile**: a named choice of capture and input backend in the configuration file.

## Coordinates

Three spaces and two conversions, all in `core`:

```
image pixels --image_to_desktop--> desktop pixels --desktop_to_hid / normalize_axis--> device range
```

- The returned size is decided in one place (`fit_long_edge`: long edge at most 1568, aspect
  ratio kept, rounded, never enlarged).
- Only the integer sizes in the screenshot metadata (`source` and `image`) are authoritative.
  `derived.scale` is informational because the two axes can differ slightly after rounding.
- A point is converted through the centre of its pixel and floored; out-of-range positions are
  clamped. `normalize_axis` is the single rule for every absolute scale (the HID range and the
  65535 scale of `SendInput`). Regions (`zoom`) map edges exactly and round outwards.
- A backend that cannot reach a monitor says so (`Capabilities::ensure_reach`), and the server
  refuses the action instead of sending input to a different monitor.

## Backends

| | Reaches | Does not reach | Needs on the target |
| --- | --- | --- | --- |
| `input.exe` (`SendInput`) | every monitor | UAC prompt, sign-in screen, elevated windows | the helper program |
| USB HID device | the monitor its range maps onto (primary by default); UAC, sign-in, BIOS | other monitors unless the OS is set up for it (on Windows: `drivers/mousevdesk`; on GNOME `logical_desktop` covers all) | nothing |
| `input-portal` (GNOME RemoteDesktop portal) | the monitors the portal streams, at any scale, with a Mutter limit: a position beyond the widest stream's logical width is refused ([setup.md](setup.md)) | the sign-in screen, firmware setup | the helper and a one-time permission |

Both are needed: injection reaches everything on a normal desktop, while a physical keyboard and
mouse are the only thing that works at the sign-in screen, in firmware setup, or on a machine
where nothing can be installed. Which one is used is a choice, never an automatic fallback,
because silently switching would change what a click does. A profile has one **default** `input`
and may list `input_alternatives` (named); the input tools take an optional `via` argument that
picks one for that call. An unknown name is an error that lists the choices. The chosen backend
is asked whether it reaches the target monitor like any other, and every backend has its own
`SafeInput` with the same policy (the rate limits count per backend).

**At a UAC prompt** (Windows shows it on the secure desktop), measured on Windows 11 with a harmless
elevated program (`crates/mcp-server/tests/real_uac.rs`, an ignored test): `capture.exe` fails with
"invalid handle" (0x80070006), `input.exe foreground` prints `null`, `input.exe` cannot send anything
(`SendInput sent 0 of 4 events (error 5)`), and the USB device answers it: Alt+Y pressed "Yes" and the
elevated program ran. The same with Windows 11's `sudo` (in its force-a-new-window mode), which asks the
same prompt. So a model that gets a screenshot error and no focused window may be in front
of a UAC prompt or the sign-in screen, which it cannot see (`capture.exe` says so in its error); only the device reaches it, and only by
keys (Alt+Y, Esc), because the buttons cannot be seen to be clicked. `allow_windows` refuses there
(no focused window can be read, and unknown means refuse), so answering a prompt through a profile
that has it needs a decision by the person.

A window of an **elevated** process is a different case: Windows drops input that `SendInput` sends to it
(UIPI) and `SendInput` still reports success, so nothing says it did not arrive (an injected `echo` simply
never showed up in an administrator PowerShell, while the USB device typed into it). `input.exe` therefore
looks before it sends: for keys it asks whether the window that has the focus belongs to a process with
administrator rights, for a mouse button or the wheel whether the window under the pointer does, and if it
does (and `input.exe` itself is not elevated) it sends nothing and fails with a message that points to the
USB device. `input.exe foreground` shows the same fact as `elevated`. The check for the pointer is written
but has not been tried on a unit.

Backends that run a helper program do so **once per operation** (`command-runner` adds timeouts
and kills hung processes). Measured through WSL2 interop this costs about 0.1 s per call, which
is fine. Where a permission is asked once per session (the GNOME portals) a **resident helper** is
used instead (`session` backends, [helper-session.md](helper-session.md)): it is started once and
kept, and a request that failed is never repeated.

### Reading the target's state

Some things the model needs to know cannot be had from the input device, which is only a keyboard:
the **focused window** (for `allow_windows`), the **list of windows** (`list_windows`, `input.exe windows`)
and the **IME state** (`ime_state`). All three are read on the
target by a helper command that prints JSON (`input.exe foreground`, `input.exe windows` and `input.exe ime` on
Windows; `CommandWindows`, `CommandIme` in `mcp-server`). With a `sendinput` input the commands default to
that helper; with the USB device as the input the profile names them (`safety.window_command` for the focus,
`window_list_command`, `ime_command`). On GNOME the list is `a11y-atspi windows` (which asks the `window-locator`
Shell extension) and the IME is `scripts/linux-ime/fcitx5-ime-state.sh` for fcitx5 with Mozc, which knows `off`, and `on` too
when Mozc has the small patch next to it that makes it write its mode to a file. Where nothing can read it, the tool says so (or answers `unknown`) rather than
guessing: typing Japanese is done with keys, and 半角/全角 only toggles the IME, so a model looks
before it presses.

## The USB device

The device is a composite USB device (CDC serial + HID keyboard + HID absolute mouse) that
stays plugged into the target. The host sends it commands over the CDC port using the protocol
in [protocol.md](protocol.md), and it replays them as HID.

- It is deliberately simple: no key names, no keyboard layouts, no knowledge of monitors. The host
  sends modifier masks and HID usage IDs and values in the device's own range.
- `hid-device-core` is the device's logic as a `no_std` state machine (handshake, command
  validation, emergency stop, releasing held buttons, line framing). It has no dependency on a
  HAL or a USB stack, so the same code runs on the chip and in host tests, and it is checked
  against the same sample messages as the host side (`protocol-samples.ndjson`).
- `hid-serial` is the host side: the client (handshake, answers matched by id, timeouts, refusal
  while the emergency stop is engaged, reconnect on the next call), a simulated device, and the
  `InputBackend`. Typing supports printable ASCII on a US or a JIS layout (the profile's `layout`:
  a usage is a key position, so the host has to know the target's layout). Japanese is not typed as
  characters: the IME keys exist as named keys (`zenkakuhankaku`, `henkan`, `muhenkan`,
  `katakanahiragana`, `eisu`), and `input.exe` (`via`) can type any Unicode text (`input-portal` types printable ASCII
  only: GNOME drops a character no key of the layout types, so it refuses such text).
- The device also has a small **settings menu** on its two buttons (screen rotation and backlight brightness, kept in its
  flash). Opening it engages the emergency stop, and leaving it keeps the device stopped.

## Several clients

A server that a client starts over stdio belongs to that client, and some of what it owns can be had by one process
only (the USB device's serial port, the single-use restore token of `input-portal`). `--serve` runs the server once, and
`--connect` is the relay a client starts instead: stdin and stdout to a Unix socket (a named pipe on Windows), one
JSON-RPC message per line, as stdio already is (`mcp-server/src/shared.rs`). Every connection gets a **session**
(`ComputerUse::session`): the backends and the safeguards are shared; the latest screenshot and the UI snapshot, which
coordinates and `element_index` refer to, are the client's own. An action holds the **input gate** (`lease`) while it
runs, so that a drag is not cut in two by another client's click; a `run_batch` holds it for all its steps, and the
question to a person about a key does not hold it. The transport is a file system object only the user can open, not a
network port: a localhost WebSocket or HTTP port is reachable from any page in the user's browser.

## Safeguards

A model controlling a real machine needs limits. `SafeInput` wraps any `InputBackend` (so the
HID device and `SendInput` get exactly the same protection, and it is tested with mocks) and
every profile gets it, on by default:

- **Operation log**: one JSON line per operation, refused ones included (`ts_ms`, `op`,
  `detail`, `result`). The log line is written *before* the operation, so one that hangs is
  still on record, and if the log cannot be written the operation is refused rather than done
  unlogged. The text given to `type_text` is not logged unless `log_text` is set, because it can
  contain passwords.
- **Rate limits**: at most `max_per_second` (20) and `max_per_minute` (600) operations. A refused
  operation is reported, never queued, and does not use up quota.
- **Key combinations, in three tiers**: *blocked* (always refused, never put to anyone), *confirm*
  (a person is asked first) and everything else (allowed). By default `ctrl+alt+delete`, `alt+f4`,
  `meta+l`, `meta+r` and `ctrl+shift+esc` need confirmation and nothing is blocked outright. Matching
  is exact after aliases and modifier order are normalised (`win+l`, `super+l` and `CMD+L` are all
  `meta+l`). A combination in both lists is blocked; each setting replaces its default list.
- **Confirmation** is asked by the server through the MCP client (elicitation: a form with one
  checkbox that names the combination), not by `SafeInput`, because it needs the client connection.
  Only a clear yes runs the key, once. A decline, a cancel, an unticked box, a timeout (60 s) and an
  error all refuse it, and **a client that does not support elicitation gets a refusal** that says
  how to change the setting, never a silent pass.
- **Batches** (`run_batch`) change how a person is asked, not what is allowed. A batch is up to 20
  steps, each exactly what the tool of that name does, so every step still passes the guard above (the
  limits count per operation, so a long batch of clicks can trip `max_per_second`; that step fails and
  `on_error` says what follows). The model says what the batch is for (`intent`) and, for each key
  combination in it that is on the confirmation list, why it is pressed (`key_purposes`). A confirm key
  without a reason refuses the batch and the error names it. A batch with such keys is put to the person
  **once, as a whole**: the intent, the list of steps (typed text is not repeated, only its length) and
  the keys with their reasons. A yes lets the batch press them without asking again; a no, a cancel,
  an error and a client that cannot be asked all run nothing. A batch without confirm keys is not put
  to anyone, like the calls it consists of. A **blocked key refuses the whole batch before its first
  step**, and everything else that can be checked without running (arguments, key syntax, waits that add
  up past 120 s, an `include_tree` the setup cannot meet) is checked first, so a refused batch has done
  nothing. What follows a step that fails at run time is the caller's choice (`on_error`: `stop`, the
  default, skips the rest; `continue` runs it); the answer lists every step as `done`, `failed` or
  `skipped`, and is an error result when any step failed or was skipped.
- **Stop file**: while the `stop_file` exists, all input is refused. Creating a file is the
  quickest way to stop the model from outside; the USB device has its own button for the same
  purpose ([protocol.md](protocol.md)).
- **Allowed windows** (`allow_windows`, off by default): input is sent only while the focused window
  matches an entry (executable file name and/or title text). The focus is read before every
  operation (`input.exe foreground` on Windows), and an unknown focus (no window, an error, an
  unreadable path of an elevated process) refuses, so it fails closed. Limit: a click goes to the
  window under the pointer, which can differ from the focused one, so this guards typing and keys
  well and clicks only as far as the focus follows the pointer.
- **Releasing is always allowed.** Letting go of a mouse button is never refused or counted, so a
  limit that trips in the middle of a drag cannot leave a button held down.

A refusal is a tool error (`isError`) whose text says why and which setting to change. Looking
(`screenshot`, `zoom`, `list_monitors`, `ime_state`) is never limited, so a stopped model can still see.

## Failure behaviour

- An action that fails returns a tool result with `isError`, so the model sees the reason.
- A failed device exchange is never retried silently (a click must not happen twice); the next
  call reconnects.
- The device releases everything when the host disappears or a held button goes quiet for 10 s,
  and an emergency stop on the device blocks all input until released.

## Testing

Everything that does not need an operating system is plain code with tests: planning events for
`SendInput`, key parsing, conversions, the protocol, the device logic. Backends are tested
against mocks and a simulated device. Checks that need real hardware are `#[ignore]` tests that
say how to run them. `scripts/check.sh` runs formatting, clippy (`-D warnings`) and the tests on
Linux and, from WSL2, natively on Windows.
