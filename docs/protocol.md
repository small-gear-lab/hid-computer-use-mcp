# Firmware–host protocol (version 1)

The host (the MCP server) talks to the USB HID device (M5Stick, ESP32-S3) over the device's
USB CDC serial port. The device shows up to the *target* machine as a keyboard and an
absolute-position mouse; this protocol is how the *host* tells it what to do.

The device is deliberately simple: it does not parse key names, know keyboard layouts or know
anything about monitors. The host converts everything to HID values.

## Framing

- UTF-8 text, **one JSON object per line**, terminated by `\n` (`\r\n` is accepted).
- A line is at most **512 bytes**. A longer line is answered with `line_too_long` and dropped.
- The host sends *requests*. The device answers each with exactly one *response* and may send
  *events* at any time.

## Requests and responses

```json
{"id": 7, "cmd": "mouse_move", "x": 16384, "y": 16384}
{"id": 7, "ok": true}
{"id": 8, "ok": false, "error": {"code": "bad_args", "message": "x out of range"}}
```

- `id` is a 32-bit unsigned integer chosen by the host. The response carries the same `id`.
  The host never reuses an id while its request is outstanding. A response with an unknown id
  is ignored.
- The device handles requests in order and answers each one when the action has been **handed
  to the USB stack**, not when the target has reacted.
- Unknown fields are ignored; missing or out-of-range fields are `bad_args`.

### Commands

| `cmd` | Fields | Effect |
| --- | --- | --- |
| `hello` | `protocol` (u32) | Handshake, see below. Must be the first request after connecting. |
| `ping` | | Does nothing; answers `ok`. |
| `mouse_move` | `x`, `y` (0..=32767) | Moves the absolute pointer. 32767 is the far edge of the device's range. What the range covers is up to the target: on Windows it is the primary monitor, unless a filter on the target widens it to the whole virtual desktop (`drivers/mousevdesk`); on GNOME (Mutter) it is the whole desktop, the bounding rectangle of the monitors in the compositor's logical pixels. The host's `hid_space` setting has to say which. |
| `mouse_button` | `button`, `pressed` | Presses or releases a button (for drags). `button` is `left`, `right` or `middle`. |
| `mouse_click` | `button`, `count` (1..=3) | `count` press/release pairs in quick succession (double click = 2). |
| `scroll` | `dx`, `dy` (i32) | Wheel notches; positive `dy` scrolls down, positive `dx` scrolls right. The device splits large values into several reports. |
| `mouse_move_rel` | `dx`, `dy` (i32, at most 8128 each way) | Moves the pointer **by an amount** through a second, relative mouse (positive `dx` right, positive `dy` down), in reports of at most 127 counts. Unlike `mouse_move` on an unfiltered target it is not tied to the primary monitor, so the pointer can cross onto the others; where it ends up depends on where it was and on the target's pointer acceleration. Larger values: `bad_args`. Dropped during an emergency stop like any movement. |
| `key_tap` | `modifiers` (u8), `usage` (u8) | Presses the modifiers and the key together, then releases both. `usage` 0 taps the modifiers alone. |
| `key_taps` | `taps`: array of `[modifiers, usage]`, at most 32 | `key_tap` for each entry, in order (for typing text). |
| `release_all` | | Releases every key and mouse button. |

The keyboard's report descriptor declares usages up to 0x91 (`KEYBOARD_MAX_USAGE`; the Japanese keys are
0x35, 0x88, 0x8A, 0x8B and 0x39), and a host ignores a usage its descriptor does not declare.

`modifiers` is the HID modifier byte: bit 0 left Ctrl, 1 left Shift, 2 left Alt, 3 left GUI
(Windows / Super), bits 4-7 the right-hand ones. `usage` is a *USB HID keyboard usage ID* (page
0x07), i.e. a physical key position, e.g. 0x04 is the key that is `A` on a US keyboard.

### Handshake

```json
{"id": 1, "cmd": "hello", "protocol": 1}
{"id": 1, "ok": true, "protocol": 1, "firmware": "0.1.0", "device": "m5stick-s3", "features": ["mouse_abs", "mouse_rel", "keyboard"], "stopped": false}
```

The host sends the protocol version it speaks. If the device speaks a different version it
answers `unsupported_protocol` (with its own `protocol` in the response) and the host gives
up. Version 1 is the first version; any incompatible change increments it. New optional
fields and new commands do not need a new version: the device answers `unknown_cmd` to a
command it lacks.

`stopped` says whether the emergency stop is engaged right now (see Events). It is an optional field of
the answer: a host that does not know it ignores it, and a device that predates it leaves it out, which
a host reads as "not said", not as "not stopped".

`features` lists what the device can do. Version 1 defines `mouse_abs`, `mouse_rel` (the relative mouse behind `mouse_move_rel`) and `keyboard`.

### Errors

`error.code` is one of:

| code | meaning |
| --- | --- |
| `bad_json` | The line is not a JSON object, or has no usable `id` and `cmd`. |
| `unknown_cmd` | The command is not known to this firmware. |
| `bad_args` | A field is missing, has the wrong type or is out of range. |
| `unsupported_protocol` | `hello` asked for a protocol version the device does not speak. |
| `line_too_long` | The line exceeded 512 bytes. |
| `not_ready` | A command other than `hello` or `ping` arrived before `hello`. |
| `stopped` | The emergency stop is engaged (see below); nothing is sent to the target. |

`message` is free text for humans.

## Events

Events have no `id`:

```json
{"event": "stop"}
{"event": "resume"}
```

- `stop`: the emergency stop was engaged on the device (KEY1, or opening the settings menu with both
  buttons held). The device has released everything and rejects every command except `hello` and
  `ping` with `stopped`.
- `resume`: the emergency stop was released (KEY2; leaving the settings menu does not resume).

The host refuses to send input while stopped, and unknown events are ignored.

The `stop` event is sent once, when the button is pressed, and the device keeps the emergency stop
across sessions. A host that connects to a device that is **already stopped** learns it from the `stopped`
field of the `hello` answer; the `stop` and `resume` events keep it current after that. `ping` is answered
during a stop, so it cannot tell.

Firmware that predates the `stopped` field cannot be asked. The host's `doctor` tool then sends a
`mouse_move_rel` of `0, 0`: the stop gate refuses it like any movement, and when the gate is open it sends
no report (the firmware's loop does not run for nothing to move).

## Safety behaviour

- When the serial port is closed or the host disappears, the device releases every key and
  button.
- If a key or button is held and no request arrives for **10 seconds**, the device releases
  everything.
- After `hello` (re)connects, the device starts from "nothing pressed".

## Sample messages

`docs/protocol-samples.ndjson` has request/response pairs, one per line:

```json
{"send": {"id": 1, "cmd": "ping"}, "expect": {"id": 1, "ok": true}}
```

`expect` lists the fields the response must contain and the values they must have; the
response may contain more (for example `firmware`, and the free-text `message`). Samples run in
order on one connection, starting with the `hello`, so the last one (a `hello` for an
unsupported version) is a handshake failure and must stay last.

The host tests replay the file against a simulated device, and the firmware tests can replay
the same file against the real parser, so both sides agree on the wire format.
