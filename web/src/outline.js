// Outline: what's in the file you're editing (functions, structs, classes,
// enums, namespaces, typedefs, macros), read by page/src/outline.rs, so it
// works with or without clangd. Click to jump there;
// the entry the cursor is in is highlighted.

import { h, clear, debounce } from './ui.js';
import { sidebar, tabs, command } from './layout.js';
import { goTo } from './editor.js';

let el = null, listEl = null, filterEl = null;
let items = [];
let shownFor = null;

function activeFileTab() { const t = tabs.active(); return t && t.view && t.lang && t.lang.code ? t : null; }

function render() {
  if (!listEl) return;
  clear(listEl);
  const t = activeFileTab();
  if (!t) { listEl.append(h('p', { class: 'muted pad' }, 'Open a C, C++ or Rust file to see what\'s in it.')); return; }
  const f = filterEl.value.trim().toLowerCase();
  const shown = items.filter((it) => !f || it.name.toLowerCase().includes(f) || it.kind.startsWith(f));
  if (!shown.length) { listEl.append(h('p', { class: 'muted pad' }, items.length ? 'Nothing matches.' : 'No functions or types in this file yet.')); return; }
  const line = t.view.line;
  let here = -1;
  shown.forEach((it, i) => { if (it.line <= line && line <= it.end) here = i; });
  shown.forEach((it, i) => {
    const b = h('button', { type: 'button', class: 'tree-row outline-row' + (i === here ? ' sel' : ''), title: `${it.kind} ${it.name}${it.detail} · line ${it.line}`, style: { paddingLeft: `${1 + it.depth * 2}ch` } },
      h('span', { class: `ol-icon ol-${it.kind}`, 'aria-hidden': 'true' }, it.icon), h('span', { class: 'name' }, it.name), h('span', { class: 'ol-detail' }, it.detail), h('span', { class: 'ol-line' }, String(it.line)));
    b.addEventListener('click', () => goTo(t.view, it.line, 1));
    listEl.append(b);
  });
}

const refresh = debounce(() => {
  const t = activeFileTab();
  items = t ? t.view.outline() : [];
  shownFor = t ? t.id : null;
  render();
}, 250);

export function initOutline() {
  sidebar.add({
    id: 'outline', title: 'Outline (this file)', short: 'Outline', cmd: 'view.outline',
    render(e) {
      el = e;
      filterEl = h('input', { class: 'field', type: 'search', placeholder: 'Filter: name, or function / struct / macro', 'aria-label': 'Filter the outline' });
      filterEl.addEventListener('input', render);
      el.append(h('div', { class: 'side-title' }, h('span', {}, 'Outline')), h('div', { class: 'pad' }, filterEl), listEl = h('div', { class: 'outline' }));
      refresh();
    },
    onShow() { refresh(); },
  });
  // follow the editor: another tab, an edit, the cursor moving
  const prev = tabs.onChange;
  tabs.onChange = (t) => { if (prev) prev(t); if (el && sidebar.current === 'outline') refresh(); };
  window.addEventListener('cpw-editor-update', (e) => {
    if (!el || sidebar.current !== 'outline') return;
    if (e.detail.docChanged || shownFor !== (tabs.active() || {}).id) refresh(); else render();
  });
  command('view.outline', 'Outline of this file', ['Ctrl+Shift+B'], () => sidebar.show('outline'));
}
