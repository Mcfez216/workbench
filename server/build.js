'use strict';
// Compiling, running and checking C and C++ outside CMake: the stream every
// tool's output goes through (into the Build panel and the Problems list), a
// single file with gcc/g++ (or clang), gdb and Valgrind on it, running a
// program in a terminal while watching for sanitizer reports, the C / C++
// sandbox and its assembly view, clang-tidy, cppcheck, clang-format, and the
// DOS retro track (Open Watcom + DOSBox-X).
// CMake and CTest are in cmake.js.

const { spawn, execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');
const os = require('os');
const config = require('./config');
const platform = require('./platform');
const pty = require('./pty');
const { openParser } = require('./problems');

let api;
const runs = new Map();
let nextRun = 1;

// ------------------------------------------------------------------ running tools
function execStream({ cmd, args, cwd, title, env, source, input, quiet, onLine, timeoutMs }) {
  const runId = String(nextRun++);
  const parser = openParser(cwd, { source });
  let partial = '';
  let output = '';
  const child = spawn(cmd, args, { cwd, env: { ...process.env, LC_ALL: 'C', ...env } });
  runs.set(runId, child);
  if (!quiet) api.broadcast('build.start', { runId, title, command: [cmd, ...args].join(' '), cwd });
  const onText = (text) => {
    if (!quiet) api.broadcast('build.output', { runId, text });
    if (output.length < 4 * 1024 * 1024) output += text;
    const lines = (partial + text).split('\n');
    partial = lines.pop();
    for (const line of lines) { parser.line(line); if (onLine) onLine(line); }
  };
  child.stdout.on('data', (b) => onText(b.toString('utf8')));
  child.stderr.on('data', (b) => onText(b.toString('utf8')));
  if (input !== undefined) child.stdin.end(input); else child.stdin.end();
  child.stdin.on('error', () => {});
  let timer = null;
  if (timeoutMs) {
    timer = setTimeout(() => { onText(`\n[stopped after ${Math.round(timeoutMs / 1000)} s: an endless loop?]\n`); child.kill('SIGKILL'); }, timeoutMs);
  }
  return new Promise((resolve, reject) => {
    let done = false;
    const finish = async (code) => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      if (partial) { parser.line(partial); if (onLine) onLine(partial); }
      runs.delete(runId);
      const result = { runId, code, problems: await parser.end(), title };
      if (!quiet) api.broadcast('build.done', result);
      resolve({ ...result, output });
    };
    child.on('error', (err) => { onText(`\n${cmd}: ${err.code === 'ENOENT' ? `not installed (${hint(cmd)})` : err.message}\n`); finish(127).catch(reject); });
    child.on('close', (code, signal) => finish(code === null ? 128 + (os.constants.signals[signal] || 0) : code).catch(reject));
  });
}

// "not installed (sudo apt install clang-tidy)": the line for this system
function hint(cmd) {
  const tool = path.basename(cmd);
  if (tool === 'owcc') return 'bash scripts/install-open-watcom.sh, note 0.4';
  return require('./distro').installHint(tool);
}

function cancel({ runId }) {
  const c = runs.get(String(runId));
  if (c) c.kill('SIGTERM');
  return !!c;
}

// (on Windows: ; between folders, and clang finds clang.exe)
function which(cmd, extraDirs = []) { return platform.which(cmd, extraDirs); }

// ------------------------------------------------------------------ running programs
// A program runs in its own terminal tab, so it can read your typing
// (std::cin!). Its output is watched: an AddressSanitizer or UBSan report
// becomes a problem pointing at the line in your code.
// flags: what it was built with. On OpenBSD a "sanitizers on" build runs
// with the strict malloc (MALLOC_OPTIONS=S), which stands in for ASan there.
function runProgram({ cwd, command, title, env, flags }) {
  const shell = platform.shell();
  env = { ...platform.runEnv(flags || []), ...(env || {}) };
  const script = `${command}\nstatus=$?\nprintf '\\n\\033[7m[exited with status %s - press Enter to close]\\033[0m' "$status"\nread -r _`;
  return pty.open({ cwd, title: title || `run: ${command}`, argv: [shell, '-c', script], env }, sanitizerWatch(cwd, title || command));
}

function sanitizerWatch(cwd, title) {
  const parser = openParser(cwd);
  let partial = '';
  let reported = 0;
  const flush = async (last) => {
    const problems = await (last ? parser.end() : parser.problems());
    if (problems.length > reported) {
      if (process.env.CPW_DEBUG) console.error(`[runtime] ${title}: ${problems.length} (was ${reported}) at ${new Date().toISOString()}`);
      reported = problems.length;
      api.broadcast('build.runtime', { title, problems });
    }
  };
  const failed = (e) => console.error(`problems: ${e.message}`);
  return {
    onData(text) {
      const lines = (partial + text).split(/\r?\n/);
      partial = lines.pop();
      for (const l of lines) parser.line(l);
      if (/ABORTING|runtime error|SUMMARY: |RUST_BACKTRACE|panicked at/.test(text)) flush(false).catch(failed);
    },
    onExit() { if (partial) parser.line(partial); flush(true).catch(failed); },
  };
}

// ------------------------------------------------------------------ one file, no CMake
const CXX_EXT = /\.(cpp|cc|cxx|c\+\+|C)$/;
const C_EXT = /\.c$/;
const SOURCE_EXT = /\.(cpp|cc|cxx|c\+\+|C|c)$/;
function outputFor(file) { return platform.exe(file.replace(/\.[^./\\]+$/, '')); }
function isC(file) { return C_EXT.test(file); }

// The compiler and standard for a language, from Settings
const C_COMPILERS = new Set(['gcc', 'clang']);
const C_STDS = new Set(['c89', 'c99', 'c11', 'c17', 'c2x']);
function toolchain(lang, { compiler, std } = {}) {
  const b = config.get().build;
  if (lang === 'c') return { lang, cc: pick(C_COMPILERS, compiler, b.cCompiler || 'gcc'), std: pick(C_STDS, std, b.cStd || 'c17') };
  return { lang: 'cpp', cc: pick(COMPILERS, compiler, b.compiler || 'g++'), std: pick(STDS, std, b.std || 'c++20') };
}
const NO_SANITIZERS = (flags) => flags.filter((f) => !/^-fsanitize/.test(f));

// variant: 'run' (Settings' sandbox flags: warnings + sanitizers),
// 'debug' (the same, -O0 -g), 'valgrind' (no sanitizers: they and valgrind
// don't mix), 'release' (-O2, no sanitizers)
function singleArgs(file, variant = 'run') {
  const cfg = config.get();
  const tc = toolchain(isC(file) ? 'c' : 'cpp');
  let flags = platform.sanitizerFlags([...cfg.build.sandboxFlags], { cc: tc.cc });
  if (variant === 'valgrind') flags = [...NO_SANITIZERS(flags).filter((f) => !/^-O/.test(f)), '-O0', '-g'];
  if (variant === 'debug') flags = [...flags.filter((f) => !/^-O/.test(f)), '-O0', '-g'];
  if (variant === 'release') flags = [...NO_SANITIZERS(flags).filter((f) => !/^-O|^-g$/.test(f)), '-O2'];
  // ThreadSanitizer: data races between threads. It can't share a program
  // with ASan, and wants a little optimisation to keep its reports readable
  if (variant === 'tsan') flags = [...NO_SANITIZERS(flags).filter((f) => !/^-O|^-g$/.test(f)), '-O1', '-g', '-fsanitize=thread'];
  const out = platform.exe(outputFor(file).replace(/\.exe$/i, '') + (variant === 'valgrind' ? '.vg' : variant === 'release' ? '.release' : variant === 'tsan' ? '.tsan' : ''));
  const libs = tc.lang === 'c' ? ['-lm'] : [];
  return { tc, out, flags, args: [`-std=${tc.std}`, ...flags, '-o', out, file, ...libs] };
}

async function buildSingle({ file, variant }) {
  if (!file || !SOURCE_EXT.test(file)) throw new Error('This file is not in a CMake project, and it is not a .c or .cpp file to compile on its own');
  const { tc, out, args: plain, flags } = singleArgs(file, variant);
  // import std; (C++23): the std module first, then the file with it
  let cmd = tc.cc, args = plain, note = '';
  if (tc.lang === 'cpp') {
    let m = null;
    try { m = await require('./modules').prepareAny({ cc: tc.cc, std: tc.std, flags, file }); }
    catch (err) { return moduleFailure(err, file, tc); }
    if (m) { cmd = m.cc; args = [`-std=${m.std}`, ...flags, ...m.args, '-o', out, file, ...m.inputs]; note = m.note; }
  }
  const r = await execStream({ cmd, args, cwd: path.dirname(file), title: `${cmd} ${path.basename(file)}${note ? ` (${note})` : ''}` });
  // exe, not output: execStream's result has the compiler's text in output.
  // With import std;, the window tells clangd this file's real command, so
  // the editor stops underlining the import.
  const clangd = args === plain ? undefined : { file, directory: path.dirname(file), command: [cmd, ...args.filter((a, i) => a !== '-o' && args[i - 1] !== '-o' && !/\.o$/.test(a))] };
  return { ...r, kind: 'single', exe: out, lang: tc.lang, flags, output: undefined, clangd, note: note || undefined };
}

function q(s) { return `'${String(s).replace(/'/g, `'\\''`)}'`; }

// import std; couldn't be set up: one problem on the import line, saying why
function moduleFailure(err, file, tc) {
  let line = 1;
  try { line = fs.readFileSync(file, 'utf8').split('\n').findIndex((l) => /^\s*import\s+std/.test(l)) + 1 || 1; } catch (e) { /* line 1 */ }
  const problem = { file, line, col: 1, severity: 'error', message: err.message.split('\n')[0], source: 'import std', notes: err.message.includes('\n') ? [{ file: '', line: 0, col: 0, severity: 'info', message: err.message.split('\n').slice(1).join(' ').slice(0, 600) }] : [] };
  api.broadcast('build.output', { runId: 'modules', text: `${err.message}\n` });
  return { code: 1, problems: [problem], kind: 'single', exe: null, lang: tc.lang };
}

// gdb on one file, no CMake needed: compiled -O0 -g, stopped at your line
async function debugSingle({ file, line, args = '', prepare = false }) {
  const r = await buildSingle({ file, variant: 'debug' });
  if (r.code !== 0) return { ok: false, ...r, output: undefined };
  // the visual debugger runs gdb itself: it only needs the program
  if (prepare) return { ok: true, ...r, output: undefined, exe: r.exe, cwd: path.dirname(file), gdb: platform.gdb(), mainBreak: 'main', target: path.basename(r.exe), lang: /\.c$/i.test(file) ? 'c' : 'cpp' };
  const stop = line ? `break ${file}:${line}` : 'break main';
  const argv = [platform.gdb(), '-q', '-ex', 'set pagination off', '-ex', stop, '-ex', 'run', '--args', r.exe, ...String(args).split(/\s+/).filter(Boolean)];
  const term = pty.open({ cwd: path.dirname(file), title: `gdb: ${path.basename(r.exe)}`, argv, env: { ASAN_OPTIONS: 'detect_leaks=0' } });
  return { ok: true, ...r, terminal: term, target: path.basename(r.exe), breakpoint: stop.slice(6) };
}

// Valgrind's memcheck: leaks, uninitialised reads and bad frees, the classic
// way (note 4.03's other half). Built without the sanitizers, which can't
// share a process with valgrind.
const VALGRIND = ['valgrind', '--leak-check=full', '--show-leak-kinds=definite,indirect', '--track-origins=yes', '--error-exitcode=99'];
// ThreadSanitizer: for programs with threads. Linux (and WSL) only: there's
// no TSan runtime for OpenBSD or for Windows' toolchains.
function tsanAvailable() {
  if (platform.WIN) throw new Error('ThreadSanitizer isn\'t available on Windows without WSL: use the WSL version for data races (or reason them through with a Mutex)');
  if (platform.BSD) throw new Error('ThreadSanitizer isn\'t available on OpenBSD: try it on Linux or WSL');
}
const TSAN_ENV = { TSAN_OPTIONS: 'second_deadlock_stack=1 history_size=4' };
async function tsanSingle({ file, args = '' }) {
  tsanAvailable();
  const r = await buildSingle({ file, variant: 'tsan' });
  if (r.code !== 0) return { ok: false, ...r, output: undefined };
  const term = runProgram({ cwd: path.dirname(file), command: `${Object.entries(TSAN_ENV).map(([k, v]) => `${k}='${v}' `).join('')}./${q(path.basename(r.exe))} ${args}`.trim(), title: `ThreadSanitizer: ${path.basename(file)}` });
  return { ok: true, ...r, terminal: term, target: path.basename(r.exe) };
}

async function valgrindSingle({ file, args = '' }) {
  if (!which('valgrind')) throw new Error(`Valgrind is not installed (${hint('valgrind')})`);
  const r = await buildSingle({ file, variant: 'valgrind' });
  if (r.code !== 0) return { ok: false, ...r, output: undefined };
  const term = runProgram({ cwd: path.dirname(file), command: `${VALGRIND.join(' ')} ${q(r.exe)} ${args}`.trim(), title: `valgrind: ${path.basename(file)}` });
  return { ok: true, ...r, terminal: term, target: path.basename(r.exe) };
}

// ------------------------------------------------------------------ the sandbox
const COMPILERS = new Set(['g++', 'clang++']);
const STDS = new Set(['c++17', 'c++20', 'c++23']);
const OPTS = new Set(['-O0', '-O1', '-O2', '-O3', '-Os']);
function sandboxDir() { return path.dirname(config.dataPath('sandbox', 'x')); }
function pick(set, v, fallback) { return set.has(v) ? v : fallback; }

// The sandbox has one scratch file per language: scratch.cpp and scratch.c.
function sandboxFileFor(lang) { return path.join(sandboxDir(), lang === 'c' ? 'scratch.c' : 'scratch.cpp'); }

async function sandboxRun({ source, compiler, std, lang = 'cpp', tool }) {
  if (lang === 'rust') return require('./rust').sandboxRun({ source, std, tool });
  const cfg = config.get();
  const dir = sandboxDir();
  const tc = toolchain(lang === 'c' ? 'c' : 'cpp', { compiler, std });
  const file = sandboxFileFor(tc.lang);
  fs.writeFileSync(file, source);
  const vg = tool === 'valgrind';
  const ts = tool === 'tsan';
  if (vg && !which('valgrind')) throw new Error(`Valgrind is not installed (${hint('valgrind')})`);
  if (ts) tsanAvailable();
  const flags = vg ? [...NO_SANITIZERS(cfg.build.sandboxFlags).filter((f) => !/^-O/.test(f)), '-O0', '-g']
    : ts ? [...NO_SANITIZERS(cfg.build.sandboxFlags).filter((f) => !/^-O|^-g$/.test(f)), '-O1', '-g', '-fsanitize=thread']
      : platform.sanitizerFlags(cfg.build.sandboxFlags, { cc: tc.cc });
  const out = path.join(dir, platform.exe(vg ? 'scratch-vg' : ts ? 'scratch-tsan' : 'scratch'));
  const libs = tc.lang === 'c' ? ['-lm'] : [];
  let cmd = tc.cc, args = [`-std=${tc.std}`, ...flags, '-o', out, file, ...libs], note = '';
  if (tc.lang === 'cpp') {
    let m = null;
    try { m = await require('./modules').prepareAny({ cc: tc.cc, std: tc.std, flags, file }); }
    catch (err) { return { ok: false, ...moduleFailure(err, file, tc), file, lang: tc.lang }; }
    if (m) { cmd = m.cc; args = [`-std=${m.std}`, ...flags, ...m.args, '-o', out, file, ...m.inputs]; note = m.note; }
  }
  const res = await execStream({ cmd, args, cwd: dir, title: `sandbox: ${cmd} -std=${args[0].slice(5)}${note ? ` (${note})` : ''}` });
  if (res.code !== 0) return { ok: false, ...res, file, lang: tc.lang, output: undefined };
  const term = runProgram({ cwd: dir, command: vg ? `${VALGRIND.join(' ')} ./scratch-vg` : ts ? `TSAN_OPTIONS='${TSAN_ENV.TSAN_OPTIONS}' ./${path.basename(out)}` : `./${path.basename(out)}`, title: vg ? 'sandbox: valgrind' : ts ? 'sandbox: ThreadSanitizer' : 'sandbox: scratch', flags: ts ? [] : flags });
  return { ok: true, ...res, file, lang: tc.lang, output: undefined, terminal: term };
}

// What the compiler made of it: the assembly, Compiler Explorer style.
// Directives, debug sections and unused labels are dropped, names are
// demangled, and each instruction remembers which source line it came from
// (from the .loc directives -g leaves behind).
async function sandboxAsm({ source, compiler, std, opt, lang = 'cpp' }) {
  if (lang === 'rust') return require('./rust').sandboxAsm({ source, std, opt });
  const dir = sandboxDir();
  const tc = toolchain(lang === 'c' ? 'c' : 'cpp', { compiler, std });
  const name = tc.lang === 'c' ? 'scratch-asm.c' : 'scratch-asm.cpp';
  const file = path.join(dir, name);
  fs.writeFileSync(file, source);
  const o = pick(OPTS, opt, '-O1');
  const r = await execStream({ cmd: tc.cc, args: [`-std=${tc.std}`, o, '-g', '-S', '-masm=intel', '-fno-asynchronous-unwind-tables', '-fno-dwarf2-cfi-asm', '-o', '-', file],
    cwd: dir, title: `asm: ${tc.cc} ${o}`, quiet: true });
  if (r.code !== 0) return { ok: false, problems: r.problems, text: r.output, lines: [] };
  let asm = r.output;
  if (tc.lang === 'cpp') { try { asm = execFileSync('c++filt', [], { input: asm, maxBuffer: 64 * 1024 * 1024 }).toString(); } catch (e) { /* mangled names, then */ } }
  return { ok: true, problems: r.problems, lines: filterAsm(asm, name), flags: `${tc.cc} -std=${tc.std} ${o} -masm=intel` };
}

function filterAsm(text, mainName) {
  const raw = text.split('\n');
  const mainFiles = new Set();
  for (const l of raw) {
    const m = l.match(/^\s*\.file\s+(\d+)\s+"([^"]*)"(?:\s+"([^"]*)")?/);
    if (m && path.basename(m[3] || m[2]) === mainName) mainFiles.add(m[1]);
  }
  // Only code and data sections are worth reading; debug info, unwind
  // tables and notes are skipped (and so are the labels only they use).
  const keep = raw.map(() => false);
  let on = true;
  raw.forEach((l, i) => {
    const sec = l.match(/^\s*\.(section|text|data|bss)\b\s*([^,\s]*)/);
    if (sec) { on = sec[1] !== 'section' || /^\.(text|rodata|data|bss)/.test(sec[2]); return; }
    if (/^\s*\.(pushsection|popsection|previous)\b/.test(l)) return;
    keep[i] = on;
  });
  const used = new Set();
  raw.forEach((l, i) => {
    if (!keep[i] || /^\S.*:\s*$/.test(l)) return;
    if (/^\s*\./.test(l) && !/^\s*\.(string|ascii|long|quad|word|byte|zero|value)\b/.test(l)) return;
    for (const m of l.matchAll(/\.L\w+/g)) used.add(m[0]);
  });
  const out = [];
  let src = 0;
  raw.forEach((l, i) => {
    const loc = l.match(/^\s*\.loc\s+(\d+)\s+(\d+)/);
    if (loc) { src = mainFiles.has(loc[1]) ? +loc[2] : 0; return; }
    if (!keep[i] || /^\s*#/.test(l) || !l.trim()) return;
    const label = l.match(/^([^\s#].*):\s*$/);
    if (label) {
      if (label[1].startsWith('.L') && !used.has(label[1])) return;
      out.push({ text: label[1] + ':', src: 0, label: true });
      return;
    }
    if (/^\s*\.(string|ascii)\b/.test(l)) { out.push({ text: '        ' + l.trim().replace(/\t/g, ' '), src: 0 }); return; }
    if (/^\s*\./.test(l)) return;
    out.push({ text: '        ' + l.trim().replace(/\s+#.*$/, '').replace(/\t/g, ' '), src });
  });
  return out;
}

// ------------------------------------------------------------------ static analysis
const TIDY_CHECKS = '-*,clang-analyzer-*,bugprone-*,-bugprone-easily-swappable-parameters,performance-*,modernize-use-nullptr,modernize-use-override,modernize-loop-convert,cppcoreguidelines-pro-type-member-init,readability-container-size-empty';

function findUp(start, name, stop) {
  for (let d = start; ; d = path.dirname(d)) {
    if (fs.existsSync(path.join(d, name))) return path.join(d, name);
    if (d === stop || path.dirname(d) === d) return null;
  }
}

async function tidy({ file, checks: only }) {
  if (/\.rs$/i.test(file || '')) return require('./rust').clippy({ file });
  const cfg = config.get();
  const cmake = require('./cmake');
  const root = cmake.cmakeRoot(file);
  const db = root ? path.join(cmake.buildDir(root), 'compile_commands.json') : null;
  let inDb = false;
  if (db && fs.existsSync(db)) { try { inDb = fs.readFileSync(db, 'utf8').includes(JSON.stringify(file).slice(1, -1)); } catch (e) { /* no */ } }
  const ownConfig = findUp(path.dirname(file), '.clang-tidy', root || config.HOME);
  const checks = only || cfg.tidy.checks || (ownConfig ? '' : TIDY_CHECKS);
  const std = isC(file) ? toolchain('c').std : (cfg.build.std || 'c++20');
  const args = ['--quiet', ...(checks ? [`--checks=${checks}`] : []), ...(inDb ? ['-p', path.dirname(db), file] : [file, '--', `-std=${std}`, ...(isC(file) ? ['-xc'] : [])])];
  const r = await execStream({ cmd: 'clang-tidy', args, cwd: root || path.dirname(file), title: `clang-tidy ${path.basename(file)}`, source: 'clang-tidy' });
  // clang-tidy also reports the compiler's own errors; and exits 1 only for those
  return { ...r, output: undefined, clean: !r.problems.some((p) => p.file === file) };
}

async function cppcheck({ file }) {
  const cfg = config.get();
  // cppcheck knows up to c++20 and c11 for sure
  const std = isC(file) ? (/^c(89|99)$/.test(toolchain('c').std) ? toolchain('c').std : 'c11') : (cfg.build.std || 'c++20').replace('c++23', 'c++20');
  const args = ['--enable=warning,style,performance,portability', `--std=${std}`, ...(isC(file) || /\.h$/.test(file) && config.get().language === 'c' ? ['--language=c'] : []), '--inline-suppr', '--quiet',
    '--template={file}:{line}:{column}: {severity}: {message} [{id}]', file];
  const r = await execStream({ cmd: 'cppcheck', args, cwd: path.dirname(file), title: `cppcheck ${path.basename(file)}`, source: 'cppcheck' });
  return { ...r, output: undefined, clean: !r.problems.length };
}

// ------------------------------------------------------------------ DOS retro track
function watcomDirs() {
  const dirs = [];
  if (process.env.WATCOM) dirs.push(process.env.WATCOM);
  dirs.push(path.join(config.HOME, 'opt', 'open-watcom-2'), '/opt/watcom', path.join(config.HOME, 'watcom'));
  return dirs;
}
function dosTools() {
  let watcom = null, owcc = which('owcc');
  if (owcc) watcom = process.env.WATCOM || path.dirname(path.dirname(owcc));
  else {
    for (const d of watcomDirs()) {
      const p = path.join(d, 'binl64', 'owcc');
      if (fs.existsSync(p)) { owcc = p; watcom = d; break; }
    }
  }
  return { owcc, watcom, dosbox: which('dosbox-x') };
}

async function dosBuild({ file }) {
  const t = dosTools();
  if (!t.owcc) throw new Error('Open Watcom is not installed. Note 0.4: bash scripts/install-open-watcom.sh');
  const exe = outputFor(file) + '.exe';
  const env = { WATCOM: t.watcom, INCLUDE: path.join(t.watcom, 'h'), PATH: `${path.join(t.watcom, 'binl64')}:${process.env.PATH}` };
  const r = await execStream({ cmd: t.owcc, args: ['-bt=dos', '-o', path.basename(exe), path.basename(file)], cwd: path.dirname(file), env, title: `owcc -bt=dos ${path.basename(file)}` });
  const base = path.basename(exe, '.exe');
  return { ...r, output: undefined, exe, warning: base.length > 8 ? `DOS file names are 8.3: ${path.basename(exe)} will show up as something like ${base.slice(0, 6).toUpperCase()}~1.EXE` : '' };
}

function dosRun({ exe }) {
  const t = dosTools();
  if (!t.dosbox) throw new Error(`DOSBox-X is not installed (note 0.4): ${require('./distro').installHint('dosbox-x')}`);
  if (!fs.existsSync(exe)) throw new Error(`${path.basename(exe)} isn't built yet`);
  // its own window; it outlives this app if you like
  const child = spawn(t.dosbox, [path.basename(exe)], { cwd: path.dirname(exe), detached: true, stdio: 'ignore' });
  child.on('error', () => {});
  child.unref();
  return true;
}

// ------------------------------------------------------------------ formatting
// clang-format on its own, for when clangd is off or still starting: it
// finds the project's .clang-format from the file's folder, like clangd.
function format({ file, text }) {
  if (/\.rs$/i.test(file || '')) return require('./rust').format({ file, text });
  return new Promise((resolve, reject) => {
    const child = spawn('clang-format', [`--assume-filename=${file}`, '--fallback-style=LLVM'], { cwd: path.dirname(file) });
    let out = '', err = '';
    child.stdout.on('data', (b) => { out += b; });
    child.stderr.on('data', (b) => { err += b; });
    child.on('error', (e) => reject(new Error(e.code === 'ENOENT' ? `clang-format is not installed (${hint('clang-format')})` : e.message)));
    child.on('close', (code) => (code === 0 ? resolve({ text: out }) : reject(new Error(err.trim() || `clang-format exited with ${code}`))));
    child.stdin.end(text);
  });
}

// ------------------------------------------------------------------ what's installed
function tools() {
  const names = ['gcc', 'g++', 'clang', 'clang++', 'cmake', 'ctest', 'ninja', 'gdb', ...(platform.BSD ? ['egdb'] : []), 'clangd', 'clang-tidy', 'clang-format', 'cppcheck', 'valgrind', 'git', 'rg'];
  const out = {};
  for (const n of names) out[n] = !!which(n);
  out['secret-tool'] = platform.WIN ? true : !!which('secret-tool');   // Windows keeps passwords with DPAPI
  if (platform.WIN) { out.valgrind = false; out.sh = !!which('sh'); }
  Object.assign(out, require('./rust').tools());
  const dos = dosTools();
  out.owcc = !!dos.owcc; out['dosbox-x'] = !!dos.dosbox;
  return out;
}

function init(a) {
  api = a;
  a.register('build.cancel', cancel);
  a.register('build.single', buildSingle);
  a.register('build.debugSingle', debugSingle);
  a.register('build.valgrind', valgrindSingle);
  a.register('build.tsan', tsanSingle);
  a.register('format.file', format);
  a.register('build.runProgram', (p) => runProgram(p));
  a.register('build.tools', tools);
  // what to install a list of tools with, on this system
  a.register('build.installLine', ({ tools: list }) => {
    const d = require('./distro');
    return { line: d.installLine((list || []).map(d.pkgFor)), packages: Object.fromEntries((list || []).map((t) => [t, d.pkgFor(t)])) };
  });
  a.register('sandbox.run', sandboxRun);
  a.register('sandbox.asm', sandboxAsm);
  a.register('sandbox.dir', () => ({ dir: sandboxDir(), files: { c: sandboxFileFor('c'), cpp: sandboxFileFor('cpp'), rust: require('./rust').sandboxFile() } }));
  a.register('analyze.tidy', tidy);
  a.register('analyze.cppcheck', cppcheck);
  a.register('dos.status', () => { const t = dosTools(); return { owcc: t.owcc, watcom: t.watcom, dosbox: t.dosbox }; });
  a.register('dos.build', dosBuild);
  a.register('dos.run', dosRun);
}

module.exports = { init, tidy, execStream, runProgram, buildSingle, debugSingle, valgrindSingle, tsanSingle, filterAsm, which, hint, toolchain, CXX_EXT, C_EXT, SOURCE_EXT , sandboxDir };
