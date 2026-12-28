// What the Rust half of the page (page/) uses of the half that's still
// JavaScript. It gets shorter with every module that moves.

import { call, on } from './rpc.js';
import { toast, dialog, prompt, pathText, relTime, message, popupMenu } from './ui.js';
import { tabs, panel, status, command, runCommand, commands, menubar } from './layout.js';
import { highlightToHtml } from './highlight.js';
import { language, fileLanguage } from './lang.js';
import { activeEditor, openFile, goTo } from './editor.js';
import { sandboxWith, startRun, finishRun, withTarget } from './build.js';
import { renderMarkdown, renderInline } from './markdown.js';
import { functionAt } from './outline.js';
import { workspaceRoot } from './files.js';
import { THEMES, PALETTES, themeName, theme, onThemeChange } from './themes.js';
import { BANNED } from './banned.js';
import { showCoverage } from './covdeco.js';
import { showProfile } from './profdeco.js';
import { mistakeCards } from './explain.js';
import { openGuide } from './guides.js';

window.mhde = {
  call, on, toast, dialog, prompt, tabs, panel, status, command, runCommand, language, sandboxWith, openGuide,
  pathText, fileLanguage, openFile, startRun, finishRun, mistakeCards, workspaceRoot, message, withTarget, popupMenu, onThemeChange,
  markdown: (text) => renderMarkdown(text).html,
  markdownLine: renderInline,
  menus: () => menubar.menus,
  commandList: () => [...commands.values()].map((c) => ({ id: c.id, title: c.title, keys: c.keys[0] || '', allKeys: c.keys, needsArgs: !!c.needsArgs, enabled: !c.when || !!c.when() })),
  panelShows: (id) => panel.isOpen() && panel.current === id,
  terminalLook() {
    const t = theme();
    return { ansi: t.ansi, fg: t.vars['term-fg'], bg: t.vars['term-bg'], selectedBg: t.selection.bg, selectedFg: t.selection.fg, cursor: t.cursorStyle };
  },
  banned: () => BANNED,
  async goTo(file, line) { try { await openFile(file, line ? { line } : {}); } catch (e) { toast(e.message, 'error'); } },
  goToSandbox(line) {
    tabs.focus('sandbox');
    const t = tabs.get('sandbox');
    if (t && t.view) { goTo(t.view, line); t.view.focus(); }
  },
  markCoverage(files) {
    for (const t of tabs.list) if (t.view && t.file && /\.(c|cc|cpp|cxx|h|hh|hpp|hxx)$/i.test(t.file)) showCoverage(t.view, files[t.file] || null);
  },
  markProfile(files, sandbox, lines) {
    for (const t of tabs.list) {
      if (!t.view) continue;
      if (t.id === 'sandbox') showProfile(t.view, sandbox === t.langId ? lines : null);
      else if (t.file) showProfile(t.view, files[t.file] || null);
    }
  },
  looks: () => ({ now: themeName(), themes: Object.entries(THEMES).map(([id, t]) => [id, t.label]), palettes: Object.entries(PALETTES) }),
  ago: (ms) => relTime(new Date(ms).toISOString()),
  functionHere() { const t = activeEditor(); return t ? functionAt(t.view) : null; },
  async openBeside(file, after) {
    const t = await openFile(file, { side: 'right' });
    const at = t && t.view ? t.view.state.doc.toString().lastIndexOf(after) : -1;
    if (at >= 0) t.view.dispatch({ selection: { anchor: at + after.length }, scrollIntoView: true });
  },
  async reloadFiles(root) {
    for (const t of [...tabs.list]) {
      if (!t.file || !t.file.startsWith(`${root}/`)) continue;
      if (!(await call('files.stat', { file: t.file })).exists) { await tabs.close(t.id, true); continue; }
      if (!t.view) continue;
      const now = await call('files.read', { file: t.file });
      t.view.dispatch({ changes: { from: 0, to: t.view.state.doc.length, insert: now.text } });
      t.mtime = now.mtime; t.savedDoc = t.view.state.doc; tabs.setDirty(t.id, false);
    }
  },
  activeTab: () => tabs.active()?.id,
  async saveIfChanged(file) {
    const t = tabs.get(`file:${file}`);
    if (t && t.dirty) await t.save();
  },
  highlight: highlightToHtml,
  unsaved: () => tabs.list.filter((t) => t.dirty).map((t) => t.title),
  sandbox() {
    const t = tabs.get('sandbox');
    return t && t.view ? { lang: t.langId, source: t.view.state.doc.toString(), compiler: t.compiler?.value, std: t.std?.value } : null;
  },
  cursor() {
    const t = activeEditor();
    if (!t) return null;
    const st = t.view.state, sel = st.selection.main, line = st.doc.lineAt(sel.head);
    return { file: t.file || '', selected: st.sliceDoc(sel.from, sel.to), line: line.text, col: sel.head - line.from };
  },
};
