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
Object.assign(process.env, { GIT_CONFIG_NOSYSTEM: '1', GIT_AUTHOR_DATE: '2026-12-01T10:00:00Z', GIT_COMMITTER_DATE: '2026-12-01T10:00:00Z', USER: 'someone', RUST_TEST_THREADS: '1', GIT_AUTHOR_NAME: 'T', GIT_COMMITTER_NAME: 'T', GIT_AUTHOR_EMAIL: 't@example.org', GIT_COMMITTER_EMAIL: 't@example.org' });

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

// What `v` has of the things that are in `like`: some answers say more in Rust
function common(v, like) {
  if (Array.isArray(v) && Array.isArray(like)) return v.map((x, i) => common(x, like[i]));
  if (!v || !like || typeof v !== 'object' || typeof like !== 'object') return v;
  return Object.fromEntries(Object.entries(v).filter(([k]) => k in like).map(([k, x]) => [k, common(x, like[k])]));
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
    sh('printf "12 warn" >&2; sleep .1; echo "a.c:3:5: error: no"; sleep .1; echo ings >&2; exit 1'),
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
  const ask = async (m, p) => { const r = await c.call(m, p).catch((e) => ({ threw: e.message })); got.push([m, tidy(p), tidy(r && r.terminal ? { ...r, terminal: 0, runId: 0, output: 0 } : r && r.runId ? { ...r, runId: 0 } : r)]); return r; };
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

// Building: each kind of project, what it answers and what the windows are told
async function builds(c, w) {
  const got = [], told = [];
  const put = (f, text) => { const p = path.join(w, 'b', f); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, text); return p; };
  const tidy = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(plain(v, w)).replace(/\/tmp\/cc\w+/g, '/tmp/cc').replace(/0x[0-9a-f]+/g, '0x').replace(/\b[0-9.]+ ?(m?s|sec)\b/g, '1 s').replace(/"seconds":[0-9.e-]+/g, '"seconds":0').replace(/(finished in|real\) =) *[0-9.]+/g, '$1').replace(/\(\d+\) panicked/g, '() panicked').replace(/Unable to find executable: [^\\"]*\\n/g, '').replace(/mhde-clippy-\d+/g, 'mhde-clippy').replace(/-[0-9a-f]{16}\b/g, '-hash').replace(/\([0-9.]+s\)/g, '(s)').replace(/"runId":"\d+"/g, '"runId":0').replace(/"(id|terminal)":"\d+"/g, '"$1":0')));
  c.on((ev, d) => {
    if (!/^(build|ctest|cmake|projects)\./.test(ev) && ev !== 'pty.opened') return;
    // output comes in pieces, between other events, and from two streams at
    // once: each program's as one, its lines sorted
    if (ev !== 'build.output') { told.push([ev, d]); return; }
    const at = told.findLastIndex((t) => t[0] === 'build.start');
    if (told[at].length < 3) told[at].push('');
    told[at][2] += d.text;
  });
  const ask = async (m, p) => { const r = await c.call(m, p).catch((e) => ({ threw: e.message })); 
    if (r && r.gdb) for (const k of ['cwd', 'exe', 'gdb', 'lang', 'mainBreak']) delete r[k];      // only Node's make said these
    if (m === 'sandbox.asm' && r.text) r.text = r.text.split('\n').sort().join('\n');             // two streams in one, in any order
    got.push([m, tidy(p), tidy(r)]); return r; };
  const settings = await c.call('config.get');
  const use = (build, more) => c.call('config.save', { ...settings, ...more, build: { ...settings.build, jobs: 1, ...build } });
  await use({});

  // on its own
  const a = put('one/a file.c', '#include <stdio.h>\nint main(int c, char **v) { int unused; printf("hi %d %s\\n", c, v[c-1]); return 3; }\n');
  const bad = put('one/bad.cpp', '#include <vector>\nint main() { std::vector<int> v; v.push_back("x"); return nope; }\n');
  const std = put('one/std.cpp', '#include "std.hpp"\nint main() { std::println("x"); }\n'); put('one/std.hpp', '// import nothing;\nimport std;\n');
  const h = put('one/x.h', '#pragma once\nint f(void);\n'), rs = put('one/lone.rs', 'fn main() { let v = vec![1]; let x: Vec<i32> = v; println!("{}", v.len()); }\n');
  const good = put('one/good.rs', 'fn sum(v: &[i32]) -> i32 { v.iter().sum() }\nfn main() { println!("{}", sum(&[1, 2])); }\n');
  for (const m of ['build.build', 'cmake.run']) for (const file of [a, bad, std, h, rs, good, `${w}/b/none.c`]) await ask(m, { file, args: 'x "y z"' });
  await ask('build.build', {}); await ask('cmake.run', {}); await ask('cmake.debug', {});
  for (const variant of ['run', 'debug', 'release', 'valgrind', 'tsan']) await ask('build.single', { file: a, variant });
  await ask('build.debugSingle', { file: a, line: 2 }); await ask('cmake.debug', { file: good, line: 1, args: 'a b' }); await ask('cmake.debug', { file: bad }); await ask('build.valgrind', { file: a }); await ask('build.tsan', { file: a, args: '1' });
  for (const tool of ['valgrind', 'tsan']) await ask('cmake.run', { file: a, tool });
  await ask('build.runProgram', { cwd: `${w}/b`, command: 'echo "$MINE"', env: { MINE: 'x' } });
  await ask('build.tools', {}); await ask('build.installLine', { tools: ['gdb', 'cppcheck', 'valgrind', 'nonsense'] });
  await use({ cCompiler: 'clang', cStd: 'c99', compiler: 'clang++', std: 'c++17', sandboxFlags: ['-Wall'] });
  await ask('build.build', { file: a }); await ask('build.build', { file: bad }); await use({});

  // the sandbox, assembly, checks and formatting
  const hello = '#include <iostream>\nint sq(int x) { return x * x; }\nint main() { std::cout << sq(4) << "\\n"; }\n';
  for (const p of [{}, { std: 'c++17', compiler: 'clang++' }, { std: 'c++99', compiler: 'tcc' }, { tool: 'valgrind' }, { tool: 'tsan' }, { source: 'int main() { return x; }' }, { lang: 'c', source: 'int main(void) { return 0; }' }, { lang: 'rust', source: 'fn main() {}', std: '2021' }, { lang: 'rust', source: 'fn main() { x }' }, { lang: 'rust', source: '', tool: 'valgrind' }]) await ask('sandbox.run', { source: hello, ...p });
  for (const p of [{}, { opt: '-O3', compiler: 'clang++' }, { opt: '-Ofast' }, { source: 'nope' }, { lang: 'c', source: 'static const char *s[] = {"a","b"}; const char *f(int i) { switch (i) { case 0: return "x"; case 1: return s[1]; } for (; i > 9; i /= 3) ; return s[i]; }' }, { lang: 'rust', source: 'pub fn sq(x: u32) -> u32 { x * x }\nfn main() { println!("{}", sq(std::env::args().count() as u32)); }', opt: '-O2' }, { lang: 'rust', source: 'fn main() { x }' }]) await ask('sandbox.asm', { source: hello, ...p });
  await ask('sandbox.dir', {});
  const tidyMe = put('one/tidy.cpp', '#include <string>\nint *p = 0;\nint f(std::string s) { return (int)s.size(); }\n');
  for (const p of [{ file: tidyMe }, { file: tidyMe, checks: '-*,modernize-*' }, { file: a }, { file: good }, { file: h }]) await ask('analyze.tidy', p);
  for (const file of [a, tidyMe, h]) await ask('analyze.cppcheck', { file });
  for (const [file, text] of [[a, 'int  main( ){return 0 ;}'], [h, 'int   f( ) ;'], [good, 'fn  main( ){ }'], [good, 'fn {']]) await ask('format.file', { file, text });
  await ask('dos.status', {}); await ask('dos.build', { file: a }); await ask('dos.run', { exe: `${w}/b/none.exe` });
  for (const p of [{ file: good }, { file: a }, { dir: `${w}/b` }, {}]) await ask('rust.context', p);
  for (const code of ['E0382', 'E9999', 'x', null]) await ask('rust.explain', { code });
  await ask('rust.tools', {});

  // CMake: programs in folders, a project with a half for you, and tests
  put('cm/CMakeLists.txt', 'cmake_minimum_required(VERSION 3.20)\nproject(t CXX C)\nenable_testing()\nadd_library(util STATIC util/util.cpp util/util.hpp)\nadd_subdirectory(apps)\nadd_subdirectory(projects/p01_text_stats)\n');
  const app = put('cm/apps/app.cpp', 'int helper();\nint main() { return helper(); }\n'), helper = put('cm/apps/helper.cpp', 'int helper() { return 0; }\n'), hpp = put('cm/apps/helper.hpp', '');
  put('cm/apps/examples/ex.c', 'int main(void) { return 1; }\n'); put('cm/util/util.cpp', 'int u() { return 1; }\n'); const util = put('cm/util/util.hpp', '');
  put('cm/apps/CMakeLists.txt', 'add_executable(app app.cpp helper.cpp)\nadd_executable(app2 helper.cpp app.cpp)\nadd_executable(ex10 examples/ex.c)\nadd_executable(ex9 examples/ex.c)\nadd_executable(late EXCLUDE_FROM_ALL examples/ex.c)\nadd_test(NAME "app runs ... well" COMMAND app)\nadd_test(NAME "ex fails" COMMAND ex9)\nadd_test(NAME late COMMAND late)\n');
  put('cm/projects/p01_text_stats/CMakeLists.txt', 'add_executable(p01_text_stats_stub_tests stats.cpp stats.hpp tests/test_stats.cpp)\nadd_executable(p01_text_stats_solution_tests tests/test_stats.cpp)\nadd_test(NAME "counts words" COMMAND p01_text_stats_solution_tests)\n');
  put('cm/projects/p01_text_stats/stats.cpp', '\n'); put('cm/projects/p01_text_stats/stats.hpp', '\n'); const test = put('cm/projects/p01_text_stats/tests/test_stats.cpp', '#include <cstdio>\n// TEST_CASE("counts words")\nint main(int c, char **v) { std::printf("%s\\ntest cases: 3 | 2 passed | 1 failed\\n", c > 1 ? v[1] : ""); return 1; }\n');
  const root = `${w}/b/cm`;
  for (const m of ['cmake.root', 'cmake.targets', 'ctest.list']) await ask(m, { file: app });
  await ask('cmake.targets', { root }); await ask('projects.list', { root });
  await ask('build.build', { file: app }); await ask('cmake.build', { root, target: 'ex9' }); await ask('cmake.build', { root, target: 'none' });
  for (const p of [{ file: app }, { root }]) await ask('cmake.targets', p);
  for (const file of [helper, hpp, util, test, app]) await ask('cmake.run', { file, args: '1 2' });
  await ask('cmake.run', { root, target: 'app' }); await ask('cmake.run', { root, target: 'none' });
  for (const tool of ['valgrind', 'tsan']) await ask('cmake.run', { file: app, tool });
  await ask('cmake.debug', { file: helper, line: 1 }); await ask('cmake.debug', { root });
  await ask('ctest.list', { root }); await ask('ctest.run', { root }); await ask('ctest.run', { root, indexes: [1], buildFirst: false }); await ask('ctest.run', { root, indexes: [1, 2] });
  for (const p of [{ name: 'counts words' }, { name: 'Scenario: counts words', target: 'p01_text_stats_solution_tests' }, { name: 'counts words', target: 'app' }, { name: 'none' }]) await ask('ctest.locate', { root, ...p });
  await ask('projects.list', { root }); await ask('projects.run', { root, id: 'p01_text_stats' }); await ask('projects.run', { root, id: 'p01_text_stats', testName: 'a, b [c] *' }); await ask('projects.run', { root, id: 'nope' });
  await ask('analyze.tidy', { file: app });
  put('cm/apps/app.cpp', 'int main() { return oops; }\n'); await ask('cmake.run', { file: app }); await ask('ctest.run', { root });
  await use({ buildType: 'RelWithDebInfo' }); put('cm/apps/app.cpp', 'int main() { return 0; }\n'); await ask('cmake.run', { root, target: 'app', tool: 'valgrind' }); await use({});
  put('cm/CMakeLists.txt', 'nonsense(\n'); await ask('cmake.configure', { root, fresh: true });

  // make
  const m1 = put('mk/main.c', 'int main(void) { int x; return 0; }\n'); put('mk/Makefile', 'CFLAGS = -Wall\nall: main bin/other\nbin/other: main.c\n\tmkdir -p bin; $(CC) -o $@ $<\ntest: main\n\t./main\n');
  put('mk/deep/x.c', ''); put('mk1/Makefile', 'only: only.c\n'); const m2 = put('mk1/only.c', 'int main(void) { return 0; }\n'); put('mk0/Makefile', 'x := 1\nall:\n\t@echo nothing\n');
  for (const m of ['cmake.root', 'cmake.configure', 'cmake.targets', 'ctest.list', 'build.build', 'projects.list', 'ctest.run']) await ask(m, { file: `${w}/b/mk/deep/x.c` });
  await ask('cmake.run', { file: m1 }); await ask('cmake.run', { file: m1, target: 'bin/other', args: '1' }); await ask('cmake.run', { file: m2 }); await ask('cmake.run', { file: m2, tool: 'tsan' }); await ask('cmake.debug', { file: m2, line: 1 });
  await ask('cmake.run', { root: `${w}/b/mk0` }); await ask('ctest.run', { root: `${w}/b/mk0` });

  // Cargo
  put('ca/Cargo.toml', '[workspace]\nmembers = ["app", "two", "lib", "projects/r01_first", "solutions/r01_first"]\ndefault-members = ["app", "two", "lib"]\nresolver = "2"\n');
  const crate = (dir, name) => put(`ca/${dir}/Cargo.toml`, `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2021"\n`);
  crate('app', 'my-app'); crate('two', 'two'); crate('lib', 'lib'); crate('projects/r01_first', 'r01_first'); crate('solutions/r01_first', 'r01_first-solution');
  const main = put('ca/app/src/main.rs', 'fn main() { println!("hi"); }\n'), two = put('ca/two/src/bin/b.rs', 'fn main() {}\n'); put('ca/two/src/main.rs', 'fn main() {}\n'); const inTwo = put('ca/two/src/other.rs', '');
  const lib = put('ca/lib/src/lib.rs', 'pub fn two() -> i32 { 2 }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn is_two() { assert_eq!(super::two(), 2); }\n    #[test]\n    fn is_three() { assert_eq!(super::two(), 3, "no"); }\n    #[test]\n    #[ignore]\n    fn later() {}\n}\n');
  put('ca/projects/r01_first/src/lib.rs', 'pub fn one() -> i32 { todo!() }\n'); put('ca/solutions/r01_first/src/lib.rs', 'pub fn one() -> i32 { 1 }\n'); put('ca/projects/r01_first/tests/first.rs', '#[test]\nfn one() { assert_eq!(r01_first::one(), 1); }\n#[test]\nfn fine() {}\n');
  const ca = `${w}/b/ca`;
  await ask('cmake.root', { file: main }); await ask('cmake.configure', { file: main }); await ask('cmake.targets', { root: ca }); await ask('build.build', { file: main });
  for (const file of [main, two, inTwo, lib]) await ask('cmake.run', { file, args: '--x' });
  await ask('cmake.run', { root: ca }); await ask('cmake.run', { root: ca, target: 'my-app' }); await ask('cmake.debug', { file: main, line: 1 }); await ask('rust.context', { file: main }); await ask('rust.context', { dir: `${ca}/app` });
  await ask('ctest.list', { root: `${ca}/lib` }); await ask('rust.testList', { root: `${ca}/lib` });
  for (const indexes of [undefined, [2], [1, 2]]) await ask('ctest.run', { root: `${ca}/lib`, indexes });
  for (const name of ['tests::is_two', 'x::none']) await ask('ctest.locate', { root: ca, name });
  await ask('projects.list', { file: lib }); await ask('projects.run', { root: ca, id: 'r01_first' }); await ask('projects.run', { root: ca, id: 'r01_first', testName: 'fine' }); await ask('projects.run', { root: ca, id: 'r02' });
  await ask('analyze.tidy', { file: lib });
  put('ca/app/src/main.rs', 'fn main() { let x: i32 = "a"; }\n'); await ask('cmake.run', { file: main }); await ask('cmake.debug', { file: main });
  await ask('cmake.root', { dir: `${w}/names` }); for (const m of ['cmake.configure', 'cmake.targets', 'ctest.list', 'ctest.run', 'projects.list']) await ask(m, { dir: `${w}/names` });
  await c.call('config.save', settings);
  await new Promise((r) => setTimeout(r, 200));
  for (const t of await c.call('pty.list')) await c.call('pty.close', { id: t.id });
  return [...got.map((g) => ['build', ...g]), ...told.map(([ev, d, output]) => ['build told', ev, tidy(d), output && tidy(output).split('\n').sort()])];
}

// Learning by doing: every exercise, drill and track opened, and enough of
// them checked to see each kind pass, fail, crash and not compile
async function learning(c, w) {
  const got = [];
  const tidy = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(plain(v, w)).replace(/"(updated|picked|ms)":[0-9.]+/g, '"$1":0').replace(/\/tmp\/cc\w+/g, '/tmp/cc').replace(/0x[0-9a-f]+/g, '0x').replace(/==\d+==/g, '==').replace(/\b[pt]id=\d+(, (running|finished))?/g, "id").replace(/\(\d+\) panicked/g, '() panicked').replace(/finished in [0-9.]+/g, 'finished in').replace(/\.\d{13}\.bak/g, '.bak').replace(/-[0-9a-f]{16}\b/g, '-hash').replace(/BuildId: [0-9a-f]+/g, 'BuildId')));
  const ask = async (m, p = {}) => { const r = await c.call(m, p).catch((e) => ({ threw: e.message })); got.push(['learn', [m, tidy(p)], tidy(r)]); return r; };
  const put = (f, text) => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };

  const all = await ask('exercises.list'); await ask('progress.summary'); await ask('exercises.today'); await ask('exercises.today');
  for (const { id } of all) { await ask('exercises.open', { id }); await ask('exercises.solution', { id }); await ask('exercises.solution', { id, step: 1 }); }
  // one of each language and kind: as it comes, with the answer in, and broken
  const kinds = new Map();
  for (const e of all) if (e.kind !== 'ctf') kinds.set(`${e.lang} ${e.kind}`, [...(kinds.get(`${e.lang} ${e.kind}`) || []), e]);
  const some = [...kinds.values()].flatMap((list) => list.slice(0, 2)).concat(all.filter((e) => /race|thread/.test(e.id)));
  for (const e of some) {
    const { file, exercise } = await c.call('exercises.open', { id: e.id });
    await ask('exercises.check', { id: e.id });
    for (let step = 0; step < exercise.steps.length; step++) {
      put(file, (await c.call('exercises.solution', { id: e.id, step })).text);
      if (exercise.steps[step].type === 'reflect') { await ask('exercises.check', { id: e.id }); await ask('exercises.reflect', { id: e.id, step, text: 'short' }); await ask('exercises.reflect', { id: e.id, step, text: 'A sentence or two about it, for me.' }); } else await ask('exercises.check', { id: e.id });
    }
    put(file, 'nonsense(\n'); await ask('exercises.check', { id: e.id });
    const crash = { c: '#include <stdlib.h>\n__attribute__((constructor)) static void f(void) { abort(); }\n', cpp: '__attribute__((constructor)) static void f() { throw 1; }\n', rust: 'fn main() { let v: Vec<i32> = vec![]; println!("{}", v[std::env::args().count()]); }\n' }[e.lang];
    put(file, crash + (await c.call('exercises.solution', { id: e.id, step: exercise.steps.length - 1 })).text.replace(e.lang === 'rust' && e.kind === 'program' ? /fn main\(\)/ : /$^/, 'fn other()')); await ask('exercises.check', { id: e.id });
  }
  await ask('exercises.reset', { id: some[0].id }); await ask('files.read', { file: `${some[0].dir}/none` });
  for (const e of all.filter((x) => x.kind === 'ctf')) { await ask('exercises.flag', { id: e.id, flag: 'nope' }); await ask('exercises.check', { id: e.id }); await ask('exercises.solution', { id: e.id }); }
  for (const [m, p] of [['exercises.open', { id: 'none' }], ['exercises.flag', { id: some[0].id, flag: 'x' }], ['exercises.reflect', { id: some[0].id, step: 0, text: 'x' }], ['progress.minutes', { minutes: 7.6 }], ['progress.minutes', { minutes: -1 }], ['progress.summary'], ['exercises.list'], ['exercises.today']]) await ask(m, p);

  // drills
  const drills = await ask('drills.list');
  for (const d of drills.filter((x, i) => i % 9 === 0)) await ask('drills.run', { id: d.id, guess: 'no' });
  await ask('drills.run', { id: 'none' });

  // build a real thing
  const tracks = await ask('tracks.list');
  for (const t of tracks) for (const lang of Object.keys(t.langs)) { const p = { id: t.id, lang }; await ask('tracks.get', p); await ask('tracks.solution', p); const { dir, main } = await ask('tracks.open', p); for (const f of fs.readdirSync(dir).sort()) if (fs.statSync(path.join(dir, f)).isFile()) got.push(['learn', ['file', f], fs.readFileSync(path.join(dir, f), 'utf8')]); got.push(['learn', ['main', t.id, lang], fs.readFileSync(main, 'utf8')]); }
  for (const [id, lang] of [['count', 'c'], ['jsonq', 'cpp'], ['kv', 'c'], ['todo', 'rust'], ['port-stats', 'rust']]) {
    const p = { id, lang }, { main } = await c.call('tracks.open', p);
    await ask('tracks.check', p); put(main, (await c.call('tracks.solution', p)).text);
    for (let milestone = 0; milestone < (await c.call('tracks.get', p)).milestones.length; milestone++) await ask('tracks.check', { ...p, milestone });
  }
  const main = (await c.call('tracks.open', { id: 'count', lang: 'c' })).main;
  await ask('tracks.install', { id: 'count', lang: 'c' }); await ask('tracks.install', { id: 'todo', lang: 'rust' });
  for (const text of ['#include <stdlib.h>\nint main(void) { char *p = malloc(1); p[1] = 1; return 0; }\n', '#include <stdio.h>\nint main(void) { puts("x"); fprintf(stderr, "y"); return 2; }\n', 'nope\n']) { put(main, text); await ask('tracks.check', { id: 'count', lang: 'c', milestone: 0 }); }
  await ask('tracks.install', { id: 'count', lang: 'c' }); await ask('tracks.list'); await ask('tracks.get', { id: 'count', lang: 'c' });

  // the judge
  const sum = put(`${w}/cp/sum.cpp`, '#include <iostream>\n#include <cstdlib>\nint main() { long a = 0, b = 0; std::cin >> a >> b; if (a == 1) abort(); if (a == 2) return 4; if (a == 3) for (;;) ; if (a == 4) for (;;) std::cout << "0123456789012345678901234567890123456789\\n"; std::cerr << "note"; std::cout << a + b << "  \\n"; }\n');
  await ask('cp.cases', { file: sum }); await ask('cp.saveCases', { file: sum, cases: [{ input: '5 6', expected: '11' }, { input: '7' }], timeLimitMs: 'x' }); await ask('cp.cases', { file: sum }); await ask('cp.judge', { file: sum });
  await ask('cp.judge', { file: sum, timeLimitMs: '700', cases: [{ input: '5 6', expected: '11\n\n' }, { input: '5 6', expected: '12' }, { input: '5 6', expected: ' ' }, { input: '1 1', expected: '' }, { input: '2 1', expected: '' }, { input: '3 1', expected: '1' }] }); await ask('cp.cases', { file: sum });
  await ask('cp.judge', { file: put(`${w}/cp/bad.c`, 'int main(void) { return x; }\n') }); await ask('cp.judge', { file: put(`${w}/cp/a.rs`, 'fn main() { let s = std::io::read_to_string(std::io::stdin()).unwrap(); println!("{}", s.trim().parse::<i32>().unwrap() * 2); }\n'), cases: [{ input: '4', expected: '8' }, { input: 'x', expected: '8' }] });
  await ask('cp.judge', { file: `${w}/none.txt` }); await ask('cp.judge', {});
  put(`${w}/code/cp/template.c`, '/* mine */\n'); await c.call('config.save', { ...await c.call('config.get'), workspace: `${w}/code` });
  for (const p of [{ name: 'cf 18/50 A' }, { name: 'x.c' }, { name: 'x.c' }, { name: 'y', lang: 'c' }, { name: 'z.rs' }, { name: 'é!' }, { name: ' ' }, { name: 'w.rs', lang: 'cpp' }]) { const r = await ask('cp.newProblem', p); if (r.file) got.push(['learn', ['problem', p.name], fs.readFileSync(r.file, 'utf8')]); }

  // coverage
  const cov = put(`${w}/cov/a.c`, '#include <stdio.h>\n#include "h.h"\nint never(void) {\n  return 1;\n}\nint main(int c, char **v) {\n  int n = 0;\n  while (scanf("%d", &n) == 1) twice(n);\n  if (c > 2) puts(v[1]);\n  return c;\n}\n'); put(`${w}/cov/h.h`, 'static int twice(int n) {\n  return n * 2;\n}\n');
  await ask('coverage.run', { file: cov, input: '1 2 3', args: 'a  b' }); await ask('coverage.run', { file: cov }); await ask('coverage.run', { file: put(`${w}/cov/b.cpp`, 'nope\n') }); await ask('coverage.run', { file: `${w}/x.txt` }); await ask('coverage.run', {});
  put(`${w}/covp/CMakeLists.txt`, 'cmake_minimum_required(VERSION 3.20)\nproject(p C)\nenable_testing()\nadd_executable(t t.c l.c)\nadd_test(NAME one COMMAND t)\nadd_test(NAME two COMMAND t 1)\n'); const t = put(`${w}/covp/t.c`, 'int f(int);\nint main(int c, char **v) { (void)v; return f(c) == 3; }\n'); put(`${w}/covp/l.c`, 'int f(int x) {\n  if (x == 1)\n    return 2;\n  if (x == 7)\n    return 9;\n  return 3;\n}\n');
  await ask('coverage.run', { file: t }); await ask('coverage.run', { root: `${w}/covp` }); put(`${w}/covp/l.c`, 'int f(int x) { return y; }\n'); await ask('coverage.run', { root: `${w}/covp` });
  return got;
}

// Starting things, libraries, the security lab and the memory view
async function making(c, w) {
  const got = [];
  const tidy = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(plain(v, w)).replace(/\/tmp\/cc\w+/g, '/tmp/cc').replace(/"runId":"\d+"/g, '"runId":0').replace(/"(id|terminal)":"?\d+"?/g, '"$1":0').replace(/0x7ff[0-9a-f]+/g, '0x7ff').replace(/0x5[0-9a-f]{11}/g, '0x5').replace(/0x[0-9a-f]{15,16}\b/g, '0x').replace(/std::vector of length -?\d{4,}[^"]*/g, 'garbage').replace(/"seconds":[0-9.e-]+/g, '"seconds":0')));
  const ask = async (m, p = {}) => { const r = await c.call(m, p).catch((e) => ({ threw: e.message })); got.push(['make', [m, tidy(p)], tidy(r && r.files ? { ...r, files: [...r.files].sort() } : r)]); return r; };
  const put = (f, text) => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
  const show = (f) => got.push(['make', ['holds', tidy(f)], fs.existsSync(f) ? tidy(fs.readFileSync(f, 'utf8')) : null]);
  const dir = `${w}/new`;

  for (const lang of ['c', 'cpp', 'rust']) for (const kind of ['console', 'library', 'cli', 'game', 'web', 'bench', 'makefile']) {
    const r = await ask('project.create', { dir, name: `My ${lang}-${kind}`, lang, kind, git: kind === 'library' });
    if (r.root) for (const f of [...r.files].sort()) show(path.join(r.root, f));
  }
  for (const p of [{ name: 'My c-cli', lang: 'c' }, { name: '2d', lang: 'cpp' }, { name: '2d', lang: 'rust' }, { name: '!' }, { name: '', lang: 'c' }]) await ask('project.create', { dir, git: false, ...p });
  for (const kind of ['main', 'header', 'source', 'other']) for (const [f, lang] of [['a.c'], ['a.cpp'], ['a.rs'], ['my head.h'], ['my head.h', 'cpp'], ['x.h', 'c'], ['x.hpp'], ['y', 'c'], ['z.txt', 'rust']]) { const file = `${dir}/files/${kind}-${lang || 'x'}/${f}`; await ask('project.newFile', { file, kind, lang }); show(file); }
  await ask('project.newFile', { file: `${dir}/files/main-x/a.c` });
  for (const lang of ['c', 'cpp', 'rust', undefined]) { const r = await ask('project.newPair', { dir: `${dir}/pair-${lang}`, name: 'My thing', lang }); if (r.files) r.files.forEach(show); }
  await ask('project.newPair', { dir: `${dir}/pair-c`, name: 'My thing', lang: 'c' }); await ask('project.newPair', { dir, name: '' });

  // header and source, and tests for a function
  for (const f of ['p/CMakeLists.txt', 'p/src/a.cpp', 'p/include/a.hpp', 'p/src/deep/er/b.c', 'p/odd/place/b.h', 'p/src/c.cc', 'p/src/c.h', 'p/build/lost.h', 'p/src/lost.c', 'q/x/d.c', 'q/include/d.h', 'q/x/e.c', 'q/e.h']) put(`${w}/pairs/${f}`, f.endsWith('.txt') ? 'project(p)\nadd_library(core src/a.cpp)\n' : '');
  for (const f of ['p/src/a.cpp', 'p/include/a.hpp', 'p/src/deep/er/b.c', 'p/odd/place/b.h', 'p/src/c.cc', 'p/src/lost.c', 'q/x/d.c', 'q/include/d.h', 'q/x/e.c', 'p/CMakeLists.txt', 'none.c']) await ask('files.counterpart', { file: `${w}/pairs/${f}` });
  for (const [f, func, signature] of [['p/src/a.cpp', 'twice', 'int twice(int x) {'], ['p/src/lost.c', 'sum', 'int sum(int a,\n int b)\n{'], ['p/src/lost.c', 'more', ''], ['p/include/a.hpp', 'a::b'], ['q/x/e.c', 'solo', 'void solo(void)'], ['q/x/d.c', '']]) { const p = { file: `${w}/pairs/${f}`, func, signature }; const r = await ask('project.testFor', p); await ask('project.testFor', p); if (r.file) show(r.file); }
  show(`${w}/pairs/p/CMakeLists.txt`);

  // libraries
  for (const lang of ['c', 'cpp', 'rust']) await ask('libs.list', { lang });
  const lists = put(`${w}/libs/CMakeLists.txt`, 'project(x)\nadd_executable(one a.cpp)\n  add_library( two STATIC b.cpp)\n\n\n'), root = path.dirname(lists);
  await ask('libs.addCmake', { root, id: 'fmt' }); for (const id of ['fmt', 'json', 'cjson', 'raylib', 'fmt', 'none']) await ask('libs.addCmake', { root, id, target: 'one' }); show(lists);
  put(lists, 'add_executable(one a.cpp)'); await ask('libs.addCmake', { root, id: 'catch2' }); show(lists); await ask('libs.addCmake', { root: `${w}/none`, id: 'fmt' });
  await ask('libs.searchCrates', { q: 'a;b' }); await ask('libs.searchCrates', {}); await ask('libs.addCrate', { root, add: '--help' }); await ask('libs.addCrate', { root, add: '' });

  // the security lab
  const source = '#include <stdio.h>\n#include <string.h>\nint loud(const char *s) { char b[16]; strcpy(b, s); return puts(b); }\nint main(int c, char **v) { return loud(v[c-1]); }\n';
  await ask('security.compare', { source, lang: 'c' }); await ask('security.compare', { source: '#include <iostream>\nstruct A { void f(int) { std::cout << 1; } }; int main() { A().f(2); }\n', lang: 'cpp' });
  const made = path.join(HOME, '.local/share/cpp-path-workbench/hardening');
  for (const v of ['off', 'hardened']) for (const what of ['overview', 'sections', 'symbols', 'strings', 'disasm']) await ask('security.inspect', { exe: `${made}/prog-${v}`, what });
  await ask('security.inspect', { exe: `${made}/prog-default`, what: 'disasm', symbol: 'main' }); await ask('security.inspect', { exe: `${made}/prog-default`, what: 'disasm', symbol: 'nope' }); await ask('security.inspect', { exe: `${made}/prog-default`, what: 'x' });
  await ask('security.compare', { source: 'nope', lang: 'c' });
  await ask('security.checksec', { exe: lists }); await ask('security.checksec', { exe: `${w}/none` });
  const alone = put(`${w}/sec/one.c`, source); await c.call('cmake.run', { file: alone }); await ask('security.binaries', { file: alone }); await ask('security.binaries', { file: null });
  await ask('security.checksec', { exe: `${w}/sec/one` }); const cert = await ask('security.cert', { file: alone }); assert.ok(cert.problems.length);
  put(`${w}/sec/text.h`, 'int len(const char *s);\n'); const lib = put(`${w}/sec/text.c`, '#include "text.h"\nint len(const char *s) { return s[0] == 33 && s[1] == 33 ? *(volatile int *)8 : 1; }\n');
  for (const [func, signature] of [['len', 'int len(const char *s) {'], ['len', ''], ['a::raw', 'void raw(const uint8_t *d, size_t n)'], ['raw2', 'void raw2(const char *d, size_t n)'], ['other', 'int other(int a, struct x *b)'], ['', '']]) { const r = await ask('security.fuzzTemplate', { file: lib, func, signature }); if (r.file) show(r.file); }
  await ask('security.fuzzTemplate', { file: `${w}/sec/none.cpp`, func: 'x::y', signature: 'int y(std::string s) {' }); show(`${w}/sec/fuzz_x_y.cpp`);
  for (const f of ['raw2', 'other', 'a_raw']) fs.rmSync(`${w}/sec/fuzz_${f}.c`);
  const ran = await ask('security.fuzz', { file: `${w}/sec/fuzz_len.c`, seconds: 5 }); await ask('security.fuzz', { file: alone }); await ask('security.fuzz', { source: 'int LLVMFuzzerTestOneInput(', lang: 'c' });
  await new Promise((r) => setTimeout(r, 7000));
  const found = await c.call('security.crashes', { file: `${w}/sec/fuzz_len.c` }); got.push(['make', ['crashes'], ran.ok && found.crashes.length > 0 && found.crashes.every((x) => /^0000 {2}/.test(x.hex) && x.kind === 'crash')]);
  await ask('security.crashes', { source: '', lang: 'cpp' });
  for (const page of ['printf', '3 strlen', '-H x', '', 'no-such-page']) await ask('man.page', { page });

  // the memory view
  for (const [lang, src, input] of [
    ['c', '#include <stdio.h>\n#include <stdlib.h>\nstruct p { int x; char *name; };\nstatic void bump(int *x) {\n    *x += 1;\n}\nint main(void) {\n    int a[3] = {1, 2, 3}, n = 4, *mid = &a[1], *none = NULL;\n    const char *word = "hi \\"you\\"";\n    struct p one = { 1, "é" };\n    struct p *heap = malloc(sizeof *heap);\n    void *any = heap; void (*f)(int *) = bump;\n    *heap = one;\n    f(&n);\n    printf("%d %s\\n", n, word);\n    free(heap);\n    return 3 + *mid - *mid;\n}\n'],
    ['cpp', '#include <vector>\n#include <string>\nint main() {\n    std::vector<int> v{1, 2};\n    std::string s = "x";\n    int &r = v[0];\n    for (int i = 0; i < 2; i++) {\n        r += i;\n    }\n    return 0;\n}\n'],
    ['c', '#include <stdio.h>\nint main(void) {\n    int n = 0;\n    scanf("%d", &n);\n    int *p = 0;\n    *p = n;\n    return 0;\n}\n', '42\n'],
    ['c', 'int main(void) {\n    int s = 0;\n    for (int i = 0; i < 400; i++)\n        s += i;\n    return 0;\n}\n'], ['c', 'nope'],
  ]) await ask('memviz.trace', { lang, source: src, input });
  for (const t of await c.call('pty.list')) await c.call('pty.close', { id: t.id });
  return got;
}

// One backend's answers to everything in one part of it
async function side(name, part) {
  const start = name === 'node' ? node.startServer : rust.startServer;
  if (part !== 'window') {
    const w = world('world'), c = await connect(start);
    const got = await (part === 'learning' ? learning : making)(c, w);
    await c.close();
    return JSON.stringify(got).split(path.basename(HOME)).join('HOME');
  }
  const w = world('world');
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
  answers.push(...await builds(c, w));
  fs.rmSync(SETTINGS);
  answers.push(['mode of run.sh', null, fs.statSync(path.join(w, 'code/run.sh')).mode, fs.statSync(path.join(w, 'copy/run.sh')).mode]);
  for (const t of await terminals(c, w)) answers.push(['terminal', ...t]);
  answers.push(...await debug(c, w));
  if (name === 'rust') {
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
  return JSON.stringify(answers).split(path.basename(HOME)).join('HOME');
}

// The two backends at the same time, each in a process and a home of its own
(async () => {
  if (process.argv[2]) {
    fs.writeFileSync(process.argv[4], await side(process.argv[2], process.argv[3]));
    fs.rmSync(HOME, { recursive: true, force: true });
    process.exit(0);
  }
  const only = process.env.PARITY_ONLY;
  const part = (name, of) => new Promise((resolve, reject) => {
    if (only && only !== of) { resolve([]); return; }
    const out = path.join(HOME, `${name}-${of}.json`);
    require('child_process').spawn(process.execPath, [__filename, name, of, out], { stdio: 'inherit' })
      .on('close', (code) => (code ? reject(new Error(`the ${name} side stopped (${code})`)) : resolve(JSON.parse(fs.readFileSync(out, 'utf8')))));
  });
  const one = async (name) => (await Promise.all([part(name, 'window'), part(name, 'learning'), part(name, 'making')])).flat();
  const both = [one('node'), one('rust')];
  let bad = only ? 0 : await programs();
  const said = await Promise.all(both);
  if (!only) bad += parsers();
  let same = 0;
  said[0].forEach((n, i) => {
    if (/^(build|learn|make)$/.test(n[0])) said[1][i] = common(said[1][i], n);
    // a tool that writes to both streams at once: half lines in any order
    const letters = (x) => x[0] === 'build told' && x[3] && [...x[3].join('')].sort().join('');
    if (letters(n) && letters(n) === letters(said[1][i])) said[1][i][3] = n[3];
    try { assert.deepStrictEqual(said[1][i], n); same++; } catch (e) { bad++; console.log(`  FAIL  ${n[0]} ${JSON.stringify(n[1])}\n${e.message.split('\n').slice(0, 30).join('\n')}`); }
  });
  console.log(`parity: ${same}/${said[0].length} answers the same from Node and Rust`);
  fs.rmSync(HOME, { recursive: true, force: true });
  process.exit(bad ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
