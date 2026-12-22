// The profiler (backend/src/build/profile.rs): your program runs once, built
// to be fast, and the backend notes where it is about a thousand times a
// second. The panel lists the slowest lines and functions; the editor marks
// each line with its share of the time.

import { call } from './rpc.js';
import { h, toast, clear, prompt } from './ui.js';
import { tabs, panel, command, runCommand, status } from './layout.js';
import { activeEditor, openFile, goTo } from './editor.js';
import { startRun, finishRun, withTarget } from './build.js';
import { showProfile, describe, heat } from './profdeco.js';

let last = null;     // the backend's answer, and sandbox: its language, if it was the sandbox
let el = null;

function apply() {
  const byFile = new Map((last && !last.few ? last.files : []).map((f) => [f.file, f.lines]));
  for (const t of tabs.list) {
    if (!t.view) continue;
    if (t.id === 'sandbox') showProfile(t.view, last && last.sandbox === t.langId && !last.few && last.files[0] ? last.files[0].lines : null);
    else if (t.file) showProfile(t.view, byFile.get(t.file) || null);
  }
}

async function go(file, line) {
  if (last && last.sandbox) { const t = tabs.focus('sandbox') || tabs.get('sandbox'); if (t && t.view) { goTo(t.view, line); t.view.focus(); } return; }
  await openFile(file, { line });
  apply();
}

const ms = (n) => (n >= 1000 ? `${(n / 1000).toFixed(1)} s` : `${Math.round(n)} ms`);
const pct = (n) => (n >= 10 ? `${Math.round(n)}%` : `${n.toFixed(1)}%`);
const short = (f) => f.split('/').pop();

function row({ own, all, title, where, name, file, line, code }) {
  return h('button', { type: 'button', class: 'list-row prof-row', title, onclick: () => go(file, line) },
    h('span', { class: `prof-bar heat-${heat(own)}` }, h('span', { class: 'prof-all', style: `width:${all}%` }), h('span', { class: 'prof-own', style: `width:${own}%` })),
    h('span', { class: 'cov-pct' }, pct(own)), h('span', { class: code ? 'mono prof-code' : '' }, name), h('span', { class: 'muted small prof-where' }, where));
}

function render() {
  if (!el) return;
  clear(el);
  if (!last) {
    el.append(h('p', { class: 'pad muted' }, 'The profiler shows where the time goes. It builds your program the way you\'d ship it (optimised, no sanitizers), runs it once and looks where it is about a thousand times a second: a line that\'s often there is a line that takes long. Measure before you make something faster: it\'s rarely the line you\'d guess. In a loop, take the "for" and the lines in it together: the processor sometimes puts a slow step down to the line next to it.'),
      h('div', { class: 'pad' }, h('button', { class: 'btn', type: 'button', onclick: () => runCommand('profile.run') }, 'Run the profiler')));
    return;
  }
  const again = h('button', { class: 'btn small', type: 'button', onclick: () => runCommand('profile.run') }, 'Run again');
  const drop = h('button', { class: 'btn small', type: 'button', onclick: forget }, 'Clear');
  if (last.few) {
    el.append(h('div', { class: 'cov-head' }, h('span', { class: 'cov-total' }, `${last.target}: too quick to measure`), h('span', { class: 'grow' }), again, drop),
      h('p', { class: 'pad muted' }, last.cpuMs > 0 ? `It used ${ms(last.cpuMs)} of processor time.` : 'It used hardly any processor time.', ' Time spent waiting (for input, a file, a sleep) doesn\'t count. Give it more to do: a bigger input, or the slow part in a loop. A second or so is plenty.'));
    return;
  }
  el.append(h('div', { class: 'cov-head' },
    h('span', { class: 'cov-total' }, `${last.target}: ${ms(last.cpuMs)}`),
    h('span', { class: 'muted small' }, `processor time, ${last.samples} looks at it`, last.tooLong ? ', stopped after 20 s' : last.stopped ? ', until you stopped it' : '', last.elsewhere >= 1 ? `; ${pct(last.elsewhere)} outside your code` : ''),
    h('span', { class: 'grow' }), again, drop));
  const lines = last.files.flatMap((f) => Object.entries(f.lines).map(([n, l]) => ({ ...l, file: f.file, line: +n }))).filter((l) => l.own >= 0.5).sort((a, b) => b.own - a.own).slice(0, 40);
  const col = (title, kids) => h('div', { class: 'prof-col' }, h('div', { class: 'pane-title' }, title), kids);
  const text = last.text || {};
  el.append(h('div', { class: 'prof-cols' },
    col('Slowest lines', lines.map((l) => row({ ...l, title: describe(l), code: true, name: (text[`${l.file}:${l.line}`] || '').trim() || `line ${l.line}`, where: `${short(l.file)}:${l.line}${l.calls && l.calls[0] ? `, in ${l.calls[0][0]}` : ''}` }))),
    col('Slowest functions', last.functions.filter((f) => f.all >= 0.5).map((f) => row({ ...f, name: f.name, where: f.all - f.own >= 0.5 ? `${pct(f.all)} with what it calls` : '', title: `${f.name}: ${pct(f.own)} of the time in it, ${pct(f.all)} with your functions it calls` })))));
}

function forget() { last = null; apply(); render(); status.set('profile', ''); }

async function ask(key) {
  const prev = await call('state.get', { key, fallback: '' });
  const got = await prompt('Profiler: one run of the program', 'What it reads on standard input (leave empty if nothing)', prev, { hint: 'Remembered for this file. Give it enough to do: a second or so says the most.' });
  if (got === null) return null;
  await call('state.set', { key, value: got });
  const input = got.replace(/\\n/g, '\n');
  return input && !input.endsWith('\n') ? `${input}\n` : input;
}

export async function runProfiler() {
  const sb = tabs.active()?.id === 'sandbox' ? tabs.active() : null;
  const t = sb ? null : activeEditor();
  if (!sb && !(t && /\.(c|cc|cpp|cxx|c\+\+|h|hh|hpp|hxx|rs)$/i.test(t.file || ''))) return toast('Open a .c, .cpp or .rs file (or the sandbox) to profile', 'error', 6000);
  const input = await ask(`profile.input:${sb ? `sandbox.${sb.langId}` : t.file}`);
  if (input === null) return;
  let r;
  try {
    if (sb) {
      startRun('Profiler: building with optimisation on, and running');
      r = await call('profile.run', { source: sb.view.state.doc.toString(), lang: sb.langId, compiler: sb.compiler.value, std: sb.std.value, input });
      finishRun({ ...(r.build || r), problems: r.problems || [], stopped: !r.ok && !!(r.build || r).stopped }, 'Profiled', 'Profiler: it doesn\'t build');
    } else r = await withTarget('profile.run', { input });
  } catch (e) { finishRun({ code: 1, problems: [] }, '', 'Profiler: see the message'); return toast(e.message, 'error', 9000); }
  if (!r || !r.ok) return;
  last = { ...r, sandbox: sb ? sb.langId : null };
  last.text = await lineTexts(last, sb);
  apply();
  render();
  panel.show('profiler');
  const top = r.few ? null : r.functions[0];
  status.set('profile', top ? `Slowest: ${top.name} ${pct(top.own)}` : '', { order: 26, side: 'left', title: 'Click for the Profiler panel', onclick: () => panel.show('profiler') });
}

// what's written on the lines the panel lists
async function lineTexts(r, sb) {
  const out = {};
  for (const f of r.files) {
    const wanted = Object.entries(f.lines).filter(([, l]) => l.own >= 0.5).map(([n]) => +n);
    if (!wanted.length) continue;
    const src = sb ? sb.view.state.doc.toString() : await call('files.read', { file: f.file }).then((x) => x.text || '', () => '');
    const lines = src.split('\n');
    for (const n of wanted) out[`${f.file}:${n}`] = lines[n - 1] || '';
  }
  return out;
}

export function initProfiler() {
  panel.add({ id: 'profiler', title: 'Profiler', render(e) { el = h('div', { class: 'coverage' }); e.append(el); render(); } });
  window.addEventListener('cpw-editor-opened', () => setTimeout(apply, 0));
  command('profile.run', 'Profiler: which lines take the time', ['Alt+F10'], runProfiler);
  command('profile.clear', 'Profiler: clear the marks', [], forget);
}
