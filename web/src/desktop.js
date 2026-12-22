// The app's own window (window/, in Rust). In a browser there's no
// window.mhdeWindow, and none of this does anything.

import { h, dialog, toast } from './ui.js';
import { call } from './rpc.js';
import { tabs, command, runCommand } from './layout.js';

export const inWindow = !!window.mhdeWindow;
export const tell = (message) => window.mhdeWindow.send(message);

// You closed the window: it waits a few seconds for {do: 'quit'} or, while
// there's a question on the screen, for as long as you need.
let asking = false;
async function closing(first) {
  if (asking) return tell({ do: 'asking' });
  if (tabs.anyDirty()) {
    tell({ do: 'asking' });
    asking = true;
    const answer = await dialog({
      title: 'Unsaved changes', body: h('p', {}, `These have changes you haven't saved: ${tabs.list.filter((t) => t.dirty).map((t) => t.title).join(', ')}.`),
      buttons: [{ label: 'Keep editing', value: 'stay' }, { label: 'Quit without saving', value: 'quit' }, { label: 'Save all and quit', value: 'save', primary: true }],
    });
    asking = false;
    if (answer !== 'quit' && answer !== 'save') return undefined;
    if (answer === 'save') {
      await runCommand('file.saveAll');
      if (tabs.anyDirty()) return toast('Not everything could be saved, so MHDE is still open', 'error', 7000);
    }
  }
  if (first) {
    tell({ do: 'asking' });          // this can take a moment
    await first();
  }
  window.dispatchEvent(new Event('mhde-closing'));       // where you were (comfort.js)
  const sent = call('state.set', { key: 'where.lastSeen', value: Date.now() }).catch(() => {});
  await Promise.race([sent, new Promise((r) => setTimeout(r, 1000))]);
  return tell({ do: 'quit' });
}

// Quit as if you'd closed the window, with something to do once it's certain
export const quit = (first) => closing(first);

export function initDesktop() {
  if (!inWindow) return;
  window.mhdeClosing = () => closing();
  tell({ do: 'here' });
  // while debugging, F11 is Step into
  command('view.fullscreen', 'Full screen on/off', ['F11'], () => tell({ do: 'fullscreen' }));
  command('app.devtools', 'Web developer tools', ['Ctrl+Shift+I'], () => tell({ do: 'devtools' }));
}
