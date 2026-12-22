// The profiler in the editor: how much of the time each line took, in the
// margin, and the hot ones tinted. Like covdeco.js, no app modules here.

import { StateField, StateEffect, RangeSet } from '@codemirror/state';
import { EditorView, Decoration, gutter, GutterMarker } from '@codemirror/view';

const setProf = StateEffect.define();   // { line: { own, all, calls } } or null

const pct = (n) => (n >= 10 ? `${Math.round(n)}%` : `${n.toFixed(1)}%`);
export const heat = (own) => (own >= 25 ? 3 : own >= 8 ? 2 : own >= 1 ? 1 : 0);

// "42% of the time is spent on this line, mostly in malloc"
export function describe(l) {
  const parts = [];
  if (l.own > 0) parts.push(`${pct(l.own)} of the time is spent on this line`);
  if (l.calls && l.calls.length) parts.push(`of that, in ${l.calls.map(([f, n]) => `${f} (${pct(n)})`).join(', ')}`);
  if (l.all - l.own >= 0.5) parts.push(`${pct(l.all)} with your functions it calls`);
  return parts.join('; ');
}

class Mark extends GutterMarker {
  constructor(line) { super(); this.line = line; }
  eq(o) { return o.line === this.line; }
  toDOM() {
    const d = document.createElement('span');
    const own = this.line.own >= 0.5;
    d.className = own ? `cm-prof-own heat-${heat(this.line.own)}` : 'cm-prof-all';
    d.textContent = own ? pct(this.line.own) : `(${pct(this.line.all)})`;
    d.title = describe(this.line);
    return d;
  }
}

const profField = StateField.define({
  create() { return null; },
  update(v, tr) {
    for (const e of tr.effects) if (e.is(setProf)) return e.value;
    return v && tr.docChanged ? null : v;   // an edit makes the numbers stale
  },
});
const shown = (state) => Object.entries(state.field(profField) || {}).map(([n, l]) => [+n, l])
  .filter(([n, l]) => n >= 1 && n <= state.doc.lines && l.all >= 0.5).sort((a, b) => a[0] - b[0]);
const hot = [1, 2, 3].map((n) => Decoration.line({ class: `cm-prof-heat${n}` }));

export const profileExtension = [
  profField,
  EditorView.decorations.compute([profField], (state) => Decoration.set(shown(state).filter(([, l]) => heat(l.own)).map(([n, l]) => hot[heat(l.own) - 1].range(state.doc.line(n).from)))),
  gutter({ class: 'cm-prof-gutter', markers: (v) => RangeSet.of(shown(v.state).map(([n, l]) => new Mark(l).range(v.state.doc.line(n).from))) }),
];

export function showProfile(view, lines) { view.dispatch({ effects: setProf.of(lines || null) }); }
