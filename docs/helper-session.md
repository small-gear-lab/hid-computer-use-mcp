# Resident helper protocol

For desktops where a permission is asked **once per session** (the GNOME portals: RemoteDesktop
for input, Screenshot or ScreenCast for capture), a helper that is started per operation would show the dialog
every time. The `session` backends instead start the helper once and keep it. Design background:
issues #16 (capture), #29 (input) and #67 (capture from a ScreenCast stream).

```toml
[profiles.gnome.capture]
backend = "session"
command = ["capture-portal"]       # or ["capture-portal", "--screencast"]: docs/setup.md, issue #67

[profiles.gnome.input]
backend = "session"
command = ["input-portal"]
timeout_secs = 10          # per request (default 10)
start_timeout_secs = 120   # starting the helper and its first answer (default 120)
```

## Behaviour of the server side (`helper-session`)

- The helper is started on first use and kept. `stderr` of the helper goes to the server's stderr
  (a helper says there what the person has to approve). With one server shared by several clients (`--serve`,
  docs/setup.md section 8) that is one helper for all of them, so its permission dialog and its single-use token are
  touched once.
- **A request that failed is never repeated.** If the helper dies, closes its output, sends
  garbage or does not answer in time, the request fails, the helper is killed, and the **next**
  request starts a new one. A click must not happen twice.
- A refusal the helper reports (`ok:false`) is an ordinary error; the helper stays.
- A `hello` the helper **refuses** (a permission dialog that was declined, say) ends that helper, and the reason is
  kept: for the next 30 s (`START_RETRY_AFTER`) every request fails with that reason and the helper is not started
  again, so a model that keeps trying does not open the dialog at every call. After that it is started again.
- `capabilities()` of the input backend is what the helper said in `hello`. While the helper cannot
  be started it claims to reach **no** monitor, so every operation is refused instead of being sent
  somewhere unknown.
- Requests are handled one at a time.

## Wire format

One JSON object per line, both ways. `id` is chosen by the server; an answer carries the same `id`.

| `op` | extra fields | answer |
| --- | --- | --- |
| `hello` | `protocol` (1) | `protocol`; input helpers also `capabilities` (the `Capabilities` of `computer-use-core`) |
| `move` | `x`, `y` (physical virtual-desktop pixels) | |
| `click` | `button` (`left`/`right`/`middle`), `count` | |
| `button` | `button`, `pressed` | |
| `scroll` | `dx`, `dy` (wheel notches) | |
| `key` | `combo` (`ctrl+shift+t`) | |
| `type` | `text` | |
| `monitors` | | `monitors`: array of `{index, name, rect, scale_factor, primary}` |
| `capture` | `monitor` | `png_len`; then exactly that many raw bytes and a newline |

`hello` comes first; anything before it is refused. It may take as long as a person needs to approve
a dialog (`start_timeout_secs`).

Success: `{"id":3,"ok":true}`. Failure: `{"id":3,"ok":false,"error":{"code":"blocked","message":"..."}}`
with `code` one of `invalid_argument`, `blocked`, `unsupported`, or anything else for a backend failure.

`capture` answers with a PNG of the monitor at its **own physical size**, whatever the scale. `capture-portal` gets it
from the Screenshot portal (the whole desktop, cropped) or, with `--screencast`, from the latest frame of a resident
ScreenCast stream when it has one of that size (and from the Screenshot portal otherwise).

A line is at most 1 MiB, a PNG at most 256 MiB. Positions are the project's usual physical pixels;
converting to a compositor's logical pixels is the helper's job (and belongs in `core`, tested for
fractional scales).

## Writing a helper

```rust
use helper_session::{serve, Handler};

struct Mine;
impl Handler for Mine {
    // implement what the helper can do; the rest refuses as `unsupported`
}

fn main() -> std::io::Result<()> {
    serve(std::io::stdin().lock(), std::io::stdout().lock(), &mut Mine)
}
```
