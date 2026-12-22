'use strict';
// MHDE as the Windows installer leaves it: opened from its Start menu shortcut
// and used through WebView2's own debugging port. Run on GitHub's Windows
// machine by .github/workflows/windows.yml; on a PC it would write into your
// real settings, so it asks for CI=true.
//   node test/windows-app.js [screenshot-dir]

const { spawn, spawnSync, execFileSync } = require('child_process');
const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');

if (process.platform !== 'win32' || !process.env.CI) { console.log('windows-app: only for a throwaway Windows machine (CI), skipped'); process.exit(0); }
const { chromium } = require('playwright-core');

const shots = path.resolve(process.argv[2] || 'shots');
const PORT = 9333;
const work = path.join(os.homedir(), 'mhde-test');
const conf = path.join(os.homedir(), '.config', 'cpp-path-workbench');
const data = path.join(os.homedir(), '.local', 'share', 'cpp-path-workbench', 'window');
for (const d of [shots, work, conf]) fs.mkdirSync(d, { recursive: true });
fs.writeFileSync(path.join(conf, 'config.json'), JSON.stringify({ workspace: work, keymap: 'standard' }));
fs.writeFileSync(path.join(work, 'notes.txt'), 'first\n');
fs.writeFileSync(path.join(work, 'hello.cpp'), `#include <fstream>
#include <iostream>

int main() {
    int total = 0;
    for (int i = 1; i <= 3; ++i) {
        total += i;
    }
    std::ofstream("ran.txt") << "total " << total;
    std::cout << "total " << total << "\\n";
}
`);

fs.writeFileSync(path.join(work, 'spin.c'), '#include <stdio.h>\nint main(void)\n{\n    puts("spinning");\n    fflush(stdout);\n    for (volatile unsigned n = 0;; n++) {}\n}\n');
fs.writeFileSync(path.join(work, 'slow.cpp'), '#include <cmath>\n#include <iostream>\n\ndouble slow(int n) {\n    double x = 0;\n    for (int i = 0; i < n; ++i)\n        x += std::sin(i) * std::cos(x);\n    return x;\n}\n\nint main() {\n    std::cout << slow(30000000) << "\\n";\n}\n');

const ps = (script) => execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], { encoding: 'utf8' }).trim();
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, fn, ms = 20000) {
  for (const end = Date.now() + ms; ;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error(`waited ${ms / 1000} s for ${what}`);
    await wait(250);
  }
}
const running = () => ps('Get-CimInstance Win32_Process | Where-Object { $_.Name -in "mhde.exe","mhde-backend.exe" } | ForEach-Object { $_.Name }').split(/\s+/).filter(Boolean);
// every visible window's title
const windows = () => ps(`Add-Type 'using System;using System.Text;using System.Collections.Generic;using System.Runtime.InteropServices;public class W{delegate bool P(IntPtr h,IntPtr l);[DllImport("user32.dll")]static extern bool EnumWindows(P p,IntPtr l);[DllImport("user32.dll")]static extern bool IsWindowVisible(IntPtr h);[DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern int GetWindowText(IntPtr h,StringBuilder s,int n);public static string All(){var r=new List<string>();EnumWindows((h,l)=>{if(IsWindowVisible(h)){var s=new StringBuilder(200);GetWindowText(h,s,200);r.Add(s.ToString());}return true;},IntPtr.Zero);return String.Join("|",r);}}'; [W]::All()`);
const stopAll = () => spawnSync('taskkill', ['/F', '/IM', 'mhde.exe', '/IM', 'mhde-backend.exe']);
const read = (f) => { try { return fs.readFileSync(f, 'utf8'); } catch (e) { return ''; } };

// GitHub shows these beside the run
const note = (kind, title, text) => console.log(`::${kind} title=${title.replace(/[:,\r\n]/g, ' ')}::${text.replace(/%/g, '%25').replace(/\r/g, '').replace(/\n/g, '%0A').slice(0, 3500)}`);

// It crashed: once more, with names in it, under gdb
function crashTrace(app) {
  const target = path.join(os.tmpdir(), 'mhde-named');
  const tools = path.join(app, '..', 'tools');
  const env = { ...process.env, CARGO_TARGET_DIR: target, CARGO_PROFILE_RELEASE_STRIP: 'none', CARGO_PROFILE_RELEASE_DEBUG: 'line-tables-only', CARGO_HOME: path.join(tools, 'cargo'), RUSTUP_HOME: path.join(tools, 'rustup'), PATH: [...['llvm-mingw', 'w64devkit', 'cargo'].map((t) => path.join(tools, t, 'bin')), process.env.PATH].join(';') };
  spawnSync('cargo', ['build', '--release', '--manifest-path', path.join(app, 'window', 'Cargo.toml')], { env, stdio: 'inherit' });
  const out = path.join(target, 'release');
  fs.copyFileSync(path.join(app, 'window', 'target', 'release', 'WebView2Loader.dll'), path.join(out, 'WebView2Loader.dll'));
  const lines = [];
  const port = `--remote-debugging-port=${PORT + 1}`;
  for (const [name, exe, args] of [['installed', path.join(app, 'window', 'target', 'release', 'mhde.exe'), ''], ['installed + port', path.join(app, 'window', 'target', 'release', 'mhde.exe'), port], ['named', path.join(out, 'mhde.exe'), ''], ['named + port', path.join(out, 'mhde.exe'), port]]) {
    const r = spawnSync(exe, ['--root', app], { cwd: app, encoding: 'utf8', timeout: 10000, env: { ...process.env, RUST_BACKTRACE: '1', ...(args ? { WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: args } : {}) } });
    lines.push(`${name}: ${r.error ? r.error.code : r.status === null ? r.signal : r.status.toString(16)} ${(r.stderr || '').slice(0, 300)}`);
    stopAll();
  }
  note('error', 'ways to start it', lines.join('\n'));
  note('error', 'crash records', ps('Get-WinEvent -FilterHashtable @{LogName="Application"; Id=1000} -MaxEvents 3 -ErrorAction SilentlyContinue | ForEach-Object { $_.Message }') || '(none)');
  const log = path.join(target, 'gdb.txt');
  spawnSync('gdb', ['-batch', '-ex', 'set confirm off', '-ex', `set logging file ${log.replace(/\\/g, '/')}`, '-ex', 'set logging enabled on', '-ex', 'run', '-ex', 'bt 40', '-ex', 'x/3i $pc', '-ex', 'info registers', '--args', path.join(out, 'mhde.exe'), '--root', app], { env: { ...env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: port }, stdio: 'ignore', timeout: 40000 });
  note('error', 'the crash', read(log).split('\n').filter((l) => !/^\[New Thread|^\[Thread|^warning: /.test(l)).join('\n').slice(-3500) || '(gdb said nothing)');
}

(async () => {
  const link = ps('$l = Get-ChildItem "$([Environment]::GetFolderPath("Programs"))" -Recurse -Filter "McFez*.lnk" | Select-Object -First 1; $s = (New-Object -ComObject WScript.Shell).CreateShortcut($l.FullName); $s.TargetPath + "|" + $s.Arguments + "|" + $s.WorkingDirectory');
  const [program, args, dir] = link.split('|');
  console.log(`shortcut: ${link}`);
  assert.match(program, /\\mhde\.exe$/, 'the shortcut opens the Rust window');
  assert.strictEqual(args, '');

  // the way in for the test: Windows' own policy for one program's web view
  // (WebView2 takes no notice of its environment variable when run as administrator)
  for (const hive of ['HKLM', 'HKCU']) execFileSync('reg', ['add', `${hive}\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments`, '/v', 'mhde.exe', '/t', 'REG_SZ', '/d', `--remote-debugging-port=${PORT}`, '/f']);
  const app = spawn(program, [], { cwd: dir, stdio: 'ignore' });
  let ended = null;
  app.on('exit', (c) => { ended = c; });

  let failed = 0;
  let page = null;
  const pass = [];
  const step = async (name, fn) => {
    try { await fn(); console.log(`  ok    ${name}`); pass.push(name); } catch (e) {
      failed++;
      console.log(`  FAIL  ${name}\n${e.message}`);
      let seen = '';
      if (page) {
        seen = await Promise.race([page.evaluate(() => document.body.innerText), wait(4000).then(() => '(the page didn\'t answer)')]).catch((x) => x.message);
        await page.screenshot({ path: path.join(shots, `failed-${failed}.png`), timeout: 5000 }).catch(() => {});
      }
      note('error', name, `${e.message}\n--- on the page:\n${seen.replace(/\n+/g, '\n').slice(-1500)}`);
    }
  };
  const shot = (name) => page.screenshot({ path: path.join(shots, `${name}.png`) });
  const command = async (title) => {
    await page.keyboard.press('Control+Shift+p');
    await page.waitForSelector('.dialog input');
    await page.locator('.dialog input').fill(title);
    await until(`"${title}" to come first`, async () => (await page.locator('.dialog [aria-selected="true"], .dialog .sel').first().innerText().catch(() => '')).includes(title), 10000);
    await page.keyboard.press('Enter');
  };
  const open = async (file) => {
    // out of the terminal first: there, Ctrl+P is the shell's
    await page.locator('.tab.active').first().click();
    await page.keyboard.press('Control+p');
    await page.waitForSelector('.dialog input');
    await page.locator('.dialog input').fill(file);
    await wait(1000);
    await page.keyboard.press('Enter');
    await page.waitForFunction((f) => document.querySelector('.tab.active')?.innerText.includes(f), file, { timeout: 15000 });
    await page.locator('.tab-page.active .cm-content').click();
  };

  await step('the window opens with the app in it', async () => {
    let why = '';
    const browser = await until('WebView2', () => {
      if (ended !== null) throw new Error(`mhde.exe stopped (exit ${ended})`);
      return chromium.connectOverCDP(`http://127.0.0.1:${PORT}`, { timeout: 15000 }).catch((e) => { why = e.message; return null; });
    }, 60000).catch((e) => { throw new Error(`${e.message}\n${why}`); });
    page = await until('the page', () => browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().startsWith('http://127.0.0.1')), 30000);
    page.on('pageerror', (e) => note('warning', 'error in the page', e.message));
    await page.waitForSelector('.menubar-item', { timeout: 30000 });
    assert.ok(await page.evaluate(() => !!window.mhdeWindow));
    assert.match(ps('(Get-Process mhde).MainWindowTitle'), /McFez's HomeBrew/);
    await wait(1500);
    await shot('1-start');
  });
  if (!page) {
    note('error', 'what it said', `start.log:\n${read(path.join(data, 'start.log'))}\nbackend.log:\n${read(path.join(data, 'backend.log'))}\nrunning: ${running()}`);
    if (ended > 255) crashTrace(dir);
    else {
      const web = ps('Get-CimInstance Win32_Process -Filter "Name=\'msedgewebview2.exe\'" | ForEach-Object { $_.CommandLine }').split('\n').map((l) => l.trim().slice(0, 900));
      const answer = await fetch(`http://127.0.0.1:${PORT}/json/list`).then((r) => r.text(), (e) => `${e.message}: ${e.cause && e.cause.code}`);
      note('error', 'the web view', `windows: ${windows()}\nport ${PORT}: ${answer.slice(0, 600)}\nWebView2: ${ps('(Get-ChildItem "${env:ProgramFiles(x86)}\\Microsoft\\EdgeWebView\\Application" -ErrorAction SilentlyContinue).Name -join " "')}\n${web.length} processes\n${web.slice(0, 2).join('\n')}`);
    }
    stopAll();
    process.exit(1);
  }

  await step('a file opens, takes typing and saves', async () => {
    await open('notes.txt');
    await page.keyboard.press('Control+End'); await page.keyboard.type('second'); await page.keyboard.press('Control+s');
    await until('the file', () => read(path.join(work, 'notes.txt')) === 'first\nsecond', 8000);
  });
  await step('a terminal runs what you type', async () => {
    await page.keyboard.press('F5'); await wait(5000);
    await page.keyboard.type('echo $((6*7)) > from-terminal\r');
    await until('the terminal\'s file', () => read(path.join(work, 'from-terminal')).trim() === '42', 15000);
    await shot('2-terminal');
  });
  await step('Ctrl+F9 compiles a C++ program and runs it', async () => {
    await open('hello.cpp');
    await page.keyboard.press('Control+F9');
    await until('the program', () => read(path.join(work, 'ran.txt')) === 'total 6', 90000);
    await wait(1000);
    await shot('3-run');
  });
  await step('Stop ends an endless loop, and what it printed stays', async () => {
    await open('spin.c');
    await page.keyboard.press('Control+F9');
    await page.waitForFunction(() => [...document.querySelectorAll('.term-host')].some((x) => /spinning/.test(x.innerText)), null, { timeout: 60000 });
    await page.locator('[data-cmd="build.stop"].running').click();
    await page.waitForSelector('[data-cmd="build.stop"]:disabled', { timeout: 15000 });
    await shot('3-stop');
  });
  await step('the profiler finds the slow line', async () => {
    await open('slow.cpp');
    await page.keyboard.press('Alt+F10');
    await page.waitForSelector('.dialog input:focus');
    await page.keyboard.press('Enter');
    await page.waitForSelector('.prof-row', { timeout: 120000 });
    await shot('3-profiler');
    const first = await page.locator('.prof-row').first().innerText();
    assert.ok(/slow\.cpp:[67]/.test(first), first);
  });
  await step('the sandbox: AddressSanitizer\'s report turns the line red', async () => {
    await page.keyboard.press('F4');
    await page.waitForSelector('.tab-page.active[data-kind="sandbox"] .cm-editor');
    await page.selectOption('.tab-page.active select', { label: 'Break it: use after free (ASan)' });
    await page.keyboard.press('Control+F9');
    await page.waitForSelector('.tab-page.active[data-kind="sandbox"] .cm-runtimeLine', { timeout: 90000 });
    await shot('4-sandbox');
  });
  await step('the debugger stops at a breakpoint, shows the variables, and goes on', async () => {
    await open('hello.cpp');
    await page.keyboard.press('Control+Home');
    for (let i = 0; i < 6; i++) await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Control+F8');
    await page.waitForSelector('.tab-page.active .cm-bp-dot', { timeout: 5000 });
    await page.keyboard.press('Control+Shift+D');
    await page.waitForFunction(() => /Stopped at a breakpoint/.test(document.querySelector('.dbg-state')?.innerText || ''), null, { timeout: 120000 });
    await page.waitForFunction(() => /total\s+0/.test(document.querySelector('.dbg-vars')?.innerText || ''), null, { timeout: 15000 });
    await shot('5-debugger');
    await page.keyboard.press('F5');
    await page.waitForFunction(() => /total\s+1/.test(document.querySelector('.dbg-vars')?.innerText || ''), null, { timeout: 30000 });
    await page.keyboard.press('Shift+F5');
    await page.waitForFunction(() => !/Stopped at/.test(document.querySelector('.dbg-state')?.innerText || ''), null, { timeout: 15000 });
  });
  await step('Music opens in its own window, and says what it is', async () => {
    await command('Music');
    await until('its web view\'s own folder', () => fs.existsSync(path.join(data, 'music')), 15000);
    await wait(6000);
    assert.strictEqual(ended, null, 'the app stopped');
    const titles = windows();
    assert.match(titles, /YouTube Music/);
  });
  await step('starting it again doesn\'t open a second one', async () => {
    const again = spawnSync(program, [], { cwd: dir, timeout: 15000 });
    assert.strictEqual(again.status, 0);
    assert.strictEqual(running().filter((n) => n === 'mhde.exe').length, 1);
  });
  await step('closing it with unsaved changes asks; Save all and quit saves and leaves nothing running', async () => {
    await open('notes.txt');
    await page.keyboard.press('Control+End'); await page.keyboard.type(' third');
    // Alt+F4's message, to the app's window and not Music's
    ps(`Add-Type 'using System;using System.Runtime.InteropServices;public class C{[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern IntPtr FindWindow(string c,string t);[DllImport("user32.dll")]public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);}'; $h=[C]::FindWindow([NullString]::Value,"McFez's HomeBrew Development Environment (MHDE)"); if ($h -eq 0) { throw "no window" }; [void][C]::PostMessage($h,0x10,0,0)`);
    await page.waitForSelector('.dialog button:has-text("Save all and quit")', { timeout: 8000 });
    await shot('6-unsaved');
    await page.locator('.dialog button', { hasText: 'Save all and quit' }).click();
    await until('it to close', () => ended !== null, 15000);
    assert.strictEqual(read(path.join(work, 'notes.txt')), 'first\nsecond third');
    await until('what it started to stop', () => running().length === 0, 10000).catch(() => assert.deepStrictEqual(running(), []));
  });

  if (process.env.UPDATE_ZIP) await step('Check for updates finds a newer one, installs it and opens it again', async () => {
    // the same download, said to be newer, from a server of our own
    const zip = fs.readFileSync(process.env.UPDATE_ZIP);
    const mine = JSON.parse(read(path.join(dir, 'build.json')));
    const latest = { commit: 'f'.repeat(40), date: mine.date + 60, size: zip.length, sha256: require('crypto').createHash('sha256').update(zip).digest('hex'), changes: [{ commit: 'f'.repeat(40), text: 'A change to test with' }, { commit: mine.commit, text: 'What you have' }] };
    const server = require('http').createServer((req, res) => res.end(req.url === '/latest.json' ? JSON.stringify(latest) : zip)).listen(0, '127.0.0.1');
    await new Promise((r) => server.once('listening', r));
    const born = fs.statSync(path.join(dir, 'build.json')).birthtimeMs;
    spawn(program, [], { cwd: dir, stdio: 'ignore', env: { ...process.env, MHDE_UPDATE_URL: `http://127.0.0.1:${server.address().port}` } });
    const attach = () => until('WebView2 again', async () => {
      const b = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`, { timeout: 5000 }).catch(() => null);
      const p = b && b.contexts().flatMap((c) => c.pages()).find((x) => x.url().startsWith('http://127.0.0.1'));
      return p && await p.waitForSelector('.menubar-item', { timeout: 10000 }).then(() => p, () => null);
    }, 60000);
    page = await attach();
    await wait(2000);
    await command('Check for updates');
    await page.waitForSelector('.dialog button:has-text("Update now")', { timeout: 60000 });
    assert.match(await page.locator('.dialog').innerText(), /A change to test with/);
    assert.doesNotMatch(await page.locator('.dialog').innerText(), /What you have/);
    await shot('7-update');
    await page.locator('.dialog button', { hasText: 'Update now' }).click();
    const wentWrong = page.waitForSelector('.update-failed', { timeout: 240000 }).then((e) => e.innerText(), () => '');
    let why = '';
    wentWrong.then((t) => { why = t; });
    await until('the new copy', () => { if (why) throw new Error(`MHDE says: ${why}`); try { return fs.statSync(path.join(dir, 'build.json')).birthtimeMs > born; } catch (e) { return false; } }, 240000).catch(async (e) => {
      const log = read(path.join(dir, '..', 'update.log'));
      throw new Error(`${e.message}; windows: ${windows()}; running: ${running()}; update.log: ${log ? log.slice(-1500) : '(none)'}`);
    });
    server.close();
    await until('it to open again', () => running().includes('mhde.exe'), 60000);
    page = await attach();
  });
  await step('the Start menu\'s other entry opens it in an Edge window, and stops after it\'s closed', async () => {
    stopAll();
    const nodes = () => ps('Get-CimInstance Win32_Process | Where-Object { $_.Name -eq "mhde-backend.exe" } | ForEach-Object { $_.Name }').split(/\s+/).filter(Boolean);
    ps('Invoke-Item (Get-ChildItem "$([Environment]::GetFolderPath("Programs"))" -Recurse -Filter "MHDE in an Edge window.lnk" | Select-Object -First 1).FullName');
    const edge = () => ps('Get-Process msedge -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match "MHDE" } | ForEach-Object { $_.Id }; exit 0');   // 0: none yet isn't an error
    await until('Edge\'s window', edge, 40000).catch((e) => { throw new Error(`${e.message}; windows: ${windows()}; running: ${nodes()}; ${read(path.join(os.homedir(), '.local', 'state', 'cpp-path-workbench', 'window.log')).slice(-1000)}`); });
    await wait(4000);
    ps(`Stop-Process -Force -Id ${edge().split(/\s+/)[0]}`);
    await until('the backend to stop', () => nodes().length === 0, 60000);
  });

  if (failed) note('notice', 'backend.log', read(path.join(data, 'backend.log')).slice(-3000) || '(empty)');
  stopAll();
  note(failed ? 'error' : 'notice', 'MHDE on Windows', `${pass.length} of ${pass.length + failed} steps passed\n${pass.join('\n')}`);
  process.exit(failed ? 1 : 0);
})().catch((e) => { note('error', 'windows-app', e.stack || String(e)); process.exit(1); });
