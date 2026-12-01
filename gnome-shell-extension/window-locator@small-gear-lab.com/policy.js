// The decisions of the Window Locator, with no Shell and no D-Bus in them, so that they can be tested with
// plain `gjs` (see test-policy.js): who is allowed to ask, what each one may ask, and which window is the one
// that was asked about.

export const CONFIG_VERSION = 1;

export function emptyConfig() {
    return {version: CONFIG_VERSION, allow: []};
}

const HEX64 = /^[0-9a-f]{64}$/;

function validEntry(e) {
    return e !== null && typeof e === 'object' &&
        typeof e.exe === 'string' && e.exe.startsWith('/') &&
        (e.sha256 === null || (typeof e.sha256 === 'string' && HEX64.test(e.sha256)));
}

/**
 * The configuration file's text as a configuration. Anything that is not understood is an empty
 * configuration (nobody allowed): a damaged file must never allow more.
 *
 * Each entry says who (`exe`, and `sha256` of the file or null for any file at that path) and whether that
 * program may also list every window with its title (`list`, which is off unless it is exactly `true`). The
 * `list_enabled` switch that older files carry is not read: a listing that was on for everybody is not carried
 * over to the entries; each program is asked about again.
 */
export function parseConfig(text) {
    let raw;
    try {
        raw = JSON.parse(text);
    } catch (_e) {
        return emptyConfig();
    }
    if (raw === null || typeof raw !== 'object' || raw.version !== CONFIG_VERSION || !Array.isArray(raw.allow))
        return emptyConfig();
    return {
        version: CONFIG_VERSION,
        allow: raw.allow.filter(validEntry).map(e => ({exe: e.exe, sha256: e.sha256, list: e.list === true})),
    };
}

function entryOf(config, caller) {
    if (!caller || typeof caller.exe !== 'string' || caller.exe.endsWith(' (deleted)'))
        return undefined;
    return config.allow.find(e => e.exe === caller.exe && (e.sha256 === null || e.sha256 === caller.sha256));
}

/**
 * Whether the caller (its executable, and the SHA-256 of that file) is allowed. An entry with a hash allows
 * exactly that file; an entry with `sha256: null` allows whatever file is at that path (the weaker choice:
 * rebuilding the program does not ask again, replacing it does not either).
 * A caller whose executable is gone from disk (`/proc/<pid>/exe` says "(deleted)") is not allowed.
 */
export function isAllowed(config, caller) {
    return entryOf(config, caller) !== undefined;
}

/** Whether the caller is allowed and its entry also lets it list every window. */
export function canList(config, caller) {
    const entry = entryOf(config, caller);
    return entry !== undefined && entry.list === true;
}

/** The configuration with the caller allowed (replacing an earlier entry for the same executable). */
export function withAllowed(config, caller, pinHash, list = false) {
    const allow = config.allow.filter(e => e.exe !== caller.exe);
    allow.push({exe: caller.exe, sha256: pinHash ? caller.sha256 : null, list: list === true});
    return {...config, allow};
}

/**
 * The configuration with the listing allowed for a caller that is already allowed. A caller that is not
 * allowed gets nothing from this: the listing is never a way in.
 */
export function withListAllowed(config, caller) {
    const entry = entryOf(config, caller);
    if (entry === undefined)
        return config;
    return {...config, allow: config.allow.map(e => (e === entry ? {...e, list: true} : e))};
}

/**
 * Whether the name AT-SPI gives a window is that window's title with something added after " - ": Chrome adds
 * the profile name ("Chatwork - Google Chrome" is "Chatwork - Google Chrome - Marie" in AT-SPI). A title that
 * is empty is not a prefix of anything.
 */
export function titleWithSuffix(windowTitle, atspiTitle) {
    return typeof windowTitle === 'string' && windowTitle !== '' && typeof atspiTitle === 'string' &&
        atspiTitle.startsWith(`${windowTitle} - `);
}

/**
 * Which of `windows` ({pid, title, ...}) is the one the caller means. The caller knows a process and a title
 * (from AT-SPI). One window of that process is it; several are told apart by the title, and only when the
 * title picks out exactly one: the same title, or else the one that the AT-SPI name is the title plus
 * " - suffix" of (the profile name Chrome adds). Anything else is "ambiguous" (the process has windows, none can
 * be chosen) or "none" (it has none): never a guess.
 */
export function pickWindow(windows, pid, title) {
    const ofProcess = windows.filter(w => w.pid === pid);
    if (ofProcess.length === 0)
        return {kind: 'none'};
    if (ofProcess.length === 1)
        return {kind: 'found', window: ofProcess[0]};
    const titled = ofProcess.filter(w => w.title === title);
    if (titled.length === 1)
        return {kind: 'found', window: titled[0]};
    if (titled.length === 0) {
        const withSuffix = ofProcess.filter(w => titleWithSuffix(w.title, title));
        if (withSuffix.length === 1)
            return {kind: 'found', window: withSuffix[0]};
    }
    return {kind: 'ambiguous'};
}
