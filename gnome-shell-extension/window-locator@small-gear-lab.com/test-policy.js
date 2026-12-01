// Run with: gjs -m test-policy.js   (no Shell needed)
import {emptyConfig, parseConfig, isAllowed, withAllowed, pickWindow} from './policy.js';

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
const parsed = parseConfig(JSON.stringify({version: 1, list_enabled: true, allow: [
    {exe: '/ok', sha256: A}, {exe: '/path-only', sha256: null},
    {exe: 'relative', sha256: A}, {exe: '/short', sha256: 'abc'}, {exe: 5, sha256: A}, null,
]}));
check('only well-formed entries are kept', parsed.allow.length === 2);
check('list_enabled is read', parsed.list_enabled === true);
check('list_enabled defaults to off', parseConfig('{"version":1,"allow":[]}').list_enabled === false);
check('list_enabled must be exactly true', parseConfig('{"version":1,"allow":[],"list_enabled":"yes"}').list_enabled === false);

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
