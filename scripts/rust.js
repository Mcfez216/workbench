'use strict';
// The Rust backend (backend/), from npm:
//   npm run rust build    compile it
//   npm run rust start    the app, with the Rust backend
//   npm run rust web      the same in a browser
//   npm run rust test     cargo test, then npm test's tests against it
const { spawnSync } = require('child_process');
const path = require('path');

const ROOT = path.join(__dirname, '..');
const what = process.argv[2] || 'build';
const env = { ...process.env, MHDE_BACKEND: 'rust' };
function run(cmd, args) {
  const r = spawnSync(cmd, args, { cwd: ROOT, stdio: 'inherit', env });
  if (r.error) { console.error(r.error.code === 'ENOENT' ? `${cmd} isn't installed (or not on PATH)` : r.error.message); process.exit(1); }
  if (r.status) process.exit(r.status);
}
const cargo = (...args) => run('cargo', [...args, '--release', '--manifest-path', path.join('backend', 'Cargo.toml')]);
const node = (...file) => run(process.execPath, [path.join(ROOT, ...file)]);

if (!['build', 'start', 'web', 'test'].includes(what)) { console.error('npm run rust build | start | web | test'); process.exit(1); }
if (what === 'test') cargo('test');
cargo('build');
if (what !== 'build') node('scripts', 'build-web.js');
if (what === 'start') node('scripts', 'start.js');
if (what === 'web') run(...(process.env.MHDE_BACKEND = 'rust', require('../server/launch').command()));
if (what === 'test') { node('test', 'parity.js'); node('test', 'run-all.js'); }
