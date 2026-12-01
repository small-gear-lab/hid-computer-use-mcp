// Window Locator: tells the programs you have allowed where a window is on the desktop.
//
// Wayland does not tell a client where its window is, GNOME Shell's own `Introspect.GetWindows` is closed to
// ordinary clients (only the two xdg-desktop-portal backends may ask), and the Shell is the one process that
// knows. An extension runs inside the Shell, so it can see every window; that is why it must be careful whom
// it tells. It answers only a program the person has allowed, identified by its executable and the SHA-256 of
// that file, and `Locate` answers only about a window the caller already names (its process and its title,
// which it knows from AT-SPI): an allowed program does not learn the titles of the windows it did not ask
// about. `List` does tell them (every window, with its title), so it is a separate permission of its own, per
// program, off unless the person ticked it for that program.
//
//   D-Bus name   com.small_gear_lab.WindowLocator   path /com/small_gear_lab/WindowLocator
//   interface    com.small_gear_lab.WindowLocator1
//     Ping() -> version                       anyone; says the extension is there
//     RequestAccess() -> state                 shows the allow dialog if the caller is not allowed yet
//     RequestListAccess() -> state             the same, with "also list the windows" ticked beforehand; for a
//                                              caller that is allowed without it, asks only about the listing
//     Locate(pid, title) -> found, x, y, width, height, detail     allowed callers only
//     List() -> json                           callers allowed to list only: [{id, pid, title, class, client,
//                                              x, y, width, height, focused, minimized}], logical pixels
//
// States: `allowed`, `allowed-without-list` (RequestListAccess, allowed but the box was not ticked), `denied`,
// `pending`.
//
// Positions are the Shell's own (logical pixels), of the window's client area: where the window's content
// starts, which is the origin of AT-SPI's window coordinates. The caller turns them into desktop pixels.
//
// The configuration is ~/.config/hid-computer-use-mcp/window-locator.json, written by this extension (0600):
//   {"version":1,"allow":[{"exe":"/path/a11y-atspi","sha256":"<hex>"|null,"list":false}]}
// The extension writes it: the person's answers in the dialogs are how entries get made and widened. A program
// can be allowed by hand there, for a machine nobody sits at. It is not a defence against code that runs as the
// same user and can write that file or the allowed program: it keeps unrelated programs from reading where
// windows are, which the Shell hides from them on purpose.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import St from 'gi://St';
import * as CheckBox from 'resource:///org/gnome/shell/ui/checkBox.js';
import * as ModalDialog from 'resource:///org/gnome/shell/ui/modalDialog.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

import {parseConfig, isAllowed, canList, withAllowed, withListAllowed, pickWindow, emptyConfig} from './policy.js';

const NAME = 'com.small_gear_lab.WindowLocator';
const PATH = '/com/small_gear_lab/WindowLocator';
const IFACE = 'com.small_gear_lab.WindowLocator1';
const ERROR = 'com.small_gear_lab.WindowLocator.Error';
const VERSION = '2';
const XML = `<node><interface name="${IFACE}">
  <method name="Ping"><arg type="s" direction="out" name="version"/></method>
  <method name="RequestAccess"><arg type="s" direction="out" name="state"/></method>
  <method name="RequestListAccess"><arg type="s" direction="out" name="state"/></method>
  <method name="List"><arg type="s" direction="out" name="windows"/></method>
  <method name="Locate">
    <arg type="u" direction="in" name="pid"/>
    <arg type="s" direction="in" name="title"/>
    <arg type="b" direction="out" name="found"/>
    <arg type="i" direction="out" name="x"/>
    <arg type="i" direction="out" name="y"/>
    <arg type="i" direction="out" name="width"/>
    <arg type="i" direction="out" name="height"/>
    <arg type="s" direction="out" name="detail"/>
  </method>
</interface></node>`;

const DIALOG_SECONDS = 60;
const DENIED_SECONDS = 600;     // after a "no" the same program is not asked again for this long
const CHUNK = 1 << 20;

Gio._promisify(Gio.DBusConnection.prototype, 'call', 'call_finish');
Gio._promisify(Gio.File.prototype, 'read_async', 'read_finish');
Gio._promisify(Gio.InputStream.prototype, 'read_bytes_async', 'read_bytes_finish');
Gio._promisify(Gio.File.prototype, 'query_info_async', 'query_info_finish');

export default class WindowLocator extends Extension {
    enable() {
        this._configPath = GLib.build_filenamev([GLib.get_user_config_dir(), 'hid-computer-use-mcp', 'window-locator.json']);
        this._hashes = new Map();      // exe -> {key, sha256}: the hash of a file, until the file changes
        this._denied = new Map();      // exe + hash -> the time of the "no"
        this._dialogs = new Map();     // exe + hash -> a dialog that is open for it
        this._alive = true;

        const info = Gio.DBusNodeInfo.new_for_xml(XML);
        this._ownerId = Gio.bus_own_name(Gio.BusType.SESSION, NAME, Gio.BusNameOwnerFlags.NONE,
            connection => {
                this._connection = connection;
                this._registration = connection.register_object(PATH, info.interfaces[0],
                    (conn, sender, path, iface, method, params, invocation) =>
                        this._handle(sender, method, params, invocation), null, null);
            }, null, null);
    }

    disable() {
        this._alive = false;
        for (const dialog of this._dialogs.values())
            dialog.close();
        this._dialogs.clear();
        if (this._connection && this._registration)
            this._connection.unregister_object(this._registration);
        this._registration = 0;
        if (this._ownerId)
            Gio.bus_unown_name(this._ownerId);
        this._ownerId = 0;
        this._connection = null;
    }

    // ---- the methods ----------------------------------------------------------------------------

    async _handle(sender, method, params, invocation) {
        try {
            if (method === 'Ping') {
                invocation.return_value(new GLib.Variant('(s)', [VERSION]));
                return;
            }
            const caller = await this._identify(sender);
            const config = this._readConfig();
            const allowed = isAllowed(config, caller);

            if (method === 'RequestAccess') {
                const state = allowed ? 'allowed' : await this._state(caller, true, 'new', false);
                invocation.return_value(new GLib.Variant('(s)', [state]));
                return;
            }
            if (method === 'RequestListAccess') {
                invocation.return_value(new GLib.Variant('(s)', [await this._requestList(caller, config)]));
                return;
            }
            if (method === 'Locate') {
                if (!allowed) {
                    const state = await this._state(caller, false, 'new', false);
                    this._refuse(invocation, caller, state, 'ask where windows are');
                    return;
                }
                const [pid, title] = params.deepUnpack();
                invocation.return_value(this._locate(pid, title));
                return;
            }
            if (method === 'List') {
                if (!canList(config, caller)) {
                    // a caller that is not allowed at all gets the whole dialog, with the box ticked (it asked for
                    // the listing); one that is allowed without the listing gets a question about the listing only
                    const state = await this._state(caller, false, allowed ? 'list' : 'new', true);
                    this._refuse(invocation, caller, state, 'list the windows');
                    return;
                }
                invocation.return_value(new GLib.Variant('(s)', [JSON.stringify(this._list())]));
                return;
            }
            invocation.return_dbus_error('org.freedesktop.DBus.Error.UnknownMethod', `no method ${method}`);
        } catch (e) {
            console.error(`window-locator: ${method} failed: ${e}`);
            invocation.return_dbus_error(`${ERROR}.Failed`, `${e.message ?? e}`);
        }
    }

    /** The answer to a caller that may not (yet): "pending" while a dialog waits for the person, else "no". */
    _refuse(invocation, caller, state, what) {
        invocation.return_dbus_error(state === 'pending' ? `${ERROR}.ConsentPending` : `${ERROR}.NotAllowed`,
            state === 'pending'
                ? 'waiting for the person to answer the dialog in the Shell; ask again afterwards'
                : `${caller.exe} is not allowed to ${what}`);
    }

    /** RequestListAccess: `allowed` only when the caller can list afterwards. */
    async _requestList(caller, config) {
        if (canList(config, caller))
            return 'allowed';
        const state = await this._state(caller, true, isAllowed(config, caller) ? 'list' : 'new', true);
        if (state !== 'allowed')
            return state;
        return canList(this._readConfig(), caller) ? 'allowed' : 'allowed-without-list';
    }

    /**
     * Every window a person would call a window, with what a program needs to find it: not the contents, and
     * not the panels, the desktop or the popups. Rectangles are the visible frame, in logical pixels.
     */
    _list() {
        const shown = [Meta.WindowType.NORMAL, Meta.WindowType.DIALOG, Meta.WindowType.MODAL_DIALOG];
        const focus = global.display.focus_window;
        return global.display.list_all_windows().filter(w => shown.includes(w.get_window_type())).map(w => {
            const frame = w.get_frame_rect();
            return {
                id: w.get_id(),
                pid: w.get_pid(),
                title: w.get_title() ?? '',
                class: w.get_wm_class() ?? '',
                client: w.get_client_type() === Meta.WindowClientType.X11 ? 'x11' : 'wayland',
                x: frame.x,
                y: frame.y,
                width: frame.width,
                height: frame.height,
                focused: w === focus,
                minimized: w.minimized,
            };
        });
    }

    _locate(pid, title) {
        const windows = global.display.list_all_windows().map(w => ({pid: w.get_pid(), title: w.get_title() ?? '', window: w}));
        const picked = pickWindow(windows, pid, title);
        if (picked.kind !== 'found')
            return new GLib.Variant('(biiiis)', [false, 0, 0, 0, 0, picked.kind]);
        const window = picked.window.window;
        const rect = this._contentRect(window);
        return new GLib.Variant('(biiiis)', [true, rect.x, rect.y, rect.width, rect.height, 'found']);
    }

    /**
     * The rectangle where the window's content starts: the origin of the toolkit's own (AT-SPI) window
     * coordinates. For a window the compositor draws the frame of, that is its client area, inside the frame.
     * For a window that draws its own frame (GTK) Mutter's client area is the whole buffer, shadow included, so
     * it reaches beyond the frame, and the window the toolkit describes is the frame itself (measured: a GTK 4
     * window had frame 240,126 800x500 and client 226,114 828x529; using the client rectangle put every
     * element 14 and 12 pixels too far up and left). Where there is no shadow the two are the same.
     */
    _contentRect(window) {
        const frame = window.get_frame_rect();
        const client = window.frame_rect_to_client_rect(frame);
        const reachesBeyondTheFrame = client.x < frame.x || client.y < frame.y;
        return reachesBeyondTheFrame ? frame : client;
    }

    // ---- who is asking ----------------------------------------------------------------------------

    /**
     * The caller's executable and the hash of that file, from what the bus says about the connection.
     * The process id can be reused by another process after the caller exits; the bus answers for a live
     * connection and the check is repeated after the hash, so the window for that is a few milliseconds.
     */
    async _identify(sender) {
        const reply = await this._connection.call('org.freedesktop.DBus', '/org/freedesktop/DBus',
            'org.freedesktop.DBus', 'GetConnectionCredentials', new GLib.Variant('(s)', [sender]),
            new GLib.VariantType('(a{sv})'), Gio.DBusCallFlags.NONE, 5000, null);
        const credentials = reply.recursiveUnpack()[0];
        const pid = credentials.ProcessID;
        if (credentials.UnixUserID !== this._uid())
            throw new Error('the caller runs as another user');
        const exe = GLib.file_read_link(`/proc/${pid}/exe`);
        const sha256 = await this._hash(exe);
        if (GLib.file_read_link(`/proc/${pid}/exe`) !== exe)
            throw new Error('the caller changed while it was being identified');
        return {pid, exe, sha256};
    }

    _uid() {
        // the owner of our own /proc entry is the user the Shell runs as
        const info = Gio.File.new_for_path('/proc/self').query_info('unix::uid', Gio.FileQueryInfoFlags.NONE, null);
        return info.get_attribute_uint32('unix::uid');
    }

    /** The SHA-256 of a file, read in chunks without holding the Shell up; kept until the file changes. */
    async _hash(path) {
        const file = Gio.File.new_for_path(path);
        const info = await file.query_info_async('standard::size,time::modified,time::modified-nsec',
            Gio.FileQueryInfoFlags.NONE, GLib.PRIORITY_DEFAULT, null);
        const key = `${info.get_size()}:${info.get_attribute_uint64('time::modified')}:${info.get_attribute_uint32('time::modified-nsec')}`;
        const known = this._hashes.get(path);
        if (known && known.key === key)
            return known.sha256;
        const checksum = new GLib.Checksum(GLib.ChecksumType.SHA256);
        const stream = await file.read_async(GLib.PRIORITY_DEFAULT, null);
        for (;;) {
            const bytes = await stream.read_bytes_async(CHUNK, GLib.PRIORITY_DEFAULT, null);
            if (bytes.get_size() === 0)
                break;
            checksum.update(bytes.get_data());
        }
        stream.close(null);
        const sha256 = checksum.get_string();
        this._hashes.set(path, {key, sha256});
        return sha256;
    }

    // ---- the allow dialog -------------------------------------------------------------------------

    /**
     * `allowed`, `denied` (the person said no a short while ago), or `pending` (a dialog is open, or has just
     * been opened). With `wait`, a dialog that is opened here is waited for, so `RequestAccess` answers with
     * what the person chose. `mode` is `new` (the caller is not allowed yet: the whole dialog, in which
     * `list` says whether the box that adds the listing starts ticked) or `list` (the caller is allowed and
     * asks to list the windows: a question about that alone). A "no" to one does not stop the other.
     */
    async _state(caller, wait, mode, list) {
        const key = `${mode}\n${caller.exe}\n${caller.sha256}`;
        const deniedAt = this._denied.get(key);
        if (deniedAt !== undefined && GLib.get_monotonic_time() / 1e6 - deniedAt < DENIED_SECONDS)
            return 'denied';
        const open = this._dialogs.get(key);
        if (open)
            return wait ? await open.answer : 'pending';
        const dialog = this._ask(caller, key, mode, list);
        return wait ? await dialog.answer : 'pending';
    }

    _ask(caller, key, mode, listTicked) {
        const dialog = new ModalDialog.ModalDialog({styleClass: 'prompt-dialog', destroyOnClose: true});
        let timeout = 0;
        let box = null;
        let finish;
        const answer = new Promise(resolve => {
            finish = choice => {
                if (timeout)
                    GLib.source_remove(timeout);
                timeout = 0;
                this._dialogs.delete(key);
                if (choice === 'build' || choice === 'path') {
                    this._writeConfig(withAllowed(this._readConfig(), caller, choice === 'build', box.checked));
                    resolve('allowed');
                } else if (choice === 'list') {
                    this._writeConfig(withListAllowed(this._readConfig(), caller));
                    resolve('allowed');
                } else {
                    this._denied.set(key, GLib.get_monotonic_time() / 1e6);
                    resolve('denied');
                }
                dialog.close();
            };
        });
        dialog.answer = answer;
        const who = `${caller.exe}\nSHA-256 ${caller.sha256.slice(0, 16)}…`;
        if (mode === 'list') {
            const label = new St.Label({
                text: 'This program is allowed to ask where a window is. Now it asks for the list of ALL windows, ' +
                    'with their titles (the documents, pages and chats you have open) and where they are.\n\n' +
                    `${who}\n\nAllow it to list the windows?`,
                style: 'max-width: 36em;',
            });
            label.clutter_text.line_wrap = true;
            dialog.contentLayout.add_child(label);
            dialog.setButtons([
                {label: 'Deny', action: () => finish('deny'), key: Clutter.KEY_Escape},
                {label: 'Allow list', action: () => finish('list')},
            ]);
        } else {
            const label = new St.Label({
                text: 'Allow this program to read where windows are on the desktop?\n\n' +
                    `${who}\n\n` +
                    'It is told the position of a window it already knows (by process and title). It is not shown ' +
                    'the contents of any window. Only with the box below ticked is it also given the list of all ' +
                    'windows, with their titles.\n\n' +
                    'Allow path: this file, whatever build it is later replaced with.\n' +
                    'Allow build: only this exact build (checked by SHA-256).',
                style: 'max-width: 36em;',
            });
            label.clutter_text.line_wrap = true;
            dialog.contentLayout.add_child(label);
            box = new CheckBox.CheckBox('Also let it list all windows, with their titles');
            box.checked = listTicked === true;
            dialog.contentLayout.add_child(box);
            dialog.setButtons([
                {label: 'Deny', action: () => finish('deny'), key: Clutter.KEY_Escape},
                {label: 'Allow path', action: () => finish('path')},
                {label: 'Allow build', action: () => finish('build'), default: true},
            ]);
        }
        timeout = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, DIALOG_SECONDS, () => {
            timeout = 0;
            finish('deny');
            return GLib.SOURCE_REMOVE;
        });
        this._dialogs.set(key, dialog);
        dialog.open();
        return dialog;
    }

    // ---- the configuration ------------------------------------------------------------------------

    _readConfig() {
        try {
            const [ok, bytes] = GLib.file_get_contents(this._configPath);
            return ok ? parseConfig(new TextDecoder().decode(bytes)) : emptyConfig();
        } catch (_e) {
            return emptyConfig();
        }
    }

    _writeConfig(config) {
        GLib.mkdir_with_parents(GLib.path_get_dirname(this._configPath), 0o700);
        GLib.file_set_contents(this._configPath, JSON.stringify(config, null, 2));
        GLib.chmod(this._configPath, 0o600);
    }
}
