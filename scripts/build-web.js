#!/usr/bin/env node
// Bundles web/src into web/dist/app.js and web/app.css (+ xterm's CSS) into
// web/dist/app.css, and copies the VGA font next to them; and has make/ compile
// the part that's Rust (page/) into web/dist/page. npm run build.

const path = require('path');
const fs = require('fs');
const crypto = require('crypto');
const { spawnSync } = require('child_process');
const esbuild = require('esbuild');
const { env } = require('./rust');

const root = path.join(__dirname, '..');
const web = path.join(root, 'web');
const dist = path.join(web, 'dist');
const watch = process.argv.includes('--watch');

fs.mkdirSync(path.join(dist, 'fonts'), { recursive: true });

// The font: from the app's own copy, or the vault's _code/fonts if you have it.
const fontSrc = [path.join(web, 'fonts', 'KernelPathVGA.ttf')].find((p) => fs.existsSync(p));
if (fontSrc) fs.copyFileSync(fontSrc, path.join(dist, 'fonts', 'KernelPathVGA.ttf'));
else console.warn('warning: web/fonts/KernelPathVGA.ttf is missing; the retro themes will use DejaVu Sans Mono');

function css() {
  const xterm = fs.readFileSync(require.resolve('@xterm/xterm/css/xterm.css'), 'utf8');
  const app = fs.readFileSync(path.join(web, 'app.css'), 'utf8');
  fs.writeFileSync(path.join(dist, 'app.css'), `/* xterm.js */\n${xterm}\n/* app */\n${app}`);
}

const opts = {
  entryPoints: [path.join(web, 'src', 'main.js')],
  bundle: true, format: 'esm', target: 'chrome120', outfile: path.join(dist, 'app.js'),
  external: ['./page/page.js'],          // Rust: loaded as it is
  sourcemap: true, minify: !watch, legalComments: 'linked', logLevel: 'info',
  // @replit/codemirror-emacs marks its own key-binding setup calls as
  // /* @__PURE__ */, so a tree-shaking bundler deletes them and C-e, C-n,
  // C-f... silently stop working. Ignore those annotations.
  ignoreAnnotations: true,
};

// The Rust part. Where Rust can't make WebAssembly (OpenBSD's packages), it's
// the one GitHub compiled, fetched again when page/ has changed.
async function rustPart() {
  const to = path.join(dist, 'page');
  const there = fs.existsSync(path.join(to, 'page_bg.wasm'));
  const ask = (cmd, ...args) => spawnSync(cmd, args, { env, encoding: 'utf8' });
  if (ask('cargo', '--version').error && there) return;   // no Rust here any more: what was built before still works
  const lib = ask('rustc', '--print', 'target-libdir', '--target', 'wasm32-unknown-unknown');
  const able = (lib.status === 0 && fs.existsSync(lib.stdout.trim())) || ask('rustup', '--version').status === 0;
  if (able) {
    const r = spawnSync('cargo', ['run', '--release', '--quiet', '--manifest-path', path.join(root, 'make', 'Cargo.toml'), '--', to], { cwd: root, stdio: 'inherit', env });
    if (r.status !== 0) throw new Error('the Rust part of the page wasn\'t built (see above)');
    return;
  }
  const src = path.join(root, 'page', 'src');
  const hash = crypto.createHash('sha256');
  for (const f of fs.readdirSync(src).sort()) hash.update(f).update(fs.readFileSync(path.join(src, f)));
  const now = hash.digest('hex'), mark = path.join(to, 'fetched-for');
  if (there && fs.existsSync(mark) && fs.readFileSync(mark, 'utf8') === now) return;
  console.log('This Rust can\'t make WebAssembly: fetching the page GitHub compiled...');
  const res = await fetch('https://github.com/mcfez216/workbench/releases/download/windows-build/page.tar.gz').catch((e) => ({ ok: false, status: e.message }));
  if (!res.ok) {
    if (there) { console.log(`It couldn't be fetched (${res.status}): using the one that's here`); return; }
    throw new Error(`the page couldn't be fetched (${res.status}), and compiling it needs Rust from https://rustup.rs`);
  }
  const file = path.join(dist, 'page.tar.gz');
  fs.writeFileSync(file, Buffer.from(await res.arrayBuffer()));
  fs.mkdirSync(to, { recursive: true });
  if (spawnSync('tar', ['-xzf', file, '-C', to], { stdio: 'inherit' }).status !== 0) throw new Error('the page that was fetched couldn\'t be unpacked');
  fs.rmSync(file);
  fs.writeFileSync(mark, now);
}

(async () => {
  css();
  await rustPart();
  if (watch) {
    const ctx = await esbuild.context(opts);
    await ctx.watch();
    fs.watch(path.join(web, 'app.css'), css);
    console.log('watching web/src and web/app.css');
  } else {
    await esbuild.build(opts);
  }
})().catch((e) => { console.error(e); process.exit(1); });
