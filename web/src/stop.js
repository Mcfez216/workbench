// The Stop button: whatever is running (a build, tests, your program in its
// terminal, the debugger), one click ends it. Your own shells are left alone.
// The backend asks first, as Ctrl+C does, and after two seconds it insists.

import { call, on } from './rpc.js';
import { command, toolbar, status, panel } from './layout.js';
import { toast } from './ui.js';

const runs = new Map();       // builds and tools: runId -> title
const programs = new Map();   // your programs' terminals: id -> title
let debugging = false;
const asked = new Set();       // programs you stopped: said so when they end

function update() {
  const b = toolbar.el && toolbar.el.querySelector('[data-cmd="build.stop"]');
  if (!b) return;
  const what = names();
  b.disabled = !what.length;
  b.classList.toggle('running', what.length > 0);
  b.title = what.length ? `Stop ${what.join(', ')} (Ctrl+F2)` : 'Stop: nothing is running (Ctrl+F2)';
}

function names() { return [...runs.values(), ...programs.values(), ...(debugging ? ['the debugger'] : [])]; }

async function stop() {
  const what = names();
  if (!what.length) return toast('Nothing is running');
  for (const id of programs.keys()) asked.add(id);
  await Promise.all([
    runs.size ? call('build.cancel', {}) : null,
    ...[...programs.keys()].map((id) => call('pty.stop', { id })),
    debugging ? call('dbg.stop') : null,
  ]);
  toast(`Stopping ${what.join(', ')}`);
}

export function initStop() {
  on('build.start', (d) => { runs.set(d.runId, d.title || d.command); update(); });
  on('build.done', (d) => { runs.delete(d.runId); update(); });
  on('pty.opened', (d) => { if (d.program) programs.set(d.id, d.title.replace(/^[^:]+: /, '')); update(); });
  for (const ev of ['pty.over', 'pty.exit', 'pty.closed']) on(ev, (d) => {
    if (asked.delete(d.id)) status.set('build', `Stopped ${programs.get(d.id) || 'it'}`, { order: 30, onclick: () => panel.show('terminal') });
    programs.delete(d.id);
    update();
  });
  on('dbg.started', () => { debugging = true; update(); });
  on('dbg.ended', () => { debugging = false; update(); });
  command('build.stop', 'Stop what\'s running (a build, a program, the debugger)', ['Ctrl+F2'], stop, { priority: true });
  update();
  // what was running before the window was reloaded
  call('build.running').then((list) => { for (const r of list) runs.set(r.runId, r.title); update(); }).catch(() => {});
  call('pty.list').then((list) => { for (const t of list) if (t.program) programs.set(t.id, t.title.replace(/^[^:]+: /, '')); update(); }).catch(() => {});
  call('dbg.state').then((s) => { debugging = !!s.active; update(); }).catch(() => {});
}
