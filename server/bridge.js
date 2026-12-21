'use strict';
// The Node half of the app when the Rust backend (backend/) is in front.
//
// Rust has the port, the token and the windows, and answers the methods that
// have been moved to it. Everything else comes here, over this process's own
// stdin and stdout: one JSON message per line, the same messages as on the
// WebSocket. There is no second port, so nothing else can connect to it.

// Electron runs as Node for this process; the programs it starts shouldn't be
delete process.env.ELECTRON_RUN_AS_NODE;

// stdout belongs to the messages: anything a module logs goes to stderr
const out = process.stdout;
console.log = console.info = console.debug = console.error;

const { attachPipe, api } = require('./index');

const receive = attachPipe((line) => out.write(line + '\n'));

// The other way round: this half asks Rust to do something that has moved.
//   {"ask": 3, "m": "parse.feed", "p": {...}}  ->  {"answer": 3, "r": ...} or {"answer": 3, "e": "..."}
const asked = new Map();
let nextAsk = 1;
require('./problems').useRust((m, p) => new Promise((resolve, reject) => {
  const ask = nextAsk++;
  asked.set(ask, { resolve, reject });
  out.write(JSON.stringify({ ask, m, p }) + '\n');
}));
function incoming(line) {
  if (!line.startsWith('{"answer":')) return receive(line);
  const msg = JSON.parse(line);
  const a = asked.get(msg.answer);
  asked.delete(msg.answer);
  if ('e' in msg) a.reject(new Error(msg.e)); else a.resolve(msg.r);
}

let stopping = false;
function stop() {
  if (stopping) return;
  stopping = true;
  for (const fn of api.onExit) { try { fn(); } catch (e) { /* stopping anyway */ } }
  process.exit(0);
}

require('readline').createInterface({ input: process.stdin, crlfDelay: Infinity })
  .on('line', incoming)
  .on('close', stop);        // Rust closed the pipe, or is gone
process.on('SIGINT', stop);
process.on('SIGTERM', stop);
out.on('error', stop);

out.write('{"ready":true}\n');
