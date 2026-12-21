'use strict';
// Tool output, line by line, into a Problems list. parse.js does it here;
// behind the Rust backend, backend/src/parse.rs does, over the pipe.
//
//   const p = openParser(cwd, { source });
//   p.line('main.cpp:3:5: error: ...');
//   await p.problems();      so far (more lines may follow)
//   await p.end();           all of them

const { OutputParser } = require('./parse');

let ask = null;       // (method, params) => Promise: set by bridge.js
let nextId = 1;
const BATCH = 2000;   // lines sent at a time, so a chatty program's don't pile up

function openParser(cwd, { source } = {}) {
  if (!ask) {
    const p = new OutputParser(cwd, { source });
    const problems = async () => p.problems;
    return { line: (l) => p.line(l), problems, end: problems };
  }
  const id = nextId++;
  let lines = [];
  const feed = (want, end) => {
    const sent = lines;
    lines = [];
    return ask('parse.feed', { id, cwd, source, lines: sent, want, end });
  };
  return {
    line(l) { if (lines.push(l) >= BATCH) feed(false, false).catch((e) => console.error(`problems: ${e.message}`)); },
    problems: () => feed(true, false),
    end: () => feed(true, true),
  };
}

module.exports = { openParser, useRust: (fn) => { ask = fn; } };
