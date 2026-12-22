// Music: YouTube Music in a window of its own, so it keeps playing while you
// work. The app's window (window/) opens it, with its own cookies and no way
// to reach the app; in a browser it's a normal tab.

import { toast } from './ui.js';
import { call } from './rpc.js';
import { command, status, runCommand } from './layout.js';
import { inWindow, tell } from './desktop.js';

let url = 'https://music.youtube.com/';
export function setMusicUrl(u) { if (/^https:\/\/(music|www)\.youtube\.com\//.test(u || '')) url = u; }

// Under WSL, sound from the app's own window crackles (it goes through WSLg's
// remote-desktop audio): by default Music opens in its own Windows window,
// an Edge "app" window with no tabs or address bar, playing through
// Windows' own audio. Settings → Music can keep it in Linux.
let where = 'auto';
let wsl = false;
export function setMusicWhere(w, isWsl) { where = w || 'auto'; wsl = !!isWsl; }

async function openWindowsPlayer() {
  try {
    await call('music.windows', { url });
    status.set('music', '♪ in its own window', { order: 70, title: 'YouTube Music is playing in its own Windows window (Settings → Music)' });
    toast('YouTube Music opened in its own window, playing through Windows (no crackle). Your media keys work there.', 'ok', 7000);
    return true;
  } catch (err) {
    toast(`${err.message}. Playing from Linux instead.`, 'info', 7000);
    return false;
  }
}

async function openMusic(how) {
  if (inWindow && wsl && where !== 'app' && how !== 'inside') {
    if (await openWindowsPlayer()) return;
  }
  if (inWindow) {
    tell({ do: 'music', url });        // opens it, or brings it to the front
    return;
  }
  window.open(url, '_blank', 'noopener');
  toast('Opened YouTube Music in your browser.', 'info', 6000);
}

// From the music window: its page's title, or null when you close it
function nowPlaying(title) {
  const name = (title || '').replace(/\s*[-|]?\s*YouTube Music\s*$/, '').trim();
  status.set('music', name ? `♪ ${name.slice(0, 40)}` : '', { order: 70, title: name, onclick: () => runCommand('music.open') });
}

export function initMusic() {
  if (inWindow) window.mhdeMusic = nowPlaying;
  command('music.open', 'Music', [], () => openMusic());
  command('music.inside', 'Music: play from Linux (WSL)', [], () => openMusic('inside'));
}
