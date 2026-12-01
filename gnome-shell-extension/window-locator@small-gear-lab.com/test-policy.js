// Run with: gjs -m test-policy.js   (no Shell needed)
import {emptyConfig, parseConfig, isAllowed, canList, withAllowed, withListAllowed, pickWindow} from './policy.js';

let failures = 0;
function check(name, ok) {
    print(`${ok ? 'ok  ' : 'FAIL'} ${name}`);
    if (!ok)
        failures++;
}

const A = 'a'.repeat(64);
const B = 'b'.repeat(64);
const helper = {exe: '/home/u/a11y-atspi', sha256: A};

// --- parsing: a damaged file never allows more
check('empty text is the empty configuration', JSON.stringify(parseConfig('')) === JSON.stringify(emptyConfig()));
check('not JSON is empty', parseConfig('{{{').allow.length === 0);
check('wrong version is empty', parseConfig('{"version":2,"allow":[{"exe":"/x","sha256":null}]}').allow.length === 0);
check('allow that is not a list is empty', parseConfig('{"version":1,"allow":"all"}').allow.length === 0);
const parsed = parseConfig(JSON.stringify({version: 1, allow: [
    {exe: '/ok', sha256: A}, {exe: '/path-only', sha256: null, list: true},
    {exe: 'relative', sha256: A}, {exe: '/short', sha256: 'abc'}, {exe: 5, sha256: A}, null,
]}));
check('only well-formed entries are kept', parsed.allow.length === 2);
check('list is off when the entry does not say', parsed.allow[0].list === false);
check('list is read', parsed.allow[1].list === true);
check('list must be exactly true', parseConfig('{"version":1,"allow":[{"exe":"/x","sha256":null,"list":"yes"}]}').allow[0].list === false);
const legacy = parseConfig('{"version":1,"list_enabled":true,"allow":[{"exe":"/x","sha256":null}]}');
check('the old global list_enabled is not carried over to the entries', legacy.allow[0].list === false && !('list_enabled' in legacy));

// --- who is allowed
const pinned = withAllowed(emptyConfig(), helper, true);
check('an allowed build is allowed', isAllowed(pinned, helper));
check('a rebuilt file at the same path is not', !isAllowed(pinned, {...helper, sha256: B}));
check('another path is not', !isAllowed(pinned, {exe: '/home/u/other', sha256: A}));
check('nobody is allowed by default', !isAllowed(emptyConfig(), helper));
const pathOnly = withAllowed(emptyConfig(), helper, false);
check('a path-only entry allows any build at that path', isAllowed(pathOnly, {...helper, sha256: B}));
check('but not another path', !isAllowed(pathOnly, {exe: '/tmp/a11y-atspi', sha256: A}));
check('an executable deleted from disk is not allowed', !isAllowed(pathOnly, {exe: '/home/u/a11y-atspi (deleted)', sha256: A}));
check('no caller is not allowed', !isAllowed(pinned, null) && !isAllowed(pinned, {}));
check('allowing again replaces the entry', withAllowed(pinned, {...helper, sha256: B}, true).allow.length === 1);
check('allowing keeps the other entries', withAllowed(pinned, {exe: '/x/y', sha256: B}, true).allow.length === 2);

// --- who may list the windows
const listing = withAllowed(emptyConfig(), helper, true, true);
check('an entry made with the listing ticked can list', canList(listing, helper));
check('an entry made without it cannot', !canList(pinned, helper));
check('allowed does not mean list', isAllowed(pinned, helper) && !canList(pinned, helper));
check('a file that does not match the hash cannot list', !canList(listing, {...helper, sha256: B}));
check('nobody can list by default', !canList(emptyConfig(), helper) && !canList(listing, null));
check('an executable deleted from disk cannot list', !canList(withAllowed(emptyConfig(), {exe: '/x/y', sha256: A}, false, true), {exe: '/x/y (deleted)', sha256: A}));
const upgraded = withListAllowed(pinned, helper);
check('allowing the listing later turns it on for that entry', canList(upgraded, helper));
check('and keeps the hash', !isAllowed(upgraded, {...helper, sha256: B}));
check('and leaves the other entries as they were', !canList(withListAllowed(withAllowed(pinned, {exe: '/x/y', sha256: B}, true), {exe: '/x/y', sha256: B}), helper));
check('the listing is never a way in for a caller that is not allowed', JSON.stringify(withListAllowed(pinned, {exe: '/x/y', sha256: B})) === JSON.stringify(pinned));
check('allowing again without the box ticked takes the listing away', !canList(withAllowed(listing, helper, true), helper));

// --- which window
const w = (pid, title) => ({pid, title});
const windows = [w(10, 'one'), w(20, 'only'), w(30, 'same'), w(30, 'same'), w(40, 'x'), w(40, 'y')];
check('a process with one window: that window', pickWindow(windows, 20, 'whatever').window.title === 'only');
check('several windows: the title decides', pickWindow(windows, 40, 'y').window.title === 'y');
check('two with the same title is ambiguous', pickWindow(windows, 30, 'same').kind === 'ambiguous');
check('a title that matches none is ambiguous', pickWindow(windows, 40, 'zzz').kind === 'ambiguous');
check('a process with no window is none', pickWindow(windows, 99, 'one').kind === 'none');
check('the pid decides before the title', pickWindow(windows, 10, 'only').window.title === 'one');

print(failures === 0 ? '\nall passed' : `\n${failures} failed`);
imports.system.exit(failures === 0 ? 0 : 1);
