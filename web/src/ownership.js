// The ownership view (backend/src/build/ownership.rs): every variable of a
// Rust function gets a line down its side, for as long as it owns its value.
// Where the line ends in an arrow the value moved, a striped line is lent out,
// and each step says in words what happened. It's what the compiler itself
// decided, not a guess. When the borrow checker says no, its own notes on the
// lines instead.

import { call } from './rpc.js';
import { h, clear, toast } from './ui.js';
import { tabs, command, runCommand } from './layout.js';
import { activeEditor, openFile, goTo } from './editor.js';
import { highlightToHtml } from './highlight.js';

const SIGN = { created: '●', moved: '→', partly: '→', borrowed: '&', exclusive: '&', copied: '=', cloned: '+', replaced: '~', dropped: '×' };
// which one to show, when a line has several
const FIRST = ['moved', 'partly', 'dropped', 'replaced', 'created', 'cloned', 'exclusive', 'borrowed', 'copied'];
const COLOURS = ['--syn-keyword', '--syn-string', '--syn-function', '--syn-number', '--syn-type', '--syn-preproc'];
const HAS = { owned: 'has its value', moved: 'its value has moved away', partly: 'part of its value has moved away', maybe: 'may have its value or not: it depends which way the program went', '': 'not in use' };

// what's true on a line: the last change at or before it
function stateAt(v, line) {
  let found = null;
  for (const [n, s] of Object.entries(v.states)) { if (+n > line) break; found = s; }
  return line < v.line ? null : found;
}

function legend() {
  const item = (cls, text) => h('span', { class: 'own-key' }, h('span', { class: `own-lane ${cls}` }), text);
  return h('div', { class: 'own-legend muted small' }, item('owned', 'owns it'), item('owned lent-shared', 'lent out (&): look, don\'t change'), item('owned lent-exclusive', 'lent out (&mut): hands off'), item('maybe', 'depends on the way there'), item('ref', 'a borrowed reference in use'),
    h('span', {}, '● gets a value  → moves  & borrowed  = copied  + cloned  ~ replaced  × dropped'));
}

function drawFunction(t, f, lines) {
  const shown = f.variables.map((v, i) => ({ ...v, i, colour: `var(${COLOURS[i % COLOURS.length]})` })).filter((v) => !(t.hideCopies && v.kind === 'copy'));
  if (!shown.length) return null;
  const only = t.only && t.only.name === f.name ? t.only.variable : null;
  const box = h('section', { class: 'own-fn', style: `--lanes:${shown.length};--code:${Math.min(64, Math.max(24, ...lines.slice(f.line - 1, f.end).map((l) => l.length + 2)))}ch` });
  box.append(h('h3', { class: 'own-title' }, f.name));
  const lane = (v, cls, text, title) => h('span', { class: `own-lane ${cls}${only !== null && only !== v.i ? ' dim' : ''}`, style: `--c:${v.colour}`, title }, text);
  const kinds = { owner: 'owns its value', copy: 'a type that\'s copied, never moved', shared: 'a reference: may look', exclusive: 'a reference: may change what it points at' };
  box.append(h('div', { class: 'own-row own-names' }, h('span', {}),
    h('span', { class: 'own-lanes' }, shown.map((v) => h('button', { type: 'button', class: 'own-name' + (only === v.i ? ' on' : '') + (only !== null && only !== v.i ? ' dim' : ''), style: `--c:${v.colour}`, title: `${v.name}: ${v.type} (${kinds[v.kind]}). Click to follow only this one.`, 'aria-pressed': String(only === v.i),
      onclick: () => { t.only = only === v.i ? null : { name: f.name, variable: v.i }; draw(t); } }, v.name))),
    h('span', {}), h('span', {})));
  const start = Math.min(f.line, ...shown.map((v) => v.line));
  for (let n = start; n <= f.end; n++) {
    const events = f.events.filter((e) => e.line === n && shown.some((v) => v.i === e.variable) && (only === null || only === e.variable));
    const code = h('code', { class: 'own-code' });
    code.innerHTML = highlightToHtml(lines[n - 1] || ' ', 'rust');
    const cells = shown.map((v) => {
      const s = stateAt(v, n);
      const mine = f.events.filter((e) => e.line === n && e.variable === v.i);
      const kind = FIRST.find((k) => mine.some((e) => e.kind === k));
      const ref = v.kind === 'shared' || v.kind === 'exclusive';
      const cls = [s ? s.has : '', ref && s && s.has ? 'ref' : '', s && s.lent ? `lent-${s.lent}` : '', kind ? `at-${kind}` : ''].filter(Boolean).join(' ');
      const by = s && s.lent ? `, lent${s.by ? ` to ${s.by.join(' and ')}` : ''}${s.lent === 'exclusive' ? ', which may change it' : ''}` : '';
      return lane(v, cls, kind ? h('b', {}, SIGN[kind]) : '', s ? `${v.name}: ${ref && !s.has ? 'not used after this' : HAS[s.has]}${by}` : `${v.name}: not there yet`);
    });
    box.append(h('div', { class: 'own-row' + (events.length ? ' has-events' : ''), 'data-line': n, title: 'Click to go to this line', onclick: () => jump(t, n) },
      h('span', { class: 'own-no muted' }, String(n)), h('span', { class: 'own-lanes' }, cells), code,
      h('span', { class: 'own-notes' }, events.map((e) => h('span', { class: `own-note is-${e.kind}`, style: `--c:${shown.find((v) => v.i === e.variable).colour}` }, words(e.text))))));
  }
  return box;
}

// `code` in the text
function words(text) { return text.split('`').map((p, i) => (i % 2 ? h('code', {}, p) : p)); }

function drawErrors(t, r, lines) {
  const out = [];
  for (const e of r.errors) {
    const near = [e.line, ...e.labels.map((l) => l.line)];
    const from = Math.max(1, Math.min(...near) - 2), to = Math.min(lines.length, Math.max(...near) + 2);
    const box = h('section', { class: 'own-fn own-error', style: `--code:${Math.min(70, Math.max(24, ...lines.map((l) => l.length + 2)))}ch` }, h('h3', { class: 'own-title' }, h('span', { class: 'sev-error' }, e.code || 'error'), ' ', words(e.message)));
    for (let n = from; n <= to; n++) {
      const labels = e.labels.filter((l) => l.line === n);
      if (!labels.length && !near.some((x) => Math.abs(x - n) <= 2)) { if (near.some((x) => Math.abs(x - n) === 3)) box.append(h('div', { class: 'own-row muted' }, h('span', { class: 'own-no' }, '…'))); continue; }
      const code = h('code', { class: 'own-code' });
      code.innerHTML = highlightToHtml(lines[n - 1] || ' ', 'rust');
      box.append(h('div', { class: 'own-row' + (labels.length ? ' has-events' : ''), 'data-line': n, onclick: () => jump(t, n) }, h('span', { class: 'own-no muted' }, String(n)), code,
        h('span', { class: 'own-notes' }, labels.map((l) => h('span', { class: `own-note${l.primary ? ' is-error' : ''}` }, words(l.text))))));
    }
    if (e.more.length) box.append(h('ul', { class: 'own-more' }, e.more.map((m) => h('li', {}, words(m)))));
    if (e.code) box.append(h('div', { class: 'pad' }, h('button', { class: 'btn small', type: 'button', onclick: () => explainCode(e.code) }, `What is ${e.code}?`)));
    out.push(box);
  }
  return out;
}

async function explainCode(code) {
  const r = await call('rust.explain', { code });
  const { message } = await import('./ui.js');
  message(code, r.text || 'rustc has no more to say about this one.');
}

function draw(t) {
  const { result: r, body } = t;
  clear(body);
  if (!r) return;
  const lines = r.source.split('\n');
  if (!r.ok) {
    t.status.textContent = r.ownership ? 'The compiler says no, and this is about ownership: read its notes from top to bottom.' : 'It doesn\'t compile yet, and not because of ownership. Fix this first:';
    body.append(...drawErrors(t, r, lines));
    if (!r.errors.length) body.append(h('p', { class: 'pad muted' }, 'The error is in another file: see Problems.'));
    return;
  }
  const functions = r.functions.map((f) => drawFunction(t, f, lines)).filter(Boolean);
  t.status.textContent = functions.length ? 'Follow a line down: that\'s how long a variable has its value. Click a name to follow only that one.' : 'Nothing here has variables of its own to follow.';
  if (functions.length) body.append(legend());
  body.append(...functions);
}

async function jump(t, line) {
  if (t.sandbox) { tabs.focus('sandbox'); const s = tabs.get('sandbox'); if (s && s.view) { goTo(s.view, line); s.view.focus(); } return; }
  await openFile(t.file, { line });
}

async function look(t) {
  t.again.disabled = true;
  t.status.textContent = 'Asking the compiler...';
  try {
    if (t.sandbox) {
      const sb = tabs.get('sandbox');
      if (sb && sb.view && sb.langId === 'rust') { t.source = sb.view.state.doc.toString(); t.std = sb.std.value; }
      t.result = await call('rust.ownership', { source: t.source, std: t.std });
    } else {
      if (tabs.list.some((x) => x.dirty && x.file)) await runCommand('file.saveAll');
      t.result = await call('rust.ownership', { file: t.file });
    }
    draw(t);
    if (!t.result.ok) { const { finishRun } = await import('./build.js'); if (!t.sandbox) finishRun({ code: 1, problems: t.result.problems }, '', 'Ownership: it doesn\'t compile'); }
  } catch (e) { clear(t.body); t.status.textContent = e.message; }
  t.again.disabled = false;
}

export async function openOwnership() {
  const sb = tabs.active()?.id === 'sandbox' ? tabs.active() : null;
  const ed = sb ? null : activeEditor();
  if (sb ? sb.langId !== 'rust' : !(ed && /\.rs$/i.test(ed.file || ''))) return toast('Ownership is Rust\'s: open a .rs file, or the sandbox in Rust', 'error', 6000);
  const t = tabs.open({
    id: 'ownership', kind: 'ownership', title: 'Ownership',
    render(el) {
      this.again = h('button', { class: 'btn primary', type: 'button', onclick: () => look(this) }, 'Look again');
      const hide = h('input', { type: 'checkbox', onchange: () => { this.hideCopies = hide.checked; draw(this); } });
      this.label = h('span', { class: 'sb-file' });
      this.status = h('div', { class: 'viz-status muted small', 'aria-live': 'polite' });
      this.body = h('div', { class: 'own-body' });
      el.append(h('div', { class: 'toolbar' }, this.label, this.again, h('label', { class: 'small' }, hide, ' Hide numbers and other copied types')), this.status, this.body);
    },
  });
  t.sandbox = !!sb;
  t.file = ed ? ed.file : null;
  t.only = null;
  t.label.textContent = sb ? 'scratch.rs' : ed.file.split('/').pop();
  if (sb) { t.source = sb.view.state.doc.toString(); t.std = sb.std.value; }
  await look(t);
  return t;
}

export function initOwnership() {
  command('ownership.open', 'Rust ownership: who owns each value, line by line', ['Ctrl+Alt+O'], openOwnership);
}
