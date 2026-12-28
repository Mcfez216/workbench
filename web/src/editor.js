// Files in tabs: opening, saving, autosave, going to a line. The editor in
// them is Rust: page/src/editor.rs, with its Vim and Emacs keys, clangd and
// rust-analyzer.

import { CodeView, tellClangd as tell } from './page/page.js';
import { call } from './rpc.js';
import { h, toast, dialog, pathText } from './ui.js';
import { tabs, command, status, setEditorKeymap } from './layout.js';
import { fileLanguage } from './lang.js';

let cfg = null;
export function setConfig(c) {
  const wrapWas = cfg && cfg.editor && cfg.editor.wrap;
  cfg = c;
  const wrap = !!(cfg.editor && cfg.editor.wrap);
  if (wrapWas !== undefined && wrap !== !!wrapWas) setWrap(wrap);
}

// What the status line and the formatter call it. The colours are the
// editor's own business.
export function languageFor(file) {
  const base = file.split('/').pop();
  const ext = base.includes('.') ? base.split('.').pop().toLowerCase() : '';
  // a .h is C or C++ depending on the language you're working in
  const code = fileLanguage(file);
  if (code === 'cpp') return { name: 'C++', lsp: 'cpp', code: true, id: 'cpp' };
  if (code === 'c') return { name: 'C', lsp: 'c', code: true, id: 'c' };
  if (code === 'rust') return { name: 'Rust', lsp: 'rust', code: true, id: 'rust', server: 'rust-analyzer' };
  if (base === 'CMakeLists.txt' || ext === 'cmake') return { name: 'CMake' };
  if (/^(GNU)?[Mm]akefile$/.test(base) || ext === 'mk') return { name: 'Makefile' };
  if (['.clangd', '.clang-format', '.clang-tidy'].includes(base)) return { name: 'YAML' };
  if (['.bashrc', '.bash_profile', '.profile'].includes(base)) return { name: 'Shell' };
  if (base === '.gitconfig') return { name: 'Config' };
  return { name: { sh: 'Shell', bash: 'Shell', zsh: 'Shell', md: 'Markdown', markdown: 'Markdown', patch: 'Diff', diff: 'Diff', eml: 'Diff', ini: 'Config', conf: 'Config', config: 'Config', cfg: 'Config', toml: 'Config', yaml: 'YAML', yml: 'YAML', lua: 'Lua', ps1: 'PowerShell', psm1: 'PowerShell', py: 'Python', el: 'Lisp', lisp: 'Lisp', json: 'JSON' }[ext] || 'Text' };
}

const views = () => tabs.list.map((t) => t.view).filter((v) => v instanceof CodeView);
function setWrap(on) { for (const v of views()) v.setWrap(on); }
export function setKeymap(kind) {
  setEditorKeymap(kind);
  for (const v of views()) v.setKeys(kind);
  const text = kind === 'vim' ? ' NORMAL ' : kind === 'emacs' ? ' EMACS ' : '';
  status.set('mode', text, { side: 'left', order: 1, cls: 'mode' });
}

// import std; built with a module: give clangd this file's real compile
// command (clangd's compilationDatabaseChanges), so it finds the module too
export async function tellClangd({ file, directory, command }) {
  const { root, server } = await call('lsp.root', { file });
  if (server === 'clangd') tell(root, { compilationDatabaseChanges: { [file]: { workingDirectory: directory, compilationCommand: command } } });
}

async function useServer(view, file, lang) {
  if (!lang.lsp || !cfg || (lang.server === 'rust-analyzer' ? cfg.rustAnalyzer === false : !cfg.clangd.enabled)) return;
  const { root, server } = await call('lsp.root', { file });
  view.useServer(root, server, lang.lsp);
}

// ------------------------------------------------------------------ editor views
export function createView({ parent, doc, file, onChange, onSelect, onBreakpoints, wrap }) {
  const e = (cfg && cfg.editor) || {};
  const view = new CodeView(parent, file, doc, {
    keys: cfg ? cfg.keymap : 'standard', wrap: wrap || !!e.wrap, snippets: e.snippets !== false, banned: e.banned !== false,
    breakpoints: !!onBreakpoints, onBreakpoints,
    onChange: () => onChange && onChange(view),
    onSelect: (docChanged) => {
      cursorStatus(view);
      if (onSelect) onSelect(view);
      window.dispatchEvent(new CustomEvent('cpw-editor-update', { detail: { docChanged } }));
    },
  });
  return view;
}

// A tab counts as 8 columns, as compilers count
function cursorStatus(view) { status.set('cursor', `${view.line}:${view.col}`, { order: 10, side: 'left' }); }

// ------------------------------------------------------------------ file tabs
export async function openFile(file, { line, col, preview, side } = {}) {
  const id = 'file:' + file;
  let t = tabs.get(id);
  if (!t) {
    let res;
    try { res = await call('files.read', { file }); }
    catch (err) { toast(err.message, 'error'); return null; }
    const lang = languageFor(file);
    const name = file.split('/').pop();
    t = tabs.open({
      side,
      id, kind: 'editor', title: name, tooltip: file, session: { kind: 'file', path: file },
      render(el) {
        el.append(h('div', { class: 'editor-bar' }, h('span', { class: 'path', title: file }, pathText(file)), h('span', {}, lang.name)));
        const host = h('div', { class: 'editor-host' });
        el.append(host);
        this.file = file; this.mtime = res.mtime; this.lang = lang;
        this.view = createView({
          parent: host, doc: res.text, file,
          onChange: (v) => { tabs.setDirty(id, !v.saved); autosaveSoon(this); },
          // breakpoints in the margin, for the files the debugger can stop in
          onBreakpoints: lang.code ? (lines) => window.dispatchEvent(new CustomEvent('cpw-breakpoints', { detail: { file, lines } })) : undefined,
        });
        if (lang.code) window.dispatchEvent(new CustomEvent('cpw-editor-opened', { detail: { file, view: this.view } }));
        useServer(this.view, file, lang).catch(() => {});
      },
      onShow() { if (this.view) { setTimeout(() => this.view && this.view.focus(), 0); cursorStatus(this.view); } status.set('lang', this.lang ? this.lang.name : '', { order: 15, side: 'left' }); },
      onHide() { if (this.dirty && cfg && cfg.editor && cfg.editor.autosave) saveTab(this); },
      onClose() { clearTimeout(this.autosaveTimer); if (this.view) { this.view.close(); this.view = null; } },
      save() { return saveTab(this); },
    });
    rememberRecent(file);
  } else if (side && t.side !== side) tabs.move(id, side);
  else tabs.focus(id);
  if (line) goTo(t.view, line, col);
  return t;
}


// Autosave (Settings → Editor): a second and a half after you stop typing,
// and when you switch away from the tab.
function autosaveSoon(t) {
  if (!cfg || !cfg.editor || !cfg.editor.autosave) return;
  clearTimeout(t.autosaveTimer);
  t.autosaveTimer = setTimeout(() => { if (t.dirty && tabs.get(t.id)) saveTab(t); }, 1500);
}

// The last files you opened, newest first, for the start screen and File → Recent
export async function rememberRecent(file) {
  const list = await call('state.get', { key: 'recent.files', fallback: [] });
  const next = [file, ...list.filter((f) => f !== file)].slice(0, 15);
  call('state.set', { key: 'recent.files', value: next });
  window.dispatchEvent(new CustomEvent('cpw-recent'));
}

export function goTo(view, line, col) { if (view) view.goTo(line, col); }

// One save at a time per file: F2 then F9 straight away would otherwise
// write twice, and the second write would think someone else changed it.
async function saveTab(t) {
  if (t.saving) {
    await t.saving.catch(() => {});
    if (t.view && t.view.saved) return true;
  }
  t.saving = writeTab(t);
  try { return await t.saving; } finally { t.saving = null; }
}

async function writeTab(t) {
  if (!t.view) return false;
  const text = t.view.text();
  t.view.markSaved();   // what you type meanwhile isn't
  try {
    const r = await call('files.write', { file: t.file, text, expectMtime: t.mtime });
    t.mtime = r.mtime;
    tabs.setDirty(t.id, !!t.view && !t.view.saved);
    status.set('msg', `Saved ${t.title}`, { side: 'left', order: 90 });
    window.dispatchEvent(new CustomEvent('cpw-saved', { detail: { file: t.file } }));
    return true;
  } catch (err) {
    if (t.view) t.view.notSaved();
    if (/changed on disk/.test(err.message)) {
      const r = await dialog({ title: 'File changed on disk', body: h('p', {}, `${t.title} was changed by another program since you opened it.`),
        buttons: [{ label: 'Cancel', value: 'cancel' }, { label: 'Reload theirs', value: 'reload' }, { label: 'Overwrite with mine', value: 'mine', primary: true }] });
      if (r === 'mine') { t.mtime = 0; return writeTab(t); }
      if (r === 'reload') { await reloadTab(t); return true; }
      return false;
    }
    toast(err.message, 'error');
    return false;
  }
}

async function reloadTab(t) {
  const res = await call('files.read', { file: t.file });
  t.view.setText(res.text);
  t.view.markSaved();
  t.mtime = res.mtime;
  tabs.setDirty(t.id, false);
}

// The active tab if it's a file (the sandbox has a view but no file)
export function activeEditor() {
  const t = tabs.active();
  return t && t.view && t.file ? t : null;
}
function activeView() { const t = tabs.active(); return t && t.view instanceof CodeView ? t.view : null; }

export function setFileDiagnostics(file, problems) {
  const t = tabs.get('file:' + file);
  // clangd (or rust-analyzer) owns inline errors there
  if (!t || !t.view || (t.lang && t.lang.lsp && cfg && (t.lang.server === 'rust-analyzer' ? cfg.rustAnalyzer !== false : cfg.clangd.enabled))) return;
  t.view.markProblems(problems.filter((p) => p.file === file));
}

// The Catch2 TEST_CASE the cursor is in (the nearest one above it), the
// way cpp-path.lua's :CTestHere finds it.
export function testCaseAt(view) {
  for (let n = view.line; n >= 1; n--) {
    const m = view.lineText(n).match(/\b(TEST_CASE|SCENARIO)\s*\(\s*"((?:[^"\\]|\\.)*)"/);
    if (m) return m[1] === 'SCENARIO' ? `Scenario: ${m[2]}` : m[2];
  }
  return null;
}

// The Rust #[test] function the cursor is in: the nearest `fn name(` above
// it with #[test] just before it
export function rustTestAt(view) {
  for (let n = view.line; n >= 1; n--) {
    const m = view.lineText(n).match(/^\s*(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z_]\w*)/);
    if (!m) continue;
    for (let k = n - 1; k >= Math.max(1, n - 4); k--) {
      const t = view.lineText(k).trim();
      if (/^#\[(tokio::)?test\]/.test(t)) return m[1];
      if (t && !t.startsWith('#[') && !t.startsWith('//')) break;
    }
  }
  return null;
}

// ------------------------------------------------------------------ commands
export function initEditorCommands() {
  command('file.save', 'Save', ['F2', 'Ctrl+S'], async () => { const t = activeEditor(); if (t) await saveTab(t); });
  command('file.saveAll', 'Save all', ['Ctrl+Shift+S'], async () => { for (const t of tabs.list) if (t.view && t.dirty) await saveTab(t); });
  command('file.close', 'Close tab', ['Ctrl+W'], () => { const t = tabs.active(); if (t && t.closable) tabs.close(t.id); });
  command('edit.find', 'Find in file', ['Ctrl+F'], () => { const v = activeView(); if (v) v.run('edit.find'); });
  command('edit.replace', 'Replace in file', ['Ctrl+H'], () => { const v = activeView(); if (v) v.run('edit.replace'); });
  command('edit.gotoLine', 'Go to line', ['Ctrl+G'], () => { const v = activeView(); if (v) v.run('edit.gotoLine'); });
  command('edit.definition', 'Go to definition (clangd)', ['F12'], () => { const t = activeEditor(); if (t) t.view.run('edit.definition'); });
  command('edit.references', 'Find references (clangd)', ['Shift+F12'], () => { const t = activeEditor(); if (t) t.view.run('edit.references'); });
  command('edit.rename', 'Rename symbol (clangd)', ['Ctrl+Shift+R'], () => { const t = activeEditor(); if (t) t.view.run('edit.rename'); });
  command('edit.format', 'Format file (clang-format / rustfmt)', ['Ctrl+Shift+O'], async () => {
    const t = activeEditor();
    if (!t) return;
    if (!t.lang.code) return toast('Formatting is for C, C++ and Rust files');
    const rustFile = t.lang.id === 'rust';
    // C and C++: through clangd when it's running (it knows the project), else clang-format itself.
    // Rust: rustfmt, always.
    if (!rustFile && cfg.clangd.enabled && await t.view.formatWithServer()) return;
    const before = t.view.text();
    const r = await call('format.file', { file: t.file, text: before });
    if (r.text === before) return toast('Already formatted', 'ok', 1500);
    if (t.view.text() !== before) return;     // you typed meanwhile
    t.view.setText(r.text);
    toast(`Formatted with ${rustFile ? 'rustfmt' : 'clang-format'}`, 'ok', 1500);
  });
  command('edit.otherFile', 'Switch header / source', ['Alt+F12'], async () => {
    const t = activeEditor();
    if (!t) return toast('Open a source or header file first');
    const r = await call('files.counterpart', { file: t.file });
    if (!r.file) return toast(`No header or source file to match ${t.title}`);
    openFile(r.file);
  });
  command('edit.wrap', 'Word wrap on/off', ['Alt+Z'], async () => {
    const on = !(cfg.editor && cfg.editor.wrap);
    cfg = await call('config.save', { ...(await call('config.get')), editor: { ...cfg.editor, wrap: on } });
    window.dispatchEvent(new CustomEvent('cpw-config', { detail: cfg }));
    setWrap(on);
    toast(`Word wrap ${on ? 'on' : 'off'}`, 'ok', 1500);
  });
  command('edit.autosave', 'Autosave on/off', [], async () => {
    const on = !(cfg.editor && cfg.editor.autosave);
    cfg = await call('config.save', { ...(await call('config.get')), editor: { ...cfg.editor, autosave: on } });
    window.dispatchEvent(new CustomEvent('cpw-config', { detail: cfg }));
    toast(`Autosave ${on ? 'on: files save themselves a moment after you stop typing' : 'off'}`, 'ok');
  });
  window.addEventListener('beforeunload', (e) => { if (tabs.anyDirty()) { e.preventDefault(); e.returnValue = ''; } });
}
