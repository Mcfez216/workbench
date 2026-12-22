// Help → Check for updates, and the ▲ in the status line when there's a newer
// MHDE. The backend looks (backend/src/update.rs); this asks you, and closes
// the app for the installer, with the usual question about unsaved files.

import { h, dialog, toast } from './ui.js';
import { call } from './rpc.js';
import { command, status, runCommand } from './layout.js';
import { inWindow, quit } from './desktop.js';

const LOOK_EVERY = 12 * 3600 * 1000;
let busy = false;

const megabytes = (n) => `${Math.max(1, Math.round(n / 1e6))} MB`;

function badge(found) {
  status.set('update', found && found.available ? '▲ Update' : '', { order: 1, title: 'There\'s a newer MHDE: click to see what changed', onclick: () => runCommand('app.update') });
}

async function check() {
  if (busy) return;
  busy = true;
  try {
    toast('Looking for a newer MHDE...', 'info', 2500);
    const found = await call('update.check');
    badge(found);
    if (!found.available) {
      await dialog({ title: 'Updates', body: h('div', {},
        h('p', {}, found.kind === 'source' ? 'This copy was made from the source code, so it can\'t update itself.' : 'You have the newest MHDE.'),
        found.kind === 'source' ? h('p', {}, h('a', { href: found.page, target: '_blank', rel: 'noopener' }, 'The newest ready-made one for Windows')) : null) });
      return;
    }
    await offer(found);
  } catch (err) { toast(err.message, 'error', 9000); } finally { busy = false; }
}

async function offer(found) {
  const ready = found.kind === 'ready';
  const shown = found.changes.slice(0, 12), more = found.changes.length - shown.length;
  const yes = await dialog({
    title: 'There\'s a newer MHDE', width: '44em',
    body: h('div', {},
      h('p', {}, 'What changed since yours:'),
      h('ul', { style: { maxHeight: '40vh', overflow: 'auto' } }, shown.map((t) => h('li', {}, t)), more > 0 ? h('li', { class: 'muted' }, `and ${more} more`) : null),
      h('p', { class: 'muted' }, ready
        ? `It downloads ${megabytes(found.size)}, closes MHDE, installs, and opens it again: a minute or two. Your settings, notes and code aren't touched.`
        : 'It runs git pull in MHDE\'s folder. The next start compiles what changed.')),
    buttons: [{ label: 'Later', value: false }, { label: 'Update now', value: true, primary: true }],
  });
  if (!yes) return;
  status.set('update', '▲ Downloading...', { order: 1 });
  const failed = (err) => dialog({ title: 'MHDE wasn\'t updated', body: h('div', {}, h('p', { class: 'update-failed' }, err.message), h('p', {}, 'The one you have still works. You can also ', h('a', { href: found.page, target: '_blank', rel: 'noopener' }, 'download the new one yourself'), '.')) });
  let got;
  try { got = await call('update.get'); } catch (err) { await failed(err); return; } finally { badge(found); }
  if (got.restart) { badge(null); toast('Updated. Close MHDE and start it again to use the new one.', 'ok', 15000); return; }
  const install = () => call('update.install');
  try {
    if (inWindow) { await quit(install); return; }
    await install();
  } catch (err) { await failed(err); return; }
  await dialog({ title: 'Ready', body: h('p', {}, 'The installer is waiting in its own window: close this one, and it goes on.') });
}

export function initUpdates() {
  command('app.update', 'Check for updates...', [], check);
}

// A quiet look twice a day at most, unless Settings says not to
export async function lookForUpdates(cfg) {
  if (cfg.updates && cfg.updates.check === false) return;
  const last = await call('state.get', { key: 'update.looked', fallback: 0 });
  if (Date.now() - last < LOOK_EVERY) return;
  try {
    const found = await call('update.check');
    badge(found);
    // when there is one, look again next time, so the ▲ comes back
    if (!found.available) call('state.set', { key: 'update.looked', value: Date.now() });
  } catch (e) { /* offline: another time */ }
}
