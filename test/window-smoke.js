'use strict';
// The Rust window (window/) as you'd use it: opened on a virtual screen, and
// used with a real keyboard. What it did is checked from outside.
//   node test/window-smoke.js [screenshot-dir]
// Needs xvfb, openbox, xdotool (and imagemagick for the screenshots).

const { spawn, spawnSync, execFileSync } = require('child_process');
const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');

const shots = process.argv[2] || null;
if (!process.env.CPW_IN_XVFB) {
  const missing = ['xvfb-run', 'openbox', 'xdotool'].filter((p) => spawnSync('which', [p]).status !== 0);
  if (missing.length) { console.log(`window: ${missing.join(', ')} not installed, skipped`); process.exit(0); }
  const r = spawnSync('xvfb-run', ['-a', '-s', '-screen 0 1500x950x24', process.execPath, __filename, ...process.argv.slice(2)], { stdio: 'inherit', env: { ...process.env, CPW_IN_XVFB: '1' } });
  process.exit(r.status === null ? 1 : r.status);
}

const { WINDOW } = require('../scripts/rust');
if (!fs.existsSync(WINDOW)) { console.log('window: not built (npm run rust build), skipped'); process.exit(0); }

const home = fs.mkdtempSync(path.join(os.tmpdir(), 'mhde-window-'));
const work = path.join(home, 'work');
const opened = path.join(home, 'opened');
const bin = path.join(home, 'bin');
for (const d of [work, bin, path.join(home, '.config', 'cpp-path-workbench')]) fs.mkdirSync(d, { recursive: true });
fs.writeFileSync(path.join(work, 'notes.txt'), 'first\n');
fs.writeFileSync(path.join(home, '.config', 'cpp-path-workbench', 'config.json'), JSON.stringify({ workspace: work, keymap: 'standard' }));
// what a link would open, written down instead
for (const b of ['xdg-open', 'wslview', 'gio', 'gnome-open', 'kde-open']) fs.writeFileSync(path.join(bin, b), `#!/bin/sh\necho "$@" >> '${opened}'\n`, { mode: 0o755 });
const env = { ...process.env, HOME: home, XDG_DATA_HOME: '', XDG_CONFIG_HOME: '', PATH: `${bin}:${process.env.PATH}`, SHELL: '/bin/bash' };

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, fn, ms = 15000) {
  for (const end = Date.now() + ms; ;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error(`waited ${ms / 1000} s for ${what}`);
    await wait(100);
  }
}
const xdo = (...args) => { const r = spawnSync('xdotool', args, { encoding: 'utf8' }); return r.status === 0 ? r.stdout.trim() : ''; };
const windows = (name) => xdo('search', '--onlyvisible', '--name', name).split('\n').filter(Boolean);
const key = async (...k) => { xdo('key', ...k); await wait(300); };
const type = async (text) => { xdo('type', '--delay', '15', text); await wait(300); };
const command = async (name) => { await key('ctrl+shift+p'); await type(name); await key('Return'); };
const shot = (name) => { if (shots) spawnSync('import', ['-window', 'root', path.join(shots, `window-${name}.png`)]); };
const running = (pid) => { try { return !/^State:\s+Z/m.test(fs.readFileSync(`/proc/${pid}/status`, 'utf8')); } catch (e) { return false; } };
// everything a program started, and what those started
function family(pid) {
  const all = execFileSync('ps', ['-eo', 'pid=,ppid='], { encoding: 'utf8' }).trim().split('\n').map((l) => l.trim().split(/\s+/).map(Number));
  const out = [];
  const add = (p) => { for (const [c, parent] of all) if (parent === p) { out.push(c); add(c); } };
  add(pid);
  return out;
}

const started = [];
async function start(...args) {
  const app = spawn(WINDOW, args, { env, stdio: ['ignore', 'inherit', 'pipe'] });
  app.said = '';
  app.stderr.on('data', (d) => { app.said += d; });
  started.push(app);
  app.id = await until('the window', () => windows('^McFez')[0], 25000);
  return app;
}
const text = () => fs.readFileSync(path.join(work, 'notes.txt'), 'utf8');
const stateFile = () => { try { return fs.readFileSync(path.join(home, '.local', 'share', 'cpp-path-workbench', 'state.json'), 'utf8'); } catch (e) { return ''; } };

let failed = 0;
async function step(name, fn) {
  try { await fn(); console.log(`  ok    ${name}`); } catch (e) { failed++; console.log(`  FAIL  ${name}\n        ${e.message}`); shot(`failed-${failed}`); }
}

(async () => {
  const wm = spawn('openbox', [], { stdio: 'ignore' });
  let app = await start();
  let kids = [];
  await wait(3000);

  await step('the window has the app in it, from the Rust backend', async () => {
    kids = family(app.pid);
    const names = kids.map((p) => { try { return fs.readFileSync(`/proc/${p}/cmdline`, 'utf8').split('\0')[0]; } catch (e) { return ''; } });
    assert.ok(names.some((n) => /mhde-backend$/.test(n)), names.join(' '));
    shot('1-start');
  });
  await step('F11 fills the screen, and again puts it back', async () => {
    const size = () => (/Geometry: (\S+)/.exec(xdo('getwindowgeometry', app.id)) || [])[1];
    const before = size();
    await key('F11');
    await until('full screen', () => size() === '1500x950', 5000);
    await key('F11');
    await until('the old size', () => size() === before, 5000);
  });
  await step('a file opens, takes typing, copies and pastes, and saves', async () => {
    await key('ctrl+p'); await type('notes.txt'); await wait(700); await key('Return'); await wait(1000);
    await key('ctrl+End'); await type('second');
    await key('shift+Home'); await key('ctrl+c'); await key('End'); await key('ctrl+v');
    await key('ctrl+s');
    await until('the file', () => text() === 'first\nsecondsecond', 5000).catch(() => assert.strictEqual(text(), 'first\nsecondsecond'));
    shot('2-editor');
  });
  await step('a terminal opens and runs what you type', async () => {
    await command('new terminal'); await wait(2500);
    await type('echo $((6*7)) > from-terminal'); await key('Return');
    await until('the terminal\'s file', () => fs.existsSync(path.join(work, 'from-terminal')), 5000);
    shot('3-terminal');
  });
  await step('a link opens outside the app', async () => {
    await command('look it up'); await wait(1000);
    await type('zzzz'); await wait(700);          // nothing by that name: a link to cppreference's search
    shot('4-link');
    xdo('mousemove', '404', '235', 'click', '1');
    await until('the browser', () => fs.existsSync(opened), 6000);
    assert.match(fs.readFileSync(opened, 'utf8'), /^https:\/\/\S+\n/);
    assert.strictEqual(windows('^McFez').length, 1);
  });
  await step('Music has a window of its own, once, with its own cookies', async () => {
    await command('Music'); await until('its window', () => windows('YouTube Music')[0], 8000);
    await wait(500);
    shot('5-music');
    xdo('windowactivate', '--sync', app.id); await wait(300);
    await command('Music'); await wait(1000);
    assert.strictEqual(windows('YouTube Music').length, 1);
    const data = path.join(home, '.local', 'share', 'cpp-path-workbench', 'window');
    assert.ok(fs.existsSync(path.join(data, 'app')) && fs.existsSync(path.join(data, 'music')));
    xdo('windowactivate', '--sync', windows('YouTube Music')[0]);
    await key('alt+F4');
    await until('only the app to be left', () => windows('YouTube Music').length === 0 && windows('^McFez').length === 1, 5000);
    xdo('windowactivate', '--sync', app.id); await wait(300);
  });
  await step('starting it again shows the window that\'s open', async () => {
    xdo('windowminimize', app.id);
    await until('it to be away', () => windows('^McFez').length === 0, 5000);
    const again = spawnSync(WINDOW, [], { env, timeout: 10000 });
    assert.strictEqual(again.status, 0);
    await until('it to come back', () => windows('^McFez').length === 1, 5000);
    xdo('windowactivate', '--sync', app.id); await wait(500);
  });
  await step('closing it with unsaved changes asks, and Escape goes on editing', async () => {
    await key('ctrl+p'); await type('notes.txt'); await wait(700); await key('Return'); await wait(700);
    await key('ctrl+End'); await type(' third');
    await key('alt+F4'); await wait(1000);
    shot('6-unsaved');
    await wait(4000);                               // longer than it waits for a page that doesn't answer
    assert.ok(running(app.pid), 'it closed with the question on the screen');
    await key('Escape'); await wait(500);
    assert.ok(running(app.pid));
    assert.strictEqual(text(), 'first\nsecondsecond', 'nothing was saved behind your back');
  });
  await step('Save all and quit saves, quits, and leaves nothing running', async () => {
    kids = family(app.pid);
    assert.ok(kids.length >= 4, `only ${kids.length} processes`);
    await key('alt+F4'); await wait(800); await key('Return');
    await until('it to close', () => !running(app.pid), 12000);
    assert.strictEqual(text(), 'first\nsecondsecond third');
    assert.match(stateFile(), /where\.lastSeen/);
    await until('what it started to stop', () => !kids.some(running), 5000);
  });
  await step('when the window is killed, the backend goes too', async () => {
    app = await start(); await wait(2000);
    kids = family(app.pid);
    app.kill('SIGKILL');
    await until('what it started to stop', () => !kids.some(running), 12000);
  });
  await step('when the backend can\'t start, the window says why, and closes', async () => {
    env.MHDE_BACKEND_BIN = '/bin/false';
    app = await start(); await wait(1500);
    shot('7-problem');
    xdo('windowactivate', '--sync', app.id); await key('alt+F4');
    await until('it to close', () => !running(app.pid), 5000);
  });

  for (const a of started) if (running(a.pid)) a.kill('SIGKILL');
  wm.kill();
  if (failed) console.log(started.map((a) => a.said).join('').slice(-2000));
  await wait(300);
  if (failed) console.log(`(test home kept: ${home})`); else fs.rmSync(home, { recursive: true, force: true });
  console.log(failed ? `window: ${failed} failed` : 'window: all passed');
  process.exit(failed ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
