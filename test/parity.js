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

const { connect } = require('./client');
const node = require('../server/index');
const rust = require('../server/launch');

// Two folders with the same things in them, one for each backend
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
  ['app.info', {}], ['files.counterpart', { file: `${w}/code/main.c` }],
];

// What may differ: the folder's name, and when files were written
function plain(v, w) {
  const text = JSON.stringify(v, (k, x) => (k === 'mtime' ? typeof x : x)).split(path.basename(w)).join('WORLD');
  // ripgrep searches on several threads: its files come in any order
  return Array.isArray(v) && v[0] && v[0].line ? JSON.parse(text).sort((a, b) => JSON.stringify(a) < JSON.stringify(b) ? -1 : 1) : JSON.parse(text);
}

(async () => {
  const said = [];
  for (const [name, start] of [['node-side', node.startServer], ['rust-side', rust.startServer]]) {
    const w = world(name);
    const c = await connect(start);
    const answers = [];
    for (const [m, p] of questions(w)) {
      answers.push([m, plain(p, w), plain(await c.call(m, p).catch((e) => ({ error: e.message })), w)]);
    }
    answers.push(['mode of run.sh', null, fs.statSync(path.join(w, 'code/run.sh')).mode, fs.statSync(path.join(w, 'copy/run.sh')).mode]);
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
  let bad = 0;
  said[0].forEach((n, i) => {
    try { assert.deepStrictEqual(said[1][i], n); } catch (e) { bad++; console.log(`  FAIL  ${n[0]} ${JSON.stringify(n[1])}\n${e.message.split('\n').slice(0, 30).join('\n')}`); }
  });
  console.log(`parity: ${said[0].length - bad}/${said[0].length} answers the same from Node and Rust`);
  fs.rmSync(HOME, { recursive: true, force: true });
  process.exit(bad ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
