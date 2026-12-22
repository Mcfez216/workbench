'use strict';
// Which backend to start: this folder's (Node, the default), or the Rust one
// in backend/ with MHDE_BACKEND=rust. Both speak the same messages, so the
// window can't tell. See "The Rust backend" in the README.

const { spawn } = require('child_process');
const fs = require('fs');
const path = require('path');

const ROOT = path.join(__dirname, '..');
const RUST = process.env.MHDE_BACKEND === 'rust';

function binary() {
  if (process.env.MHDE_BACKEND_BIN) return process.env.MHDE_BACKEND_BIN;
  const file = process.platform === 'win32' ? 'mhde-backend.exe' : 'mhde-backend';
  // the one built last, so that you never run (or test) an old one
  const built = ['release', 'debug'].map((kind) => path.join(ROOT, 'backend', 'target', kind, file)).filter((p) => fs.existsSync(p));
  if (built.length) return built.sort((a, b) => fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs)[0];
  throw new Error('The Rust backend isn\'t built yet: run "npm run rust build"');
}

// The command that starts a backend for a browser: [program, arguments]
function command() {
  return RUST ? [binary(), ['--root', ROOT, '--node', process.execPath]] : [process.execPath, [path.join(__dirname, 'index.js'), '--web']];
}

// The same as index.js's startServer, with the Rust program behind it
function startRust({ port = 0 } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(binary(), ['--root', ROOT, '--node', process.execPath, '--port', String(port), '--child'], {
      stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true,
    });
    let gone = false;
    const exited = new Promise((r) => child.on('close', (code) => { gone = true; r(code); }));
    child.on('error', (e) => reject(new Error(`The Rust backend couldn't start: ${e.message}`)));
    exited.then((code) => reject(new Error(`The Rust backend stopped while starting (exit code ${code})`)));
    child.stdin.on('error', () => { /* it has already gone */ });
    // its first line says where it is
    require('readline').createInterface({ input: child.stdout }).once('line', (line) => {
      let s;
      try { s = JSON.parse(line); } catch (e) { return reject(new Error(`The Rust backend said: ${line}`)); }
      resolve({ ...s, close: () => { if (!gone) child.stdin.end(); return exited; } });   // it saves, stops Node's half, and exits
    });
  });
}

module.exports = RUST
  ? { startServer: startRust, command, binary, api: { onExit: [] } }
  : { startServer: (o) => require('./index').startServer(o), command, binary, get api() { return require('./index').api; } };
