# window-locator-cosmic

The COSMIC counterpart of the GNOME Shell extension
[`window-locator`](../../gnome-shell-extension/window-locator@small-gear-lab.com): a resident program that tells the
programs you have allowed where a window is on the desktop, over the same D-Bus interface
(`com.small_gear_lab.WindowLocator1` on `com.small_gear_lab.WindowLocator`), so that `a11y-atspi` and the helpers
that ask the extension need no change to ask this one.

A Wayland client does not know where its window is, and the compositor is the one process that does. On GNOME that
process is the Shell, and the extension runs inside it. cosmic-comp tells a program that is not sandboxed what it
knows of every toplevel (`ext_foreign_toplevel_list_v1` and `zcosmic_toplevel_info_v1`), so here it is an ordinary
client of the compositor.

## What it needs

- cosmic-comp with **our patch** that adds the `pid` event to `zcosmic_toplevel_handle_v1` (protocol version 4;
  `packaging/cosmic/debian/cosmic-comp/patches/` of the small-gear-lab apt repository, cosmic-comp
  `1.12.0-1~smallgearlab2` or later). `protocol/cosmic-toplevel-info-unstable-v1.xml` is the file of that patch.
  Without it (version 3 or less) a window has no process (`pid` 0) and is found by its title alone; see
  "What is different" below.
- The Wayland display of the session, and a user session bus.

## Running it

```
cargo install --path crates/window-locator-cosmic
window-locator-cosmic                       # serves until the compositor goes away
window-locator-cosmic allow PATH [--any-build] [--list]
```

`systemd/window-locator-cosmic.service` is a user unit for it (`WantedBy=cosmic-session.target`). On a compositor
that is not COSMIC the program ends at once, and does not take the D-Bus name: on GNOME the extension has it.

## Who is allowed

Exactly as in the extension: `~/.config/hid-computer-use-mcp/window-locator.json` (the same file, `0600`):

```json
{"version":1,"allow":[{"exe":"/path/to/a11y-atspi","sha256":"<hex>"|null,"list":false}]}
```

An entry with a `sha256` allows exactly that build; `null` allows whatever file is at that path. `list` lets that
program also `List` every window with its title; it is off unless it is exactly `true`. A file that cannot be read
or understood allows nobody. The caller is told by the bus (the executable of the sender's process and the SHA-256
of that file).

`window-locator-cosmic allow PATH` writes the entry for you (`--any-build` for `sha256: null`, `--list` for the
listing); the extension's dialog has no counterpart here.

## What is different from the extension

This program is a translation of `extension.js` and `policy.js`: `src/policy.rs` is `policy.js` function for function
(and carries every case of `test-policy.js`), `src/service.rs` is `extension.js`'s `_handle`, `_identify`, `_hash`,
`_readConfig`, `_locate` and `_list`, and `src/wayland.rs` stands where Mutter's `list_all_windows()` was. What was
changed, and why:

| The extension | Here | Why |
|---|---|---|
| `RequestAccess` opens a modal dialog in the Shell and writes the answer into the configuration | answers `allowed` or `denied` at once, from the configuration alone; `ConsentPending` is never raised | A COSMIC program has no place to ask the person. `window-locator-cosmic allow` writes the entry instead |
| `RequestListAccess`: `allowed`, `allowed-without-list`, `denied`, `pending` | the same three, never `pending` | no dialog, so nothing waits |
| a window has the process Mutter gives (`get_pid()`) | the process from the compositor's `pid` event (0 if it does not say) | cosmic-comp gives it only with our patch |
| `pickWindow` | `pick_window` is the same; `pick_window_or_unattributed` is what the service calls: when the process has **no window of its own**, it looks at the windows without a process, by title (exact, or the title with " - suffix" added), and still says `ambiguous` rather than guess | an X11 window without `_NET_WM_PID` has no process; `Locate` has no size argument, so the title is all there is to go on |
| rectangle: the frame, or the client area when it does not reach beyond the frame (`_contentRect`) | the geometry cosmic-comp sends, as it is (the window the client draws, with its own decorations, without the shadow) | cosmic-comp has one geometry, which is the frame in the extension's terms |
| `client`: `wayland` or `x11` | always `wayland` | cosmic-comp does not say that a window is an Xwayland one |
| `id`: Mutter's window id | a number that this program gives each window and keeps for its life; the compositor's own `identifier` is in `identifier` (not in the extension's list) | the compositor's id is a string |
| `Locate`: `found`, `none`, `ambiguous` in `detail` | also `no-geometry` (found, but the compositor has not said where it is yet) | a window can be known before it is placed |
| the extension is part of the Shell and is on or off | the D-Bus name is taken only after the list of windows has been read | do not hold the name where there is nothing to answer with |

Not checked here: how cosmic-comp places a window that has no client-side decorations (a server-side-decorated
Xwayland window): whether its geometry includes the title bar. Anything that is measured on a real COSMIC session
goes into this table.

## Tests

`cargo test -p window-locator-cosmic`: the policy (every case of `test-policy.js`, and those of the windows without a
process), the bookkeeping of the toplevels (`wayland.rs`, with no compositor), and the answers of the service
(`service.rs`, with no bus). Against a real compositor it was tried with a nested cosmic-comp.
