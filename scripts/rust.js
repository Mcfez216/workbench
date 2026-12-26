'use strict';
// Compiles MHDE (Rust: the backend in backend/, its window in window/) and
// starts it, from npm:
//   npm run rust build    compile both
//   npm start             bring them up to date, and open the app
//   npm run web           the same, for a browser: prints its address
//   npm run rust test     cargo test, npm test's tests, and the window used on a
//                         virtual screen (Linux)
const { spawnSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const ROOT = path.join(__dirname, '..');
const WIN = process.platform === 'win32';
const OUT = path.join(ROOT, 'window', 'target', 'release');
const WINDOW = path.join(OUT, WIN ? 'mhde.exe' : 'mhde');
const env = { ...process.env };
// a desktop launcher doesn't read your shell's files, where rustup puts this
const CARGO = path.join(process.env.CARGO_HOME || path.join(os.homedir(), '.cargo'), 'bin');
const PATH = Object.keys(env).find((k) => k.toUpperCase() === 'PATH') || 'PATH';
if (fs.existsSync(CARGO)) env[PATH] = [env[PATH], CARGO].filter(Boolean).join(path.delimiter);

// { ok, code, missing }: nothing here decides to stop
function attempt(cmd, args, options = {}) {
  const r = spawnSync(cmd, args, { cwd: ROOT, stdio: 'inherit', env, ...options });
  return { ok: r.status === 0, code: r.status === null ? 1 : r.status, missing: !!(r.error && r.error.code === 'ENOENT') };
}
function run(cmd, args) {
  const r = attempt(cmd, args);
  if (r.missing) console.error(`${cmd} isn't installed (or not on PATH)`);
  if (!r.ok) process.exit(r.code);
}
const cargoArgs = (what, crate) => [what, '--release', '--manifest-path', path.join(crate, 'Cargo.toml')];
const node = (...file) => run(process.execPath, [path.join(ROOT, ...file)]);

// The backend that was built last, so that you never run (or test) an old one
function backend() {
  if (process.env.MHDE_BACKEND_BIN) return process.env.MHDE_BACKEND_BIN;
  const built = ['release', 'debug'].map((kind) => path.join(ROOT, 'backend', 'target', kind, WIN ? 'mhde-backend.exe' : 'mhde-backend')).filter((p) => fs.existsSync(p));
  if (!built.length) throw new Error('MHDE isn\'t compiled yet: run "npm run rust build"');
  return built.sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
}

// Why the window can't be compiled here, or null
function windowProblem() {
  if (WIN) return null;
  if (process.platform !== 'linux') return 'it\'s for Windows and Linux so far';
  if (attempt('pkg-config', ['--exists', 'webkit2gtk-4.1'], { stdio: 'ignore' }).ok) return null;
  return 'it needs WebKitGTK: sudo apt install libwebkit2gtk-4.1-dev pkg-config (Fedora: webkit2gtk4.1-devel, Arch: webkit2gtk-4.1)';
}

// build/webview2-com-sys-HASH/out/x64, or build/webview2-com-sys/HASH/out/x64
// (newer Cargos). The newest, if several versions were built.
function webviewLoader(built, arch) {
  const found = [];
  for (const d of fs.readdirSync(built).filter((n) => n.startsWith('webview2-com-sys'))) {
    for (const sub of ['.', ...fs.readdirSync(path.join(built, d))]) {
      const f = path.join(built, d, sub, 'out', arch, 'WebView2Loader.dll');
      if (fs.existsSync(f)) found.push(f);
    }
  }
  return found.sort((x, y) => fs.statSync(y).mtimeMs - fs.statSync(x).mtimeMs)[0];
}

function buildWindow() {
  const problem = windowProblem();
  if (problem) { console.log(`The Rust window wasn't built: ${problem}`); return false; }
  if (!attempt('cargo', cargoArgs('build', 'window')).ok) { console.error('The Rust window didn\'t compile (see above)'); return false; }
  if (WIN) {
    // Microsoft's small loader for WebView2 (it comes with the webview2-com-sys
    // crate) has to be next to the program
    const built = path.join(OUT, 'build');
    const dll = webviewLoader(built, process.arch === 'arm64' ? 'arm64' : 'x64');
    if (!dll) { console.error('WebView2Loader.dll wasn\'t where the build puts it'); return false; }
    const to = path.join(OUT, 'WebView2Loader.dll');
    // left alone when it's the same: a window that's open has it in use
    if (!fs.existsSync(to) || !fs.readFileSync(to).equals(fs.readFileSync(dll))) fs.copyFileSync(dll, to);
  }
  return true;
}

// The window, brought up to date first (a moment, when nothing changed)
function start() {
  const first = !fs.existsSync(WINDOW);
  if (first) console.log('Compiling MHDE: a few minutes, only the first time...');
  // CPW_APP_WINDOW=1 opens a browser's window anywhere (backend/src/browser.rs),
  // which is what OpenBSD, FreeBSD and macOS always get
  const own = !process.env.CPW_APP_WINDOW;
  const built = attempt('cargo', cargoArgs('build', 'backend'));
  if (!built.ok && !built.missing) process.exit(built.code);
  if (built.missing) {
    // no Rust here (any more): what was built before still works
    try { backend(); } catch (e) { console.error('MHDE is made with Rust, which isn\'t installed (or not on PATH): https://rustup.rs'); process.exit(1); }
  }
  const window = own && (built.missing ? !first : buildWindow());
  node('scripts', 'build-web.js');
  if (window) return run(WINDOW, ['--root', ROOT]);
  if (own) console.log('Opening MHDE in a browser window instead.');
  return run(backend(), ['--root', ROOT, '--window']);
}

function main(what) {
  if (!['build', 'start', 'web', 'test'].includes(what)) { console.error('npm run rust build | start | web | test'); process.exit(1); }
  if (what === 'start') return start();
  if (what === 'test') { run('cargo', cargoArgs('test', 'backend')); run('cargo', cargoArgs('test', 'page')); }
  run('cargo', cargoArgs('build', 'backend'));
  const haveWindow = what !== 'web' && buildWindow();
  if (what === 'build') { if (!haveWindow) process.exitCode = 3; return undefined; }   // 3: the backend is fine, the window isn't there
  node('scripts', 'build-web.js');
  if (what === 'web') { run(backend(), ['--root', ROOT]); }
  if (what === 'test') { node('test', 'run-all.js'); if (haveWindow) { run('cargo', cargoArgs('test', 'window')); node('test', 'window-smoke.js'); } }
  return undefined;
}

module.exports = { ROOT, WINDOW, env, backend, webviewLoader };
if (require.main === module) main(process.argv[2] || 'build');
