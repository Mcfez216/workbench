// Learn Russian (Learn → Russian): the alphabet, words with spaced
// repetition, and typing in Cyrillic. Goes with the Russian-Path vault (the
// grammar, a note at a time; its questions are Revise flashcards).
//
//   Alphabet   a letter, pick its sound (or a sound, pick its letter)
//   Words      Russian to English first; once you know a word, English to
//              Russian, typed. Leitner boxes: a word you get right comes
//              back after 1, 2, 4, 8, 16 days; a miss brings it back today
//   Type it    copy Russian words to learn the keyboard
//
// Typing Cyrillic needs no Russian keyboard: with "phonetic typing" on,
// Latin letters turn into Russian ones as you type (privet → привет). With
// a Russian keyboard layout in Windows or Linux, just type.
// 🔊 says it aloud when the system has a Russian voice.

import { call } from './rpc.js';
import { h, clear } from './ui.js';
import { tabs, command } from './layout.js';
import { ALPHABET, WORDS, toCyrillic, toLatin, sameRussian, stripStress } from './russian-data.js';

const DAYS = [0, 1, 2, 4, 8, 16, 32];
const DAY = 86400000;
let prog = { letters: {}, words: {}, typed: 0 };
let voice = null;

// ------------------------------------------------------------------ speech
function findVoice() {
  if (!window.speechSynthesis) return null;
  voice = window.speechSynthesis.getVoices().find((v) => /^ru\b|^ru-/i.test(v.lang)) || null;
  return voice;
}
function say(text) {
  if (!voice && !findVoice()) return;
  const u = new SpeechSynthesisUtterance(stripStress(text).replace(/…/g, ''));
  u.voice = voice;
  u.lang = voice.lang;
  u.rate = 0.85;
  window.speechSynthesis.cancel();
  window.speechSynthesis.speak(u);
}
function speakBtn(text) {
  if (!voice) return null;
  return h('button', { type: 'button', class: 'btn small ru-say', title: 'Say it', onclick: () => say(text) }, '🔊');
}

// ------------------------------------------------------------------ progress
async function load() { prog = { letters: {}, words: {}, typed: 0, ...(await call('state.get', { key: 'russian.progress', fallback: {} }) || {}) }; }
const save = () => call('state.set', { key: 'russian.progress', value: prog });
function mark(table, key, right) {
  const c = table[key] || { box: 0, due: 0, seen: 0 };
  c.seen++;
  c.box = right ? Math.min(c.box + 1, DAYS.length - 1) : 1;
  c.due = Date.now() + (right ? DAYS[c.box] * DAY : 0);
  table[key] = c;
  save();
}
const shuffle = (a) => { const b = [...a]; for (let i = b.length - 1; i > 0; i--) { const j = Math.floor(Math.random() * (i + 1)); [b[i], b[j]] = [b[j], b[i]]; } return b; };
const known = (key) => (prog.words[key] || {}).box >= 2;

// ------------------------------------------------------------------ the page
function openRussian() {
  return tabs.open({
    id: 'russian', kind: 'russian', title: 'Russian', session: { kind: 'page:learn.russian' },
    async render(el) {
      await load();
      findVoice();
      if (window.speechSynthesis && !voice) window.speechSynthesis.onvoiceschanged = () => { if (findVoice() && this.draw) this.draw(); };
      this.mode = 'alphabet';
      this.topic = 'All';
      this.phonetic = true;
      this.page = h('div', { class: 'page russian' });
      el.append(this.page);
      this.draw = () => draw(this);
      this.draw();
    },
  });
}

function header(t) {
  const modes = [['alphabet', 'Alphabet'], ['words', 'Words'], ['type', 'Type it']];
  const tabsRow = h('div', { class: 'choices', role: 'group', 'aria-label': 'What to practise' }, modes.map(([v, label]) => {
    const b = h('button', { type: 'button', class: 'choice', 'aria-pressed': String(t.mode === v) }, label);
    b.addEventListener('click', () => { t.mode = v; t.card = null; t.draw(); });
    return b;
  }));
  const lettersKnown = ALPHABET.filter((a) => (prog.letters[a[0]] || {}).box >= 2).length;
  const wordsKnown = WORDS.filter((w) => known(`${w[0]}|ru`)).length;
  return h('div', { class: 'ru-head' },
    h('h1', {}, 'Русский', h('span', { class: 'muted small' }, ' · Russian')),
    tabsRow,
    h('span', { class: 'muted small' }, `${lettersKnown}/${ALPHABET.length} letters · ${wordsKnown}/${WORDS.length} words known`),
    h('span', { class: 'grow' }),
    h('button', { class: 'btn small', type: 'button', title: 'The grammar, a note at a time (the Russian-Path vault)', onclick: async () => { const { openGuide } = await import('./guides.js'); openGuide('Russian Start Here'); } }, 'The course notes'));
}

function draw(t) {
  clear(t.page);
  t.page.append(header(t));
  if (!voice) t.page.append(h('p', { class: 'muted small' }, 'No Russian voice for 🔊 on this computer. On Windows: Settings → Time & language → Speech → Add voices → Russian. On Linux: install speech-dispatcher with espeak-ng (sudo apt install espeak-ng speech-dispatcher-espeak-ng).'));
  if (t.mode === 'alphabet') alphabet(t);
  else if (t.mode === 'words') words(t);
  else typeIt(t);
}

// ------------------------------------------------------------------ alphabet
function nextLetter() {
  // the least known first; a little randomness so it isn't always in order
  const scored = ALPHABET.map((a) => ({ a, s: ((prog.letters[a[0]] || {}).box || 0) + Math.random() * 1.5 }));
  scored.sort((x, y) => x.s - y.s);
  return scored[0].a;
}
function alphabet(t) {
  if (!t.card) {
    const a = nextLetter();
    const forward = Math.random() < 0.6;
    const others = shuffle(ALPHABET.filter((x) => x !== a)).slice(0, 3);
    t.card = { a, forward, options: shuffle([a, ...others]), answered: null };
  }
  const { a, forward, options, answered } = t.card;
  const box = h('div', { class: 'ru-card' });
  box.append(h('div', { class: 'muted small' }, forward ? 'Which sound is this letter?' : 'Which letter makes this sound?'),
    h('div', { class: forward ? 'ru-big' : 'ru-sound' }, forward ? a[0] : a[2]));
  const opts = h('div', { class: 'ru-options' });
  for (const o of options) {
    const right = o === a;
    const cls = answered ? (right ? ' right' : o === answered ? ' wrong' : '') : '';
    opts.append(h('button', { type: 'button', class: `btn ru-option${forward ? '' : ' ru-letter'}${cls}`, disabled: !!answered, onclick: () => {
      t.card.answered = o;
      mark(prog.letters, a[0], right);
      if (voice) say(a[3]);
      t.draw();
    } }, forward ? o[2] : o[0]));
  }
  box.append(opts);
  if (answered) {
    box.append(h('div', { class: 'ru-reveal' },
      h('p', {}, h('span', { class: 'ru-mid' }, a[0]), ` is ${a[2]}. `, h('span', { class: 'ru-mid' }, a[3]), ` (${toLatin(a[3])}) means "${a[4]}". `, speakBtn(a[3])),
      a[5] ? h('p', { class: 'muted' }, a[5]) : null,
      h('button', { class: 'btn primary', type: 'button', onclick: () => { t.card = null; t.draw(); } }, 'Next')));
    setTimeout(() => { const n = t.page.querySelector('.ru-reveal .btn.primary'); if (n) n.focus(); }, 0);
  }
  t.page.append(box, alphabetTable());
}
function alphabetTable() {
  const d = h('details', { class: 'ru-table' }, h('summary', {}, 'The whole alphabet'));
  const tbl = h('table', {});
  for (const a of ALPHABET) {
    const c = prog.letters[a[0]] || {};
    tbl.append(h('tr', { class: c.box >= 2 ? 'known' : '' }, h('td', { class: 'ru-mid' }, a[0]), h('td', {}, a[2]), h('td', {}, a[3], ' ', h('span', { class: 'muted small' }, `${toLatin(a[3])}, ${a[4]}`)), h('td', { class: 'muted small' }, a[5])));
  }
  d.append(tbl);
  return d;
}

// ------------------------------------------------------------------ words
function pool(t) { return WORDS.filter((w) => t.topic === 'All' || w[2] === t.topic); }
function nextWord(t) {
  const now = Date.now();
  const cards = [];
  for (const w of pool(t)) {
    const ru = prog.words[`${w[0]}|ru`];
    cards.push({ w, dir: 'ru', c: ru });
    if (known(`${w[0]}|ru`)) cards.push({ w, dir: 'en', c: prog.words[`${w[0]}|en`] });
  }
  const due = cards.filter((x) => x.c && x.c.due <= now).sort((a, b) => a.c.box - b.c.box || a.c.due - b.c.due);
  if (due.length) return due[Math.floor(Math.random() * Math.min(3, due.length))];
  const fresh = cards.filter((x) => !x.c);
  if (fresh.length) return fresh[0];
  return null;
}
function words(t) {
  const topics = ['All', ...new Set(WORDS.map((w) => w[2]))];
  const sel = h('select', { class: 'field small', title: 'Topic' }, topics.map((x) => h('option', { value: x, selected: x === t.topic }, x)));
  sel.addEventListener('change', () => { t.topic = sel.value; t.card = null; t.draw(); });
  t.page.append(h('div', { class: 'row' }, h('span', { class: 'muted small' }, 'Topic'), sel,
    h('span', { class: 'muted small' }, 'New words come in order; ones you know come back after 1, 2, 4, 8, 16 days; a miss comes back today.')));
  if (!t.card) {
    const n = nextWord(t);
    if (!n) { t.page.append(h('div', { class: 'ru-card' }, h('p', {}, 'Nothing due in this topic. Come back tomorrow, or pick another topic.'))); return; }
    if (n.dir === 'ru') {
      const others = shuffle(WORDS.filter((x) => x !== n.w && x[1] !== n.w[1])).sort((x, y) => (x[2] === n.w[2] ? -1 : 0) - (y[2] === n.w[2] ? -1 : 0)).slice(0, 3);
      t.card = { ...n, options: shuffle([n.w, ...others]) };
    } else t.card = { ...n };
  }
  const { w, dir, options, answered, typed } = t.card;
  const key = `${w[0]}|${dir}`;
  const box = h('div', { class: 'ru-card' });
  if (dir === 'ru') {
    box.append(h('div', { class: 'muted small' }, `What does it mean? (${w[2]})`),
      h('div', { class: 'ru-word' }, w[0], ' ', speakBtn(w[0])),
      h('details', { class: 'ru-hint' }, h('summary', { class: 'small' }, 'Show it in Latin letters'), h('span', {}, toLatin(w[0]))));
    const opts = h('div', { class: 'ru-options' });
    for (const o of options) {
      const right = o === w;
      const cls = answered ? (right ? ' right' : o === answered ? ' wrong' : '') : '';
      opts.append(h('button', { type: 'button', class: `btn ru-option${cls}`, disabled: !!answered, onclick: () => {
        t.card.answered = o; mark(prog.words, key, right); if (voice) say(w[0]); t.draw();
      } }, o[1]));
    }
    box.append(opts);
  } else {
    box.append(h('div', { class: 'muted small' }, `In Russian? (${w[2]})`), h('div', { class: 'ru-sound' }, w[1]));
    const input = russianInput(t, (value) => {
      const right = sameRussian(value, w[0]);
      t.card.answered = right ? 'right' : 'wrong';
      t.card.typed = value;
      mark(prog.words, key, right);
      if (voice) say(w[0]);
      t.draw();
    }, answered ? typed : '');
    box.append(input);
  }
  if (answered) {
    const right = dir === 'ru' ? answered === w : answered === 'right';
    box.append(h('div', { class: 'ru-reveal' + (right ? ' ok' : '') },
      h('p', {}, right ? '✓ ' : '✗ ', h('span', { class: 'ru-mid' }, w[0]), ` (${toLatin(w[0])}) = ${w[1]} `, speakBtn(w[0])),
      dir === 'en' && !right ? h('p', { class: 'muted' }, `You typed ${typed || '(nothing)'}. Stress marks and ё/е don't matter; spelling does.`) : null,
      h('button', { class: 'btn primary', type: 'button', onclick: () => { t.card = null; t.draw(); } }, 'Next')));
    setTimeout(() => { const n = t.page.querySelector('.ru-reveal .btn.primary'); if (n) n.focus(); }, 0);
  }
  t.page.append(box);
}

// A text box that turns Latin letters into Cyrillic as you type (if on)
function russianInput(t, onSubmit, value = '') {
  const input = h('input', { class: 'field ru-input', type: 'text', value, spellcheck: 'false', autocomplete: 'off', placeholder: t.phonetic ? 'Type with Latin letters: privet → привет' : 'Type in Russian' });
  input.addEventListener('input', () => {
    if (!t.phonetic) return;
    const at = input.selectionStart;
    const before = input.value.slice(0, at);
    // wait while a multi-letter sound may still be coming (s → sh → shch)
    const pending = /(s|sh|shc|y|z|k|t|c|e)$/i.exec(before);
    const head = pending ? before.slice(0, before.length - pending[0].length) : before;
    const conv = toCyrillic(head) + (pending ? pending[0] : '');
    input.value = conv + input.value.slice(at);
    input.setSelectionRange(conv.length, conv.length);
  });
  input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { input.value = t.phonetic ? toCyrillic(input.value) : input.value; onSubmit(input.value); } });
  const phon = h('label', { class: 'check small' }, h('input', { type: 'checkbox', checked: t.phonetic, onchange: (e) => { t.phonetic = e.target.checked; input.placeholder = t.phonetic ? 'Type with Latin letters: privet → привет' : 'Type in Russian'; input.focus(); } }), ' phonetic typing');
  setTimeout(() => input.focus(), 0);
  return h('div', { class: 'ru-typing' }, input, h('div', { class: 'row' },
    h('button', { class: 'btn primary', type: 'button', onclick: () => { input.value = t.phonetic ? toCyrillic(input.value) : input.value; onSubmit(input.value); } }, 'Check'), phon,
    h('details', { class: 'small' }, h('summary', {}, 'Which keys?'), h('p', { class: 'muted' }, 'a б=b в=v г=g д=d е=e (ye) ё=yo ж=zh з=z и=i й=j к=k л=l м=m н=n о=o п=p р=r с=s т=t у=u ф=f х=kh (or h) ц=ts (or c) ч=ch ш=sh щ=shch (or w) ъ=# ы=y ь=\' э=eh ю=yu я=ya (or q)'))));
}

// ------------------------------------------------------------------ type it
function typeIt(t) {
  if (!t.card || t.card.kind !== 'type') {
    const w = WORDS[Math.floor(Math.random() * WORDS.length)];
    t.card = { kind: 'type', w };
  }
  const { w, answered, typed } = t.card;
  const box = h('div', { class: 'ru-card' }, h('div', { class: 'muted small' }, `Type it in Cyrillic (${w[1]})`), h('div', { class: 'ru-word' }, w[0], ' ', speakBtn(w[0])),
    russianInput(t, (value) => {
      t.card.answered = sameRussian(value, w[0]) ? 'right' : 'wrong';
      t.card.typed = value;
      if (t.card.answered === 'right') { prog.typed = (prog.typed || 0) + 1; save(); }
      t.draw();
    }, answered ? typed : ''));
  if (answered) {
    box.append(h('div', { class: 'ru-reveal' + (answered === 'right' ? ' ok' : '') },
      h('p', {}, answered === 'right' ? `✓ ${prog.typed} typed right so far.` : `✗ You typed ${typed || '(nothing)'}; it's ${stripStress(w[0])}.`),
      h('button', { class: 'btn primary', type: 'button', onclick: () => { t.card = null; t.draw(); } }, 'Next')));
    setTimeout(() => { const n = t.page.querySelector('.ru-reveal .btn.primary'); if (n) n.focus(); }, 0);
  }
  t.page.append(box);
}

export function initRussian() {
  command('learn.russian', 'Learn Russian: the alphabet, words, typing', [], openRussian);
}
export { openRussian };
