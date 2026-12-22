'use strict';
// Running programs: every compiler, build tool, test program and judge case
// goes through here. Behind the Rust backend, backend/src/run.rs does it.
//
//   stream(...)   output as it comes, to the Build panel and the Problems list
//   capture(...)  stdout and stderr kept apart, and timed (judge, build tracks)
//
// A time limit has to end everything the program started, not only the
// program: a child left behind keeps the output open and we'd wait for it. So
// each program gets a process group of its own, and the group is stopped.

const { spawn } = require('child_process');
const os = require('os');
const { OutputParser } = require('./parse');

const WIN = process.platform === 'win32';
const MB = 1024 * 1024;
const MAX_TEXT = 4 * MB;      // more output than this is neither shown nor kept
const LINGER_MS = 2000;       // after stopping a program: how long its output may stay open

let ask = null;               // (method, params, onPart) => Promise: set by bridge.js
let api = null;
let nextRun = 1;
const runs = new Map();       // runId -> stop(signal)

// Start a program and see it to its end. got('out' | 'err', text) as it
// writes. Resolves { code, signal, ms, timedOut } or { error }.
function execute(runId, { cmd, args, cwd, env, input, timeoutMs }, got, onTimeout = () => {}) {
  return new Promise((resolve) => {
    const started = process.hrtime.bigint();
    let child, limit, linger, timedOut = false, over = false;
    const finish = (r) => {
      if (over) return;
      over = true;
      clearTimeout(limit);
      clearTimeout(linger);
      runs.delete(runId);
      resolve({ ...r, timedOut, ms: Number(process.hrtime.bigint() - started) / 1e6 });
    };
    try { child = spawn(cmd, args, { cwd, env, detached: !WIN, windowsHide: true }); } catch (error) { return finish({ error }); }
    const stop = (signal) => {
      try { if (WIN) child.kill(signal); else process.kill(-child.pid, signal); } catch (e) { /* already gone */ }
      if (signal === 'SIGKILL') linger = linger || setTimeout(() => { child.stdout.destroy(); child.stderr.destroy(); finish({ code: child.exitCode, signal: child.signalCode || 'SIGKILL' }); }, LINGER_MS);
    };
    child.on('error', (error) => finish({ error }));
    if (!child.pid) return;                  // the error event follows
    runs.set(runId, stop);
    // (setEncoding: a character cut in two by the pipe is put back together)
    child.stdout.setEncoding('utf8').on('data', (t) => { if (!over) got('out', t); });
    child.stderr.setEncoding('utf8').on('data', (t) => { if (!over) got('err', t); });
    child.stdin.on('error', () => { /* it didn't read it all */ });
    child.stdin.end(input || '');
    if (timeoutMs) limit = setTimeout(() => { timedOut = true; onTimeout(); stop('SIGKILL'); }, timeoutMs);
    child.on('close', (code, signal) => finish({ code, signal }));
  });
}

// { runId, code, problems, title, output }. A signal gives code 128 + its number.
async function stream({ cmd, args, cwd, title, env, source, input, quiet, onLine, timeoutMs, hint }) {
  env = { ...process.env, LC_ALL: 'C', ...env };
  if (ask) return ask('run.stream', { cmd, args, cwd, title, env, source, input, quiet: !!quiet, lines: !!onLine, timeoutMs, hint }, (lines) => lines.forEach(onLine));

  const runId = String(nextRun++);
  const parser = new OutputParser(cwd, { source });
  const partial = { out: '', err: '' };
  let output = '', full = false;
  if (!quiet) api.broadcast('build.start', { runId, title, command: [cmd, ...args].join(' '), cwd });
  const show = (text) => { output += text; if (!quiet) api.broadcast('build.output', { runId, text }); };
  const onText = (which, text) => {
    if (output.length < MAX_TEXT) show(text);
    else if (!full) { full = true; show('\n[a lot of output: the rest isn\'t shown]\n'); }
    const lines = (partial[which] + text).split('\n');
    partial[which] = lines.pop();
    for (const line of lines) { parser.line(line); if (onLine) onLine(line); }
    if (partial[which].length > MB) { parser.line(partial[which]); partial[which] = ''; }
  };
  const r = await execute(runId, { cmd, args, cwd, env, input, timeoutMs }, onText,
    () => show(`\n[stopped after ${Math.round(timeoutMs / 1000)} s: an endless loop?]\n`));
  if (r.error) show(`\n${cmd}: ${r.error.code === 'ENOENT' ? `not installed (${hint})` : r.error.message}\n`);
  for (const last of [partial.out, partial.err]) if (last) { parser.line(last); if (onLine) onLine(last); }
  const code = r.error ? 127 : r.signal ? 128 + (os.constants.signals[r.signal] || 0) : r.code;
  const result = { runId, code, problems: parser.problems, title };
  if (!quiet) api.broadcast('build.done', result);
  return { ...result, output };
}

// { code, signal, out, err, ms, timedOut, tooMuch } or { error }. Output
// past maxOut or maxErr is dropped; stopWhenFull ends the program instead.
async function capture({ cmd, args = [], cwd, env, input, timeoutMs, maxOut = 8 * MB, maxErr = 8 * MB, stopWhenFull = false }) {
  env = { ...process.env, ...env };
  if (ask) {
    const r = await ask('run.capture', { cmd, args, cwd, env, input, timeoutMs, maxOut, maxErr, stopWhenFull });
    const name = r.signal && Object.keys(os.constants.signals).find((k) => os.constants.signals[k] === r.signal);
    return { ...r, signal: name || null };
  }
  const runId = `capture-${nextRun++}`;
  const text = { out: '', err: '' }, max = { out: maxOut, err: maxErr };
  let tooMuch = false;
  const r = await execute(runId, { cmd, args, cwd, env, input, timeoutMs }, (which, t) => {
    const room = max[which] - text[which].length;
    text[which] += t.slice(0, room);
    if (t.length > room && which === 'out' && !tooMuch) { tooMuch = true; if (stopWhenFull) runs.get(runId)('SIGKILL'); }
  });
  if (r.error) return { code: 127, signal: null, ...text, ms: 0, timedOut: false, tooMuch, error: r.error.message };
  return { code: r.code, signal: r.signal, ...text, ms: r.ms, timedOut: r.timedOut, tooMuch, error: null };
}

function cancel({ runId }) {
  const stop = runs.get(String(runId));
  if (stop) stop('SIGTERM');
  return !!stop;
}

function init(a) {
  api = a;
  a.register('build.cancel', cancel);
  a.onExit.push(() => { for (const stop of runs.values()) stop('SIGKILL'); });
}

module.exports = { init, stream, capture, useRust: (fn) => { ask = fn; } };
