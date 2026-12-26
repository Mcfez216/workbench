#!/usr/bin/env node
'use strict';
// The licence texts of every Rust crate in the backend, the window and the page, in one
// file, to go with the compiled programs.
//   node scripts/rust-licenses.js <file> [target, such as x86_64-pc-windows-gnu]
const { execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');

const [out, wanted] = process.argv.slice(2);
if (!out) { console.error('node scripts/rust-licenses.js <file> [target]'); process.exit(1); }
const crates = new Map();
for (const [part, target] of [['backend', wanted], ['window', wanted], ['page', 'wasm32-unknown-unknown']]) {
  const args = ['metadata', '--format-version', '1', '--locked', '--manifest-path', path.join(__dirname, '..', part, 'Cargo.toml'), ...(target ? ['--filter-platform', target] : [])];
  const meta = JSON.parse(execFileSync('cargo', args, { encoding: 'utf8', maxBuffer: 256 * 1024 * 1024, stdio: ['ignore', 'pipe', 'inherit'] }));
  const used = new Set(meta.resolve.nodes.map((n) => n.id));
  for (const p of meta.packages) if (p.source && used.has(p.id)) crates.set(`${p.name} ${p.version}`, p);
}
const text = ['The Rust crates in mhde.exe, mhde-backend.exe and the page (page_bg.wasm), and their licences.',
  'The Rust standard library is in them too: MIT OR Apache-2.0, https://github.com/rust-lang/rust', ''];
for (const [name, p] of [...crates].sort(([a], [b]) => (a < b ? -1 : 1))) {
  const dir = path.dirname(p.manifest_path);
  text.push('='.repeat(78), `${name}   ${p.license || p.license_file || '(see its page)'}   ${p.repository || ''}`, '');
  for (const f of fs.readdirSync(dir).filter((n) => /^(licen[cs]e|copying|notice|copyright)/i.test(n)).sort()) {
    if (fs.statSync(path.join(dir, f)).isFile()) text.push(`--- ${f}`, fs.readFileSync(path.join(dir, f), 'utf8').replace(/\r/g, '').trim(), '');
  }
}
fs.writeFileSync(out, text.join('\n') + '\n');
console.log(`${crates.size} crates' licences in ${out}`);
