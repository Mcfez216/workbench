'use strict';
// The Rust backend against the Node one: the same questions to both, and the
// answers have to be the same. Only what has moved to Rust needs to be here
// (npm run rust test runs this; the usual tests then run against Rust too).

const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');

const HOME = fs.mkdtempSync(path.join(os.tmpdir(), 'mhde-parity-'));
Object.assign(process.env, { HOME, USERPROFILE: HOME, CPW_NO_BUNDLED_VAULTS: '1', MHDE_BACKEND: 'rust' });
delete process.env.XDG_CONFIG_HOME;
delete process.env.XDG_DATA_HOME;

const VAULTS = path.join(__dirname, '..', 'vaults');
// so that the same commit gets the same number twice
Object.assign(process.env, { GIT_CONFIG_NOSYSTEM: '1', GIT_AUTHOR_DATE: '2026-12-01T10:00:00Z', GIT_COMMITTER_DATE: '2026-12-01T10:00:00Z', USER: 'someone', GIT_AUTHOR_NAME: 'T', GIT_COMMITTER_NAME: 'T', GIT_AUTHOR_EMAIL: 't@example.org', GIT_COMMITTER_EMAIL: 't@example.org' });

const { connect } = require('./client');
const node = require('../server/index');
const rust = require('../server/launch');

// Two folders with the same things in them, one for each backend
const SETTINGS = path.join(HOME, '.config', 'cpp-path-workbench', 'config.json');
function world(name) {
  const w = path.join(HOME, name);
  const put = (f, text, mode) => { const p = path.join(w, f); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, text); if (mode) fs.chmodSync(p, mode); };
  for (const f of ['b.c', 'B.c', 'a.c', 'A.c', '_x', 'file10', 'file9', 'été.txt', 'eta.txt', 'zoé', 'with space.txt', "it's", '-dash', '.hidden', '#x', 'ab-c', 'abd', 'ab c', 'Привет.md', '日本.txt', '.clangd']) put(`names/${f}`, 'x\n');
  fs.mkdirSync(path.join(w, 'names', 'Zdir'));
  fs.symlinkSync('Zdir', path.join(w, 'names', 'link-dir'));
  fs.symlinkSync('nowhere', path.join(w, 'names', 'link-broken'));
  put('code/main.c', 'int needle;\n\n  char *s = "Needle: 12:34:";\n');
  put('code/dos.c', 'first\r\nint needle;\r\n');
  put('code/run.sh', '#!/bin/sh\n', 0o755);
  put('code/a/b/deep.c', `needle ${'é'.repeat(400)}\n`);
  for (const d of ['build', 'target', 'node_modules', '.git']) put(`code/${d}/made.c`, 'needle\n');
  put('bin', Buffer.from([1, 0, 2]));
  put('latin1.txt', Buffer.from([0x63, 0x61, 0x66, 0xe9, 0x0a, 0xe2, 0x82, 0x0a]));
  put('bom.txt', '\ufeffhi\n');
  put('empty', '');
  put('big', Buffer.alloc(8 * 1024 * 1024 + 1, 'a'));
  put('stale', 'x', 0o640);
  // notes: a vault with the odd things in it, next to the course vaults
  put('notes/Start Here.md', '---\ntags: [One, "two"]\nphase: 3\n---\n# Start\nSee [[Pointers|this]], [[Phase 1/1.10 Ten#part]], [[Nowhere]] and `[[code]]`. #three/ (#Четыре)\n```cpp\n[[nodiscard]] #no\n```\n- [ ] first\n> - [x] second\n```\n- [ ] not a box\n```\n1. [ ] third\n');
  put('notes/Phase 1/1.10 Ten.md', '> [!question]- Why ten?\n> Because.\n>\n> [[Start Here]]\n\n> [!abstract] Why this matters\n> It does.\n');
  put('notes/Phase 1/1.9 Nine.md', '---\ntags:\n  - a\n  - \'#b\'\n---\n[[../Start Here]] [[Phase 1/1.10 Ten.md]] [[1.9 Nine]]\r\n~~~\nnever closed\n');
  put('notes/Phase 2/Phase Gates.md', '## Gate 1\n> [!question] One?\n> 1\n## Gate 2\n> [!question] Two?\n');
  put('notes/Pointers.md', 'tags: x\n[[Start Here\\|table]]\n');
  put('notes/Cheat Sheet Test.md', '## Which\n| Need | Use | |\n|---|:--|\n| a \\| b | c | d |\n| | no |\n\n| | X |\n|--|--|\n| y | z |\n');
  put('notes/Parked/Old.md', '> [!question] no?\n> no\n');
  put('notes/Templates/Note Template.md', '---\ntags: [note]\n---\nMade {{date}} for {{ title }}: $& $1\n');
  put('notes/_code/a/x.c', 'int x;\n'); put('notes/.obsidian/x.md', 'no');
  put('lsp/top/CMakeLists.txt', ''); put('lsp/top/sub/CMakeLists.txt', ''); put('lsp/top/sub/a.c', ''); put('lsp/top/build/CMakeCache.txt', `CMAKE_HOME_DIRECTORY:INTERNAL=${w}/lsp/top\n`); put('lsp/top/build/_deps/x/x.c', '');
  put('lsp/flags/compile_flags.txt', ''); put('lsp/flags/deep/er/a.cpp', ''); put('lsp/crate/Cargo.toml', ''); put('lsp/crate/src/main.rs', ''); put('lsp/alone.rs', '');
  put('fake-lsp.js', `let b = ''; process.stdin.on('data', (d) => { b += d; const m = b.match(/Content-Length: (\\d+)\\r\\n\\r\\n([^]*)/); if (!m || Buffer.byteLength(m[2]) < +m[1]) return; b = ''; if (m[2] === 'stop') process.exit(3); const r = 'é→ ' + m[2]; process.stdout.write('Content-Type: x\\r\\nContent-Length: ' + Buffer.byteLength(r) + '\\r\\n\\r\\n' + r + 'Content-Length: 2\\r\\n\\r\\n{}'); });`);
  put('repo/a b.txt', 'one\ntwo\nthree\n'); put('repo/gone.txt', 'x\ny\nz\n'); put('repo/dir/é.txt', 'é\n');
  return w;
}

const questions = (w) => [
  ['files.list', { dir: `${w}/names` }], ['files.list', { dir: `${w}/names`, hidden: true }],
  ['files.list', { dir: `${w}/names/../code/.` }], ['files.list', { dir: `${w}/none` }], ['files.list', { dir: 'code' }],
  ['files.list', { dir: `~/${path.basename(w)}/code` }],
  ...['code/main.c', 'code/dos.c', 'latin1.txt', 'bom.txt', 'empty', 'bin', 'big', 'none'].map((f) => ['files.read', { file: `${w}/${f}` }]),
  ...['code', 'code/main.c', 'none'].map((f) => ['files.stat', { file: `${w}/${f}` }]),
  ['files.write', { file: `${w}/new/dir/f.txt`, text: 'héllo 😀\r\n' }],
  ['files.read', { file: `${w}/new/dir/f.txt` }],
  ['files.write', { file: `${w}/half.txt`, text: 'half \ud83d of one, \\ud83d' }],
  ['files.read', { file: `${w}/half.txt` }],
  ['files.write', { file: `${w}/code/run.sh`, text: '#!/bin/sh\necho\n' }],
  ['files.write', { file: `${w}/stale`, text: 'y', expectMtime: 12345 }],
  ['files.write', { file: `${w}/not-there-yet`, text: 'y', expectMtime: 12345 }],
  ['files.create', { file: `${w}/made/x.c` }], ['files.create', { file: `${w}/made/x.c` }], ['files.create', { dir: `${w}/made/d/e` }],
  ['files.rename', { from: `${w}/made/x.c`, to: `${w}/made/y.c` }], ['files.rename', { from: `${w}/made/y.c`, to: `${w}/empty` }], ['files.rename', { from: `${w}/none`, to: `${w}/none2` }],
  ['files.index', { root: w }], ['files.index', { root: w, limit: 3 }], ['files.index', { root: `${w}/none` }],
  ...['needle', 'Needle', '12:34:', 'no such text', '--help'].map((query) => ['files.grep', { root: `${w}/code`, query }]),
  ['files.copyDir', { from: `${w}/code`, to: `${w}/copy` }], ['files.copyDir', { from: `${w}/code`, to: `${w}/copy` }],
  ['files.copyDir', { from: `${w}/code`, to: `${w}/code/in` }], ['files.copyDir', { from: `${w}/none`, to: `${w}/x` }],
  ['files.index', { root: `${w}/copy` }], ['files.list', { dir: w, hidden: true }],
  ['state.get', { key: 'nothing' }], ['state.get', { key: 'nothing', fallback: { a: [1] } }],
  ['state.set', { key: 'k', value: { z: 1.5, a: ['😀', null, '\ud83d'] } }], ['state.get', { key: 'k' }],
  ['state.set', { key: 'n', value: null }], ['state.get', { key: 'n', fallback: 1 }],
  ['no.such', {}], ['files.nope', {}],
  // settings: what's saved is merged and tidied
  ['config.get', {}], ['config.save', { fontSize: 20, build: { jobs: 2 }, unknown: { a: 1 }, vault: `${w}/notes/`, folders: ['', ` ${w}/code `], language: 'cobol' }], ['config.get', {}],
  ['config.save', { vaults: [` ${w}/notes`, `${w}/notes/`, { path: '' }, { path: `${w}/no-such`, name: 'Missing' }, ...fs.readdirSync(VAULTS).map((n) => ({ path: path.join(VAULTS, n), name: n }))], workspace: `${w}/code`, folders: [`${w}/copy`] }],
  // the course vaults too: a few hundred real notes
  ['guides.list', {}], ['guides.cards', {}], ['guides.graph', {}], ['guides.graph', { vault: `${w}/notes` }], ['guides.tags', {}], ['guides.tags', { vault: `${w}/notes` }],
  ...['Start Here', 'phase 1/1.10 ten', 'POINTERS.md', 'nothing'].flatMap((name) => [['guides.read', { name }], ['guides.read', { name, vault: path.join(VAULTS, 'C-Path') }]]),
  ['guides.read', { file: `${w}/notes/Pointers.md` }], ['guides.read', { file: `${w}/bin` }], ['guides.read', { file: `${w}/notes/../stale` }], ['guides.read', { file: `${w}/notes/none.md` }],
  ['guides.search', { query: 'POINTER' }], ['guides.search', { query: 'start', limit: 3 }], ['guides.search', { query: 'e', vault: `${w}/notes` }],
  ...['_code/main.c', 'a/x.c', 'nowhere.c', '../stale'].flatMap((rel) => [['guides.codePath', { rel }], ['guides.codePath', { rel, vault: `${w}/notes` }]]),
  ['guides.backlinks', { file: `${w}/notes/Start Here.md` }], ['guides.backlinks', { file: `${w}/notes/Phase 1/1.10 Ten.md` }], ['guides.backlinks', { file: `${w}/bin` }],
  ['guides.create', { vault: `${w}/notes`, name: 'New: one?', folder: 'In/ here' }], ['guides.create', { vault: `${w}/notes`, name: 'New one', folder: 'In/here' }], ['guides.create', { vault: `${w}/notes`, name: '../out' }],
  ['guides.create', { vault: `${w}/notes`, name: 'Blank', template: false }], ['guides.create', { name: 'Text', text: '---\na: 1\n---\nbody' }], ['guides.create', { name: 'Titled', text: '# Mine\n' }], ['guides.create', { name: 'T2', template: 'nope' }],
  ['guides.daily', { vault: `${w}/notes` }], ['guides.daily', { vault: `${w}/notes` }],
  ...[[0, true], [1, false], [2, true, 'third'], [2, true, 'no'], [3, true]].map(([index, done, expectText]) => ['guides.toggleTask', { file: `${w}/notes/Start Here.md`, index, done, expectText }]),
  ['files.index', { root: `${w}/notes` }], ...['Start Here', 'New one', 'Blank', 'Text', 'Titled', 'T2'].map((name) => ['guides.read', { name }]), ['guides.list', {}],
  ...['top/sub/a.c', 'top/build/_deps/x/x.c', 'flags/deep/er/a.cpp', 'crate/src/main.rs', 'alone.rs'].map((f) => ['lsp.root', { file: `${w}/lsp/${f}` }]),
  // git
  ['git.root', { cwd: `${w}/repo` }], ['git.status', { cwd: `${w}/repo` }], ['git.checkpoints', { cwd: `${w}/repo` }], ['git.checkpoint', { cwd: `${w}/repo` }], ['git.checkpoint', { cwd: `${w}/repo`, init: true, status: 'green' }], ['git.checkpoint', { cwd: `${w}/repo` }],
  ['files.write', { file: `${w}/repo/a b.txt`, text: 'one\n2\nthree\nfour\n' }], ['files.rename', { from: `${w}/repo/gone.txt`, to: `${w}/repo/new name.txt` }],
  ['git.status', { cwd: `${w}/repo` }], ['git.diff', { cwd: `${w}/repo` }], ['git.diff', { cwd: `${w}/repo`, file: 'a b.txt', context: 0 }], ['git.diff', { cwd: `${w}/repo`, file: 'new name.txt' }], ['git.diff', { cwd: `${w}/repo`, file: 'dir/é.txt' }],
  ['git.applyHunk', { cwd: `${w}/repo`, patch: '--- a/a b.txt\n+++ b/a b.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n' }], ['git.status', { cwd: `${w}/repo` }], ['git.diff', { cwd: `${w}/repo`, staged: true }],
  ['git.applyHunk', { cwd: `${w}/repo`, reverse: true, patch: '--- a/a b.txt\n+++ b/a b.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n' }], ['git.applyHunk', { cwd: `${w}/repo`, patch: 'nonsense' }],
  ['git.stage', { cwd: `${w}/repo`, paths: ['new name.txt', 'gone.txt', 'a b.txt'] }], ['git.status', { cwd: `${w}/repo` }], ['git.unstage', { cwd: `${w}/repo`, paths: ['a b.txt'] }], ['git.commit', { cwd: `${w}/repo`, message: ' ' }],
  ['git.commit', { cwd: `${w}/repo`, message: 'A rename\n\nand why' }], ['git.commit', { cwd: `${w}/repo`, message: 'again', signoff: false }], ['git.commit', { cwd: `${w}/repo`, message: 'A better name', amend: true, signoff: false }],
  ['git.discard', { cwd: `${w}/repo`, paths: ['a b.txt'] }], ['git.discard', { cwd: `${w}/repo`, paths: ['none'] }], ['git.log', { cwd: `${w}/repo` }], ['git.log', { cwd: `${w}/repo`, limit: 1, file: 'new name.txt' }], ['git.diff', { cwd: `${w}/repo`, commit: 'HEAD' }],
  ['git.switch', { cwd: `${w}/repo`, name: 'side', create: true }], ['git.switch', { cwd: `${w}/repo`, name: 'none' }], ['git.branches', { cwd: `${w}/repo` }], ['git.formatPatch', { cwd: `${w}/repo`, version: 2, cover: true }],
  ['git.am', { cwd: `${w}/repo`, mbox: 'not a patch' }], ['git.am', { cwd: `${w}/repo`, mbox: 'From: T <t@example.org>\nSubject: [PATCH] By mail\nDate: Tue, 1 Dec 2026 10:00:00 +0000\n\nWhy.\n---\ndiff --git a/a b.txt b/a b.txt\n--- a/a b.txt\n+++ b/a b.txt\n@@ -1,3 +1,3 @@\n-one\n+1\n two\n three\n' }],
  ['git.log', { cwd: `${w}/repo` }], ['git.checkpoints', { cwd: `${w}/repo`, limit: 3 }], ['git.goBack', { cwd: `${w}/repo`, hash: 'HEAD' }], ['git.goBack', { cwd: `${w}/repo`, hash: null, OLDEST: 1 }], ['files.read', { file: `${w}/repo/a b.txt` }], ['files.stat', { file: `${w}/repo/gone.txt` }], ['git.checkpoints', { cwd: `${w}/repo` }],
  ['git.log', { cwd: w }], ['git.init', { cwd: `${w}/made` }], ['git.checkpoints', { cwd: `${w}/made` }],
  ['music.windows', {}],
  ['app.info', {}], ['files.counterpart', { file: `${w}/code/main.c` }],
];

// What may differ: the folder's name, and when files were written
function plain(v, w) {
  const text = JSON.stringify(v, (k, x) => (k === 'mtime' || k === 'at' ? typeof x : x)).split(path.basename(w)).join('WORLD');
  // ripgrep searches on several threads: its files come in any order
  return Array.isArray(v) && v[0] && v[0].line ? JSON.parse(text).sort((a, b) => JSON.stringify(a) < JSON.stringify(b) ? -1 : 1) : JSON.parse(text);
}

// The two parsers of tool output, on real output (tool-output.json, recorded
// from these tests) and on the same output damaged at random: lines lost,
// moved, cut short, or with something odd in the middle.
function parsers() {
  const { spawnSync } = require('child_process');
  const { OutputParser } = require('../server/parse');
  const real = require('./tool-output.json');
  const everyLine = real.flatMap((t) => t.split('\n'));
  const odd = ['', '\r', '\t', ' ', 'é', '→', ':0:', '::', '\x1b[0m', '\x1b[', 'error: ', 'note: ', '12', '٣', '\u00a0', '(', '"'];
  const seed = Number(process.env.SEED) || Date.now() % 1e9;     // SEED=n repeats a run
  let x = seed;
  const pick = (n) => { x = (x * 1103515245 + 12345) & 0x7fffffff; return Math.floor((x / 0x80000000) * n); };
  const damaged = () => {
    const l = real[pick(real.length)].split('\n');
    for (let i = pick(12); i >= 0; i--) {
      const k = pick(l.length || 1), s = l[k] || '', c = pick(s.length + 1), j = pick(l.length || 1);
      [() => l.splice(k, 1), () => l.splice(k, 0, everyLine[pick(everyLine.length)]), () => { l[k] = s.slice(0, c) + odd[pick(odd.length)] + s.slice(c + pick(3)); },
        () => { l[k] = s.slice(c); }, () => { l[k] = l[j] || ''; l[j] = s; }][pick(5)]();
    }
    return l.join('\n');
  };
  const cases = [...real, ...Array.from({ length: 500 }, damaged)];
  let bad = 0;
  for (const text of cases) {
    const p = new OutputParser('/w');
    for (const line of text.split('\n')) p.line(line);
    const said = spawnSync(rust.binary(), ['--parse', '/w'], { input: text, encoding: 'utf8' }).stdout;
    try { assert.deepStrictEqual(JSON.parse(said), JSON.parse(JSON.stringify(p.problems))); } catch (e) { if (bad++ < 3) console.log(`  FAIL  parsing:\n${text}\n${e.message}`); }
  }
  console.log(`parity: ${cases.length - bad}/${cases.length} tool outputs read the same (SEED=${seed})`);
  return bad;
}

// Programs: run.js in this process (Node), and the same calls answered by
// Rust. Everything a window is told about them has to be the same too.
async function programs() {
  const run = require('../server/run');
  const sh = (script, more) => ({ cmd: 'sh', args: ['-c', script], cwd: HOME, title: 'a program', hint: 'how to get it', ...more });
  const streams = [
    sh('echo "a.c:3:5: error: no"; echo "b.c:1:1: warning: hm" >&2; exit 2'), sh('printf "no newline: é→😀"'), sh('cat; exit 0', { input: 'typed\n', quiet: true }),
    sh('kill -ABRT $$'), sh('echo $LC_ALL $MINE', { env: { MINE: 'mine' } }), sh('echo x; sleep 20 & sleep 20', { timeoutMs: 700 }),
    sh('', { cmd: 'no-such-tool' }), sh('make -s 2>&1', { source: 'make' }), sh(`i=0; while [ $i -lt 3000 ]; do echo "line $i é→😀 ................................................"; i=$((i+1)); done`),
  ];
  const captures = [
    sh('cat; echo no >&2; exit 4', { input: 'in é' }), sh('kill -SEGV $$'), sh('sleep 20 & sleep 20', { timeoutMs: 500 }), sh('yes', { maxOut: 5000, stopWhenFull: true }),
    sh('', { cmd: 'no-such-tool' }), sh('echo 123456; echo 123456 >&2', { maxOut: 3, maxErr: 4 }), sh('exit 0', { input: 'x'.repeat(1e6) }),
  ];
  const all = async () => {
    const got = [];
    for (const s of streams) {
      const lines = [];
      const r = await run.stream({ ...s, onLine: s.quiet ? undefined : (l) => lines.push(l) });
      got.push([s.args[1], { ...r, runId: 0 }, lines]);
    }
    for (const c of captures) got.push([c.args[1], { ...await run.capture(c), ms: 0 }]);
    return got;
  };
  // what windows are told, with output joined up: it arrives in any pieces
  const told = (events) => {
    const out = [];
    for (const { ev, d } of events) {
      const last = out[out.length - 1];
      if (ev === 'build.output' && last && last.ev === ev) last.d.text += d.text;
      else out.push({ ev, d: { ...d, runId: 0 } });
    }
    return out;
  };
  let events = [];
  run.init({ register() {}, broadcast: (ev, d) => events.push(JSON.parse(JSON.stringify({ ev, d }))), onExit: [] });
  const fromNode = [await all(), told(events)];

  // Rust, with this process standing in for bridge.js
  const stub = path.join(HOME, 'server');
  fs.mkdirSync(stub, { recursive: true });
  fs.writeFileSync(path.join(stub, 'bridge.js'), `require('net').connect(process.env.PARITY_PORT).on('connect', function () { process.stdin.pipe(this); this.pipe(process.stdout); }).on('close', () => process.exit()); process.stdout.write('{"ready":true}\\n');`);
  const net = require('net'), { spawn } = require('child_process');
  const server = net.createServer().listen(0, '127.0.0.1');
  await new Promise((r) => server.on('listening', r));
  const child = spawn(rust.binary(), ['--root', HOME, '--node', process.execPath, '--child'], { env: { ...process.env, PARITY_PORT: server.address().port }, stdio: ['pipe', 'pipe', 'inherit'] });
  const where = new Promise((r) => child.stdout.once('data', (d) => r(JSON.parse(d))));
  const pipe = await new Promise((r) => server.once('connection', r));
  const asked = new Map();
  let next = 1;
  require('readline').createInterface({ input: pipe }).on('line', (line) => {
    const m = JSON.parse(line), a = asked.get(m.answer);
    if (m.part) a.part(m.part); else if (m.e) a.reject(new Error(m.e)); else a.resolve(m.r);
  });
  const ask = (m, p, part) => new Promise((resolve, reject) => { asked.set(next, { resolve, reject, part }); pipe.write(JSON.stringify({ ask: next++, m, p }) + '\n'); });
  const { origin, token } = await where;
  const ws = new (require('ws'))(origin.replace('http', 'ws') + '/ws', { headers: { Origin: origin, Cookie: `cpw=${token}` } });
  await new Promise((r) => ws.on('open', r));
  events = [];
  ws.on('message', (raw) => events.push(JSON.parse(raw)));
  run.useRust(ask);
  const answers = await all();
  await new Promise((r) => setTimeout(r, 200));
  const fromRust = [answers, told(events)];
  run.useRust(null);
  ws.terminate();
  child.stdin.end();
  await new Promise((r) => child.on('close', r));
  server.close();
  let bad = 0;
  fromNode.forEach((part, k) => part.forEach((n, i) => {
    try { assert.deepStrictEqual(JSON.parse(JSON.stringify(fromRust[k][i] ?? null)), JSON.parse(JSON.stringify(n))); } catch (e) { bad++; console.log(`  FAIL  running ${JSON.stringify(n).slice(0, 200)}\n${e.message.slice(0, 1500)}`); }
  }));
  console.log(`parity: ${fromNode[0].length} programs run by both; ${bad} differences in ${fromNode[0].length + fromNode[1].length} answers and events`);
  return bad;
}

// Terminals: what they print, how they end, and what's listed afterwards
async function terminals(c, cwd) {
  const got = [];
  const one = async (argv, typed, more = {}) => {
    let out = '', ended;
    const end = new Promise((r) => { ended = r; });
    const early = [];
    let id = null;
    const see = ({ ev, d }) => { if (d.id !== id) return; if (ev === 'pty.data') { out += d.data; while (typed.length && out.includes(typed[0][0])) c.call('pty.write', { id, data: typed.shift()[1] }); } if (ev === 'pty.exit') ended(d.code); };
    c.ws.on('message', (raw) => { const m = JSON.parse(raw); if (!m.ev || !m.ev.startsWith('pty.')) return; if (id === null) early.push(m); else see(m); });
    const t = await c.call('pty.open', { cwd, argv, ...more });
    id = t.id;
    early.forEach(see);
    const code = await end;
    const listed = (await c.call('pty.list')).find((x) => x.id === id);
    // (one counts how much to keep in characters, the other in bytes)
    listed.replay = listed.replay.slice(-100000);
    got.push([argv, { ...plain(t, cwd), id: 0 }, plain(out, cwd), code, plain(listed, cwd), await c.call('pty.write', { id, data: 'x' }), await c.call('pty.close', { id }), await c.call('pty.close', { id })]);
  };
  await one(['sh', '-c', 'echo "é→😀 $TERM $COLORTERM $MINE"; pwd; test -t 0 && test -t 1 && test -t 2 && echo tty; exit 5'], [], { env: { MINE: 'mine' }, title: 'a title' });
  await one(['bash', '--norc', '-c', 'read -p "name? " x; echo "got $x"; read -p "more? " y; echo "$y"'], [['name? ', 'é😀\r'], ['more? ', 'ab\x7fc\r']]);
  await one(['sh', '-c', 'echo ready; exec sleep 30'], [['ready', '\x03']]);
  await one(['sh', '-c', 'kill -SEGV $$'], []);
  await one(['no-such-program'], []);
  await one(['sh', '-c', 'pwd'], [], { cwd: '/no/such/folder' });
  await one(['sh', '-c', 'i=0; while [ $i -lt 30000 ]; do echo "line $i é→😀"; i=$((i+1)); done'], []);
  return got;
}

// The debugger: one session's answers, and what the windows are told
async function debug(c, w) {
  const file = path.join(w, 'Проект é', 'dbg.c');
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, `#include <stdio.h>
#include <stdlib.h>
struct pt { int x, y; };
static int twice(int n)
{
    int r = n * 2;

    return r;
}
int main(int argc, char **argv)
{
    int total = 0;
    struct pt p = { 1, 2 };
    char big[600];
    for (int i = 0; i < 599; i++) big[i] = (char)('a' + i % 26);
    big[599] = 0;
    for (int i = 0; i < 3; i++) {
        total += twice(i + p.x);
    }
    printf("%d %d %s\\n", total, argc, argv[argc - 1]);
    if (argc > 1) abort();
    return total;
}
`);
  const got = [], told = [];
  // addresses depend on the environment's size, and ids on what ran before
  const tidy = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(plain(v, w)).replace(/0x[0-9a-f]+/g, '0x')));
  c.on((ev, d) => { if (/^dbg\.(started|running|paused|ended|error)$/.test(ev)) told.push([ev, tidy({ ...d, terminal: 0 })]); });
  const ask = async (m, p) => { const r = await c.call(m, p).catch((e) => ({ threw: e.message })); got.push([m, tidy(p), tidy(r && r.terminal ? { ...r, terminal: 0, runId: 0, output: 0 } : r)]); return r; };
  const then = async (ev, m, p) => { const w8 = c.waitFor(ev, () => true, 15000).catch((e) => { throw new Error(`${e.message} after ${m} ${JSON.stringify(p)}; before that: ${JSON.stringify(told.slice(-3)).slice(0, 3000)}`); }); await ask(m, p); return w8; };
  for (const m of ['resume', 'runTo', 'selectFrame', 'evaluate', 'stop', 'pause', 'state']) await ask(`dbg.${m}`, {});
  await ask('dbg.setBreakpoints', { file, lines: [18, 6, 6, 0, 7] });
  await ask('dbg.setWatches', { list: ['total', ' ', 'p', 'nope', 'twice(4)', '*(int *)0', 'twice(big)', '1 +', '"q\\"uote"'] });
  await then('dbg.paused', 'dbg.start', { file, breakpoints: { [file]: [7, 18] } });
  await ask('dbg.state', {});
  await ask('dbg.setBreakpoints', { file, lines: [7] });      // 7 has no code: it's really 8
  await then('dbg.paused', 'dbg.resume', { how: 'step' });
  await ask('dbg.evaluate', { expr: 'n + 1' }); await ask('dbg.evaluate', { expr: 'zzz' });
  await then('dbg.paused', 'dbg.selectFrame', { level: 1 });
  await ask('dbg.evaluate', { expr: 'big' });
  await then('dbg.paused', 'dbg.setWatches', { list: ['p.y'] });
  await then('dbg.paused', 'dbg.selectFrame', { level: 0 });
  await then('dbg.paused', 'dbg.resume', { how: 'continue' });
  await then('dbg.paused', 'dbg.resume', { how: 'finish' });
  await ask('dbg.resume', { how: 'finish' }); await ask('dbg.resume', { how: 'sideways' });
  await ask('dbg.setBreakpoints', { file, lines: [] });
  await then('dbg.paused', 'dbg.runTo', { file, line: 20 });
  await then('dbg.paused', 'dbg.resume', { how: 'next' });
  await then('dbg.ended', 'dbg.resume', {});
  await ask('dbg.state', {});
  // again, with arguments and no breakpoints: main first, then the abort
  await then('dbg.paused', 'dbg.start', { file, args: 'one "two three"' });
  await then('dbg.paused', 'dbg.resume', {});
  await then('dbg.ended', 'dbg.stop', {});
  // a program that doesn't compile
  fs.writeFileSync(file, 'int main(void) { return nope; }\n');
  await ask('dbg.start', { file });
  return [...got.map((g) => ['debugger', ...g]), ...told.map((t) => ['debugger told', ...t])];
}

// A pretend language server: messages both ways, a second session, and its end
async function languageServer(c, w) {
  const got = [], root = `${w}/lsp`;
  c.on((ev, d) => { if (ev.startsWith('lsp.')) got.push([ev, plain(d, w)]); });
  const settled = (n) => new Promise((r) => { const t = setInterval(() => { if (got.length >= n) { clearInterval(t); r(); } }, 10); setTimeout(() => { clearInterval(t); r(); }, 5000); });
  const ask = async (m, p) => got.push([m, plain(await c.call(m, p).catch((e) => ({ error: e.message })), w)]);
  const settings = await c.call('config.get');
  const use = (clangd) => c.call('config.save', { ...settings, clangd: { ...settings.clangd, ...clangd } });
  await use({ command: process.execPath, args: [`${w}/fake-lsp.js`] });
  await ask('lsp.start', { root, session: 'a' }); await ask('lsp.start', { root, session: 'a' });
  await ask('lsp.send', { root, session: 'a', message: '{"é😀":1}' }); await settled(5);
  await ask('lsp.send', { root, session: 'b', message: 'x' });
  await ask('lsp.start', { root, session: 'b' }); await settled(8);
  got.sort((x, y) => (JSON.stringify(x) < JSON.stringify(y) ? -1 : 1));      // the old one's end can come before the answer or after
  await ask('lsp.send', { root, session: 'b', message: 'stop' }); await settled(10);
  await ask('lsp.send', { root, session: 'b', message: 'x' });
  await ask('lsp.start', { root, session: 'c' }); await ask('lsp.stop', { root }); await settled(14);
  await use({ command: 'no-such-clangd' }); await ask('lsp.start', { root });
  await use({ enabled: false }); await ask('lsp.start', { root });
  await use({});
  return got.filter((g) => !(g[0] === 'lsp.exit' && (g[1].error || g[1].code === -2))).map((g) => ['language server', ...g]);
}

(async () => {
  const said = [];
  for (const [name, start] of [['node-side', node.startServer], ['rust-side', rust.startServer]]) {
    const w = world(name);
    const c = await connect(start);
    const answers = [];
    let oldest = null;
    for (const [m, p] of questions(w)) {
      if ('OLDEST' in p) p.hash = oldest;
      const said = await c.call(m, p).catch((e) => ({ error: e.message }));
      if (m === 'git.checkpoints' && said.list) oldest = said.list.map((x) => x.hash).pop();
      // a checkpoint says when it was made, each side in its own words: other numbers
      const same = m.startsWith('git.') ? JSON.parse(JSON.stringify(said).replace(/\b[0-9a-f]{7}([0-9a-f]{33})?\b/g, 'HASH')) : said;
      answers.push([m, plain(p.hash ? { ...p, hash: 'HASH' } : p, w), plain(same, w)]);
    }
    answers.push(['settings on disk', null, plain(JSON.parse(fs.readFileSync(SETTINGS, 'utf8')), w), fs.statSync(SETTINGS).mode]);
    answers.push(...await languageServer(c, w));
    fs.rmSync(SETTINGS);
    answers.push(['mode of run.sh', null, fs.statSync(path.join(w, 'code/run.sh')).mode, fs.statSync(path.join(w, 'copy/run.sh')).mode]);
    for (const t of await terminals(c, w)) answers.push(['terminal', ...t]);
    answers.push(...await debug(c, w));
    said.push(answers);
    if (name === 'rust-side') {
      // the socket is shut to a page of another origin and to no cookie at all
      const WebSocket = require('ws');
      const tryWs = (headers) => new Promise((r) => { const s = new WebSocket(c.srv.origin.replace('http', 'ws') + '/ws', { headers }); s.on('error', (e) => r(e.message)); s.on('open', () => r('opened')); });
      for (const headers of [{ Cookie: c.cookie }, { Cookie: c.cookie, Origin: 'http://evil.example' }, { Origin: c.srv.origin }]) assert.match(await tryWs(headers), /403/);
      // saved a moment before stopping, and there after starting again
      c.call('state.set', { key: 'last', value: 'words' });
      await c.call('state.get', { key: 'last' });
      await c.close();
      const again = await connect(start);
      assert.strictEqual(await again.call('state.get', { key: 'last' }), 'words');
      await again.close();
    } else await c.close();
  }
  let bad = parsers() + await programs();
  let same = 0;
  said[0].forEach((n, i) => {
    try { assert.deepStrictEqual(said[1][i], n); same++; } catch (e) { bad++; console.log(`  FAIL  ${n[0]} ${JSON.stringify(n[1])}\n${e.message.split('\n').slice(0, 30).join('\n')}`); }
  });
  console.log(`parity: ${same}/${said[0].length} answers the same from Node and Rust`);
  fs.rmSync(HOME, { recursive: true, force: true });
  process.exit(bad ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
