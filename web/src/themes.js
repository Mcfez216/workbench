// The looks. Each is a complete colour set: the window, the editor's
// syntax, git diffs, the terminal's 16 colours, mail, IRC and the guides all
// read these variables, so switching theme switches everything at once.
//
// The retro looks (Blue installer, Turbo C++, Norton Commander, Amber CRT)
// are built from a 16-colour palette. Two palettes:
//   soft  (default) the same hues, toned down for a modern LCD: no pure
//         #0000AA blue or #FFFF55 yellow at full brightness, off-white text,
//         lighter drop shadows. Still unmistakably DOS.
//   vga   the real CGA/VGA values, for the full 1991 experience.
// The retro looks can also use a smooth modern font instead of the VGA
// pixel font (which is only sharp at 16px or 32px).

const VGA = {
  black: '#000000', navy: '#000080', blue: '#0000AA', green: '#00AA00', cyan: '#00AAAA', red: '#AA0000', magenta: '#AA00AA',
  brown: '#AA5500', grey: '#AAAAAA', dgrey: '#555555', bblue: '#5555FF', bgreen: '#55FF55', bcyan: '#55FFFF',
  bred: '#FF5555', bmagenta: '#FF55FF', yellow: '#FFFF55', white: '#FFFFFF',
  shadow: '#000000', shadowOff: '16px',
};
// Same roles, LCD-friendly: every colour keeps its hue, saturation and
// brightness come down, and the contrast between text and background stays
// well above WCAG AA without the glare.
const SOFT = {
  black: '#0c0f1a', navy: '#19234b', blue: '#1f2c5a', green: '#3f8a60', cyan: '#3b8790', red: '#a94a4a', magenta: '#8d5794',
  brown: '#9a6f3c', grey: '#b3b8c4', dgrey: '#565e74', bblue: '#8098e8', bgreen: '#95d4a6', bcyan: '#93d3db',
  bred: '#ef8d8d', bmagenta: '#d9a2df', yellow: '#ecd085', white: '#e3e6ee',
  shadow: 'rgba(3, 5, 14, 0.55)', shadowOff: '8px',
};
export const PALETTES = { soft: 'Soft (easy on an LCD)', vga: 'Authentic VGA' };

// "Colour by language" (Settings → Look, off unless you turn it on): the
// theme's main colour follows the language switch. C is a lighter blue,
// C++ the theme's own dark blue, Rust a burnt orange. In the retro looks
// the palette's blues are swapped, so the whole screen changes; in the
// others the accents do (tabs, titles, the mode badge, focused buttons).
// The CRTs are one colour by design and stay that way. Text stays at the same
// contrast: the new backgrounds are as dark as the blue they replace.
export const LANG_COLOURS = {
  soft: {
    c: { blue: '#2a4f8c', navy: '#203f72', bblue: '#9cb8f2' },
    rust: { blue: '#7a3a14', navy: '#5c2b0e', bblue: '#f2a66a' }, rustMatch: '#4f6a9a',
  },
  vga: {
    c: { blue: '#0050C0', navy: '#003A90', bblue: '#77AAFF' },
    rust: { blue: '#A04000', navy: '#783000', bblue: '#FF9955' }, rustMatch: '#0000AA',
  },
  modern: { c: '#7dcfff', cpp: '#7aa2f7', rust: '#ff9e64' },
  calm: { c: '#9cc3dc', cpp: '#8fa8c4', rust: '#d49a6e' },
  studio: { c: '#1a6fb5', cpp: '#0a3f96', rust: '#a3440c' },
  classic: { c: '#1a6fb5', cpp: '#000080', rust: '#9a4410' },
  paper: { c: '#1769aa', cpp: '#2a4b8d', rust: '#a8480f' },
  monokai: { c: '#8ce0f5', cpp: '#66b2ff', rust: '#fd971f' },
};
function accentVars(base, colour, darkText) {
  return { ...base, accent: colour, 'menu-hot': colour, 'panel-title': colour, 'side-dir': colour, 'tab-border': colour,
    'mode-bg': colour, 'mode-fg': darkText, 'button-focus-bg': colour, 'button-focus-fg': darkText, 'dialog-title': colour,
    'callout-title': colour, 'syn-heading': colour, 'gutter-active': colour,
    // a title bar takes the colour itself; headings on grey stay readable
    ...(base['title-from'] ? { 'title-from': colour, 'dialog-title': base['dialog-title'] } : {}) };
}
function byLanguage(t, name, palette, lang) {
  if (!lang || lang === 'cpp' && t.retro) return t;
  if (!t.retro) {
    const colour = LANG_COLOURS[name][lang];
    return colour ? { ...t, vars: accentVars(t.vars, colour, t.vars['editor-bg']) } : t;
  }
  // brown (the bracket-match colour) would vanish on an orange screen
  if (lang === 'rust' && !t.fixedPalette) return { ...t, vars: { ...t.vars, 'match-bg': LANG_COLOURS[palette === 'vga' ? 'vga' : 'soft'].rustMatch } };
  return t;
}

const ansiOf = (P) => [P.black, P.red, P.green, P.brown, P.blue, P.magenta, P.cyan, P.grey,
  P.dgrey, P.bred, P.bgreen, P.yellow, P.bblue, P.bmagenta, P.bcyan, P.white];
const VGA_FONT = '"Kernel Path VGA", "DejaVu Sans Mono", monospace';
const MODERN_FONT = '"JetBrains Mono", "Fira Code", "Source Code Pro", "Cascadia Mono", "Adwaita Mono", "DejaVu Sans Mono", monospace';

// The parts every retro look shares
const common = (P) => ({
  'diff-add-bg': 'transparent', 'diff-del-bg': 'transparent', 'diff-add-fg': P.bgreen, 'diff-del-fg': P.bred,
  'term-bg': P.black, 'term-fg': P.grey, shadow: P.shadow, 'shadow-off': P.shadowOff,
  'callout-bg': P.grey, 'callout-fg': P.black, 'callout-title': P.blue,
  'callout-sw-bg': P.cyan, 'callout-sw-fg': P.black, 'callout-sw-title': P.navy,
  'callout-warn-bg': P.red, 'callout-warn-fg': P.white, 'callout-warn-title': P.yellow,
  'code-bg': P.black, 'code-fg': P.grey, 'bevel-light': P.white, 'bevel-dark': P.black,
  radius: '0px', 'frame-width': '3px', 'ws-bad': P.red, 'match-bg': P.brown, 'bracket-bg': P.cyan,
  'syn-heading': P.yellow, 'syn-link': P.bcyan, 'menu-disabled': P.dgrey,
});

const RETRO = {
  blue: {
    label: 'Blue installer',
    vars: (P) => ({
      ...common(P),
      bg: P.blue, fg: P.white, muted: P.grey, accent: P.yellow, link: P.bcyan, error: P.bred, warn: P.yellow, ok: P.bgreen, info: P.bcyan,
      desk: P.blue,
      'menu-bg': P.grey, 'menu-fg': P.black, 'menu-hot': P.red, 'menu-sel-bg': P.blue, 'menu-sel-fg': P.white,
      'panel-bg': P.blue, 'panel-fg': P.white, 'panel-title': P.yellow, 'panel-border': P.bcyan,
      'side-bg': P.grey, 'side-fg': P.black, 'side-sel-bg': P.blue, 'side-sel-fg': P.white, 'side-hover-bg': P.cyan, 'side-dir': P.blue, 'side-head': P.blue, 'side-border': P.white,
      'tab-bg': P.blue, 'tab-fg': P.grey, 'tab-active-bg': P.grey, 'tab-active-fg': P.black, 'tab-border': P.bcyan,
      'editor-bg': P.blue, 'editor-fg': P.white, 'gutter-bg': P.blue, 'gutter-fg': P.cyan, 'gutter-active': P.yellow,
      cursor: P.yellow, selection: P.dgrey, 'active-line': P.navy, ruler: P.bblue,
      'syn-keyword': P.yellow, 'syn-type': P.bgreen, 'syn-string': P.bcyan, 'syn-number': P.bmagenta, 'syn-comment': P.grey,
      'syn-preproc': P.bmagenta, 'syn-function': P.white, 'syn-variable': P.white, 'syn-operator': P.white, 'syn-punct': P.grey,
      'syn-constant': P.bmagenta,
      'diff-hunk-fg': P.black, 'diff-hunk-bg': P.grey, 'diff-meta': P.yellow, 'diff-ctx': P.grey,
      'status-bg': P.grey, 'status-fg': P.black, 'mode-bg': P.blue, 'mode-fg': P.white,
      'fkey-num-bg': P.black, 'fkey-num-fg': P.white, 'fkey-label-bg': P.grey, 'fkey-label-fg': P.black,
      'dialog-bg': P.grey, 'dialog-fg': P.black, 'dialog-title': P.blue,
      'button-bg': P.grey, 'button-fg': P.black, 'button-focus-bg': P.blue, 'button-focus-fg': P.white,
      'input-bg': P.blue, 'input-fg': P.white, 'input-border': P.black,
      'quote-1': P.bcyan, 'quote-2': P.bgreen, 'quote-3': P.yellow, 'inline-code': P.bcyan,
      'scroll-thumb': P.grey, 'scroll-track': P.blue,
    }),
    nicks: (P) => [P.bcyan, P.bgreen, P.yellow, P.bmagenta, P.bred, P.white, P.cyan, P.grey],
  },

  turbo: {
    label: 'Turbo C++',
    vars: (P) => ({
      ...common(P),
      bg: P.blue, fg: P.yellow, muted: P.grey, accent: P.white, link: P.bcyan, error: P.bred, warn: P.yellow, ok: P.bgreen, info: P.bcyan,
      desk: P.grey,
      'menu-bg': P.grey, 'menu-fg': P.black, 'menu-hot': P.red, 'menu-sel-bg': P.green, 'menu-sel-fg': P.black,
      'panel-bg': P.blue, 'panel-fg': P.yellow, 'panel-title': P.white, 'panel-border': P.white,
      'side-bg': P.cyan, 'side-fg': P.black, 'side-sel-bg': P.blue, 'side-sel-fg': P.yellow, 'side-hover-bg': P.bcyan, 'side-dir': P.white, 'side-head': P.white, 'side-border': P.white,
      'tab-bg': P.grey, 'tab-fg': P.black, 'tab-active-bg': P.blue, 'tab-active-fg': P.white, 'tab-border': P.white,
      'editor-bg': P.blue, 'editor-fg': P.yellow, 'gutter-bg': P.blue, 'gutter-fg': P.grey, 'gutter-active': P.white,
      cursor: P.yellow, selection: P.black, 'active-line': P.navy, ruler: P.cyan,
      'syn-keyword': P.white, 'syn-type': P.white, 'syn-string': P.bcyan, 'syn-number': P.bcyan, 'syn-comment': P.grey,
      'syn-preproc': P.bgreen, 'syn-function': P.yellow, 'syn-variable': P.yellow, 'syn-operator': P.yellow, 'syn-punct': P.yellow,
      'syn-constant': P.bcyan, 'syn-heading': P.white,
      'diff-hunk-fg': P.black, 'diff-hunk-bg': P.cyan, 'diff-meta': P.white, 'diff-ctx': P.grey,
      'status-bg': P.grey, 'status-fg': P.black, 'mode-bg': P.green, 'mode-fg': P.black,
      'fkey-num-bg': P.grey, 'fkey-num-fg': P.red, 'fkey-label-bg': P.grey, 'fkey-label-fg': P.black,
      'dialog-bg': P.grey, 'dialog-fg': P.black, 'dialog-title': P.navy,
      'button-bg': P.green, 'button-fg': P.black, 'button-focus-bg': P.green, 'button-focus-fg': P.white,
      'input-bg': P.blue, 'input-fg': P.white, 'input-border': P.blue,
      'quote-1': P.bcyan, 'quote-2': P.bgreen, 'quote-3': P.white, 'inline-code': P.bcyan,
      'scroll-thumb': P.cyan, 'scroll-track': P.blue,
    }),
    nicks: (P) => [P.bcyan, P.bgreen, P.white, P.bmagenta, P.bred, P.yellow, P.cyan, P.grey],
  },

  norton: {
    label: 'Norton Commander',
    vars: (P) => ({
      ...common(P),
      bg: P.blue, fg: P.bcyan, muted: P.cyan, accent: P.yellow, link: P.white, error: P.bred, warn: P.yellow, ok: P.bgreen, info: P.white,
      desk: P.black,
      'menu-bg': P.cyan, 'menu-fg': P.black, 'menu-hot': P.yellow, 'menu-sel-bg': P.black, 'menu-sel-fg': P.white,
      'panel-bg': P.blue, 'panel-fg': P.bcyan, 'panel-title': P.yellow, 'panel-border': P.bcyan,
      'side-bg': P.blue, 'side-fg': P.bcyan, 'side-sel-bg': P.cyan, 'side-sel-fg': P.black, 'side-hover-bg': P.navy, 'side-dir': P.white, 'side-head': P.yellow, 'side-border': P.bcyan,
      'tab-bg': P.blue, 'tab-fg': P.cyan, 'tab-active-bg': P.cyan, 'tab-active-fg': P.black, 'tab-border': P.bcyan,
      'editor-bg': P.blue, 'editor-fg': P.bcyan, 'gutter-bg': P.blue, 'gutter-fg': P.cyan, 'gutter-active': P.yellow,
      cursor: P.white, selection: P.black, 'active-line': P.navy, ruler: P.cyan,
      'syn-keyword': P.white, 'syn-type': P.yellow, 'syn-string': P.bgreen, 'syn-number': P.bmagenta, 'syn-comment': P.cyan,
      'syn-preproc': P.bmagenta, 'syn-function': P.white, 'syn-variable': P.bcyan, 'syn-operator': P.white, 'syn-punct': P.bcyan,
      'syn-constant': P.bmagenta, 'syn-link': P.white,
      'diff-hunk-fg': P.black, 'diff-hunk-bg': P.cyan, 'diff-meta': P.yellow, 'diff-ctx': P.bcyan,
      'status-bg': P.cyan, 'status-fg': P.black, 'mode-bg': P.black, 'mode-fg': P.white,
      'fkey-num-bg': P.black, 'fkey-num-fg': P.white, 'fkey-label-bg': P.cyan, 'fkey-label-fg': P.black,
      'dialog-bg': P.grey, 'dialog-fg': P.black, 'dialog-title': P.black,
      'button-bg': P.grey, 'button-fg': P.black, 'button-focus-bg': P.cyan, 'button-focus-fg': P.black,
      'input-bg': P.cyan, 'input-fg': P.black, 'input-border': P.cyan,
      'quote-1': P.white, 'quote-2': P.bgreen, 'quote-3': P.yellow, 'inline-code': P.white,
      'scroll-thumb': P.cyan, 'scroll-track': P.blue,
    }),
    nicks: (P) => [P.white, P.bgreen, P.yellow, P.bmagenta, P.bred, P.bcyan, P.grey, P.bblue],
  },
};

// Monochrome monitors, like a Hercules card on a phosphor screen: amber, and
// green (P1). Dark and low-glare by nature, so each has one palette.
const AMBER = {
  bg: '#15100a', hi: '#f2b65a', fg: '#e0a54c', mid: '#b98536', lo: '#7a5826', dim: '#3a2a14', line: '#21180d', deep: '#0e0a05',
};
const GREEN = {
  bg: '#0a130c', hi: '#7df09a', fg: '#5fd07c', mid: '#46a560', lo: '#358049', dim: '#173a20', line: '#102016', deep: '#050a06',
};
const greenVars = () => ({ ...crtVars(GREEN), 'menu-hot': '#063d12', 'match-bg': '#1d4a29', 'diff-add-bg': '#0f2615',
  'dialog-bg': '#0f1d13', 'callout-bg': '#0f1d13', 'callout-sw-bg': '#0d2418', ok: '#a8f0b8', 'callout-sw-title': '#a8f0b8' });
function crtVars(A) {
  return {
    bg: A.bg, fg: A.fg, muted: A.lo, accent: A.hi, link: A.hi, error: '#ff7b5c', warn: '#f5cf6b', ok: '#c9d36a', info: A.hi,
    desk: A.deep,
    'menu-bg': A.mid, 'menu-fg': A.deep, 'menu-hot': '#5a1d00', 'menu-sel-bg': A.deep, 'menu-sel-fg': A.hi, 'menu-disabled': A.dim,
    'panel-bg': A.bg, 'panel-fg': A.fg, 'panel-title': A.hi, 'panel-border': A.lo,
    'side-bg': A.deep, 'side-fg': A.fg, 'side-sel-bg': A.mid, 'side-sel-fg': A.deep, 'side-hover-bg': A.line, 'side-dir': A.hi, 'side-head': A.hi, 'side-border': A.lo,
    'tab-bg': A.deep, 'tab-fg': A.lo, 'tab-active-bg': A.mid, 'tab-active-fg': A.deep, 'tab-border': A.lo,
    'editor-bg': A.bg, 'editor-fg': A.fg, 'gutter-bg': A.bg, 'gutter-fg': A.dim, 'gutter-active': A.mid,
    cursor: A.hi, selection: A.dim, 'active-line': A.line, ruler: A.dim, 'ws-bad': '#5a2412', 'match-bg': '#4a3414', 'bracket-bg': A.dim,
    'syn-keyword': A.hi, 'syn-type': A.hi, 'syn-string': A.mid, 'syn-number': A.hi, 'syn-comment': A.lo,
    'syn-preproc': A.mid, 'syn-function': A.fg, 'syn-variable': A.fg, 'syn-operator': A.fg, 'syn-punct': A.mid,
    'syn-constant': A.hi, 'syn-heading': A.hi, 'syn-link': A.hi,
    'diff-add-fg': A.hi, 'diff-add-bg': '#231a0b', 'diff-del-fg': '#ff7b5c', 'diff-del-bg': '#2a120a',
    'diff-hunk-fg': A.deep, 'diff-hunk-bg': A.mid, 'diff-meta': A.hi, 'diff-ctx': A.mid,
    'status-bg': A.mid, 'status-fg': A.deep, 'mode-bg': A.deep, 'mode-fg': A.hi,
    'fkey-num-bg': A.deep, 'fkey-num-fg': A.hi, 'fkey-label-bg': A.mid, 'fkey-label-fg': A.deep,
    'dialog-bg': '#20180c', 'dialog-fg': A.fg, 'dialog-title': A.hi, 'bevel-light': A.mid, 'bevel-dark': A.deep, shadow: 'rgba(0,0,0,0.6)', 'shadow-off': '8px',
    'button-bg': A.dim, 'button-fg': A.hi, 'button-focus-bg': A.mid, 'button-focus-fg': A.deep,
    'input-bg': A.deep, 'input-fg': A.hi, 'input-border': A.lo,
    'term-bg': A.deep, 'term-fg': A.fg,
    'quote-1': A.hi, 'quote-2': A.mid, 'quote-3': A.lo,
    'callout-bg': '#20180c', 'callout-fg': A.fg, 'callout-title': A.hi,
    'callout-sw-bg': '#1b1a0c', 'callout-sw-fg': A.fg, 'callout-sw-title': '#c9d36a',
    'callout-warn-bg': '#2a120a', 'callout-warn-fg': A.fg, 'callout-warn-title': '#ff7b5c',
    'code-bg': A.deep, 'code-fg': A.fg, 'inline-code': A.hi,
    radius: '0px', 'frame-width': '3px', 'scroll-thumb': A.lo, 'scroll-track': A.deep,
  };
}

const MODERN = {
  bg: '#16161e', fg: '#c0caf5', muted: '#565f89', accent: '#7aa2f7', link: '#7dcfff', error: '#f7768e', warn: '#e0af68', ok: '#9ece6a', info: '#7dcfff',
  desk: '#16161e',
  'menu-bg': '#16161e', 'menu-fg': '#a9b1d6', 'menu-hot': '#7aa2f7', 'menu-sel-bg': '#283457', 'menu-sel-fg': '#c0caf5', 'menu-disabled': '#3b4261',
  'panel-bg': '#1a1b26', 'panel-fg': '#c0caf5', 'panel-title': '#7aa2f7', 'panel-border': '#292e42',
  'side-bg': '#16161e', 'side-fg': '#a9b1d6', 'side-sel-bg': '#283457', 'side-sel-fg': '#c0caf5', 'side-hover-bg': '#1f2335', 'side-dir': '#7aa2f7', 'side-head': '#565f89', 'side-border': '#292e42',
  'tab-bg': '#16161e', 'tab-fg': '#565f89', 'tab-active-bg': '#1a1b26', 'tab-active-fg': '#c0caf5', 'tab-border': '#7aa2f7',
  'editor-bg': '#1a1b26', 'editor-fg': '#c0caf5', 'gutter-bg': '#1a1b26', 'gutter-fg': '#3b4261', 'gutter-active': '#737aa2',
  cursor: '#c0caf5', selection: '#283457', 'active-line': '#1e2030', ruler: '#292e42', 'ws-bad': '#5c2a35', 'match-bg': '#3d59a1', 'bracket-bg': '#3b4261',
  'syn-keyword': '#bb9af7', 'syn-type': '#2ac3de', 'syn-string': '#9ece6a', 'syn-number': '#ff9e64', 'syn-comment': '#565f89',
  'syn-preproc': '#7dcfff', 'syn-function': '#7aa2f7', 'syn-variable': '#c0caf5', 'syn-operator': '#89ddff', 'syn-punct': '#a9b1d6',
  'syn-constant': '#ff9e64', 'syn-heading': '#7aa2f7', 'syn-link': '#7dcfff',
  'diff-add-fg': '#9ece6a', 'diff-add-bg': '#20303b', 'diff-del-fg': '#f7768e', 'diff-del-bg': '#37222c',
  'diff-hunk-fg': '#7aa2f7', 'diff-hunk-bg': '#1f2335', 'diff-meta': '#e0af68', 'diff-ctx': '#a9b1d6',
  'status-bg': '#16161e', 'status-fg': '#a9b1d6', 'mode-bg': '#7aa2f7', 'mode-fg': '#16161e',
  'fkey-num-bg': '#16161e', 'fkey-num-fg': '#565f89', 'fkey-label-bg': '#16161e', 'fkey-label-fg': '#a9b1d6',
  'dialog-bg': '#1f2335', 'dialog-fg': '#c0caf5', 'dialog-title': '#7aa2f7', 'bevel-light': '#3b4261', 'bevel-dark': '#3b4261', shadow: 'rgba(0,0,0,0.5)', 'shadow-off': '0px',
  'button-bg': '#292e42', 'button-fg': '#c0caf5', 'button-focus-bg': '#7aa2f7', 'button-focus-fg': '#16161e',
  'input-bg': '#16161e', 'input-fg': '#c0caf5', 'input-border': '#3b4261',
  'term-bg': '#16161e', 'term-fg': '#c0caf5',
  'quote-1': '#7dcfff', 'quote-2': '#9ece6a', 'quote-3': '#e0af68',
  'callout-bg': '#1f2335', 'callout-fg': '#c0caf5', 'callout-title': '#7aa2f7',
  'callout-sw-bg': '#16302f', 'callout-sw-fg': '#c0caf5', 'callout-sw-title': '#73daca',
  'callout-warn-bg': '#3b2028', 'callout-warn-fg': '#c0caf5', 'callout-warn-title': '#f7768e',
  'code-bg': '#16161e', 'code-fg': '#a9b1d6', 'inline-code': '#7dcfff',
  radius: '6px', 'frame-width': '1px', 'scroll-thumb': '#3b4261', 'scroll-track': '#16161e',
};

// The themes that aren't DOS and came later are described by their parts
// (desk, bars, lists, page, code colours); this spells out the variables.
function fromParts(T) {
  const { code: c } = T;
  return {
    ...MODERN,
    bg: T.page, fg: T.text, muted: T.dim, accent: T.accent, link: T.link, error: T.red, warn: T.amber, ok: T.green, info: T.link, desk: T.desk,
    'on-bright': T.light ? '#ffffff' : '#000000',
    'menu-bg': T.bar, 'menu-fg': T.barText, 'menu-hot': T.barText, 'menu-sel-bg': T.sel, 'menu-sel-fg': T.selText, 'menu-disabled': T.faint,
    'panel-bg': T.page, 'panel-fg': T.text, 'panel-title': T.accent, 'panel-border': T.line,
    'side-bg': T.side, 'side-fg': T.text, 'side-sel-bg': T.pick, 'side-sel-fg': T.pickText, 'side-hover-bg': T.hover, 'side-dir': T.accent, 'side-head': T.dim, 'side-border': T.line,
    'tab-bg': T.bar, 'tab-fg': T.barText, 'tab-active-bg': T.page, 'tab-active-fg': T.text, 'tab-border': T.accent,
    'editor-bg': T.page, 'editor-fg': T.text, 'gutter-bg': T.gutter || T.page, 'gutter-fg': T.gutterText, 'gutter-active': T.text,
    cursor: T.text, selection: T.selection, 'active-line': T.activeLine, ruler: T.line, 'ws-bad': T.badSpace, 'match-bg': T.match, 'bracket-bg': T.bracket,
    'syn-keyword': c.keyword, 'syn-type': c.type, 'syn-string': c.string, 'syn-number': c.number, 'syn-comment': c.comment,
    'syn-preproc': c.preproc, 'syn-function': c.fn, 'syn-variable': T.text, 'syn-operator': c.operator, 'syn-punct': T.text,
    'syn-constant': c.number, 'syn-heading': T.accent, 'syn-link': T.link,
    'diff-add-fg': T.addText || T.green, 'diff-add-bg': T.add, 'diff-del-fg': T.delText || T.red, 'diff-del-bg': T.del,
    'diff-hunk-fg': T.barText, 'diff-hunk-bg': T.bar, 'diff-meta': T.amber, 'diff-ctx': T.text,
    'status-bg': T.bar, 'status-fg': T.barText, 'mode-bg': T.accent, 'mode-fg': T.onAccent,
    'fkey-num-bg': T.bar, 'fkey-num-fg': T.barDim, 'fkey-label-bg': T.bar, 'fkey-label-fg': T.barText,
    'dialog-bg': T.box, 'dialog-fg': T.barText, 'dialog-title': T.accent, 'bevel-light': T.lineLight || T.line, 'bevel-dark': T.lineDark || T.line, shadow: T.light ? 'rgba(0,0,0,0.25)' : 'rgba(0,0,0,0.5)',
    'button-bg': T.button, 'button-fg': T.barText, 'button-focus-bg': T.accent, 'button-focus-fg': T.onAccent,
    'input-bg': T.field, 'input-fg': T.text, 'input-border': T.lineDark || T.line,
    'term-bg': T.page, 'term-fg': T.text,
    'quote-1': T.link, 'quote-2': T.green, 'quote-3': T.amber,
    'callout-bg': T.note, 'callout-fg': T.text, 'callout-title': T.accent,
    'callout-sw-bg': T.add, 'callout-sw-fg': T.text, 'callout-sw-title': T.addText || T.green,
    'callout-warn-bg': T.del, 'callout-warn-fg': T.text, 'callout-warn-title': T.delText || T.red,
    'code-bg': T.codeBg, 'code-fg': T.text, 'inline-code': c.string,
    radius: T.radius, 'scroll-thumb': T.thumb, 'scroll-track': T.track,
    ...(T.title ? { 'title-from': T.title[0], 'title-to': T.title[1], 'bar-from': T.barFrom || T.bar, 'bar-to': T.barTo || T.bar, 'hover-line': T.hoverLine || T.line } : {}),
  };
}
// a terminal on a light page: white and yellow have to be darker to be read
const LIGHT_ANSI = ['#000000', '#b01818', '#0b6e1c', '#7a5a00', '#0a3fb0', '#8a1a8a', '#0a6a7a', '#5a5a5a',
  '#666666', '#c42222', '#127a26', '#856200', '#1f56d0', '#a02aa0', '#0f7686', '#303030'];
const LATER = {
  // The Windows XP years: beige and blue, gradients on the bars, a white
  // editor with blue keywords, green comments and dark red strings
  studio: {
    parts: {
      light: true, page: '#ffffff', text: '#1a1a1a', dim: '#5f5d52', faint: '#8a8778', accent: '#0a3f96', onAccent: '#ffffff', link: '#0a50b8',
      red: '#b01818', amber: '#7d5800', green: '#0b6e1c', desk: '#8f9db8',
      bar: '#ece9d8', barText: '#1a1a1a', barDim: '#5f5d52', barFrom: '#fbfaf5', barTo: '#d9d5bf',
      sel: '#c1d2ee', selText: '#101010', hoverLine: '#316ac5', side: '#ffffff', pick: '#316ac5', pickText: '#ffffff', hover: '#e3ebf9',
      line: '#aca899', lineLight: '#ffffff', lineDark: '#7f9db9', gutter: '#f5f4ec', gutterText: '#6d7f92',
      selection: '#b5cdf0', activeLine: '#f3f6fc', badSpace: '#f6c9c9', match: '#d5e2b8', bracket: '#c9d8f0',
      add: '#e2f3df', del: '#fbe3e1', note: '#eef3fb', box: '#ece9d8', button: '#f6f5ef', field: '#ffffff', codeBg: '#f7f6f0',
      radius: '3px', thumb: '#b9c9ea', track: '#f1f0ea', title: ['#0a3f96', '#5b8fe0'],
      code: { keyword: '#0000ff', type: '#1f6f86', string: '#a31515', number: '#6f008a', comment: '#007000', preproc: '#0000ff', fn: '#1a1a1a', operator: '#1a1a1a' },
    },
    nicks: ['#0a3f96', '#0b6e1c', '#a31515', '#6f008a', '#7d5800', '#1f6f86', '#b0306a', '#4a4a4a'],
  },
  // The late 90s: grey, raised and sunken edges, navy title bars, teal desktop
  classic: {
    parts: {
      light: true, page: '#ffffff', text: '#000000', dim: '#505050', faint: '#808080', accent: '#000080', onAccent: '#ffffff', link: '#0000c0',
      red: '#a00000', amber: '#6e5000', green: '#006000', desk: '#008080',
      bar: '#c0c0c0', barText: '#000000', barDim: '#404040',
      sel: '#000080', selText: '#ffffff', side: '#ffffff', pick: '#000080', pickText: '#ffffff', hover: '#e0e0e0',
      line: '#808080', lineLight: '#ffffff', lineDark: '#808080', gutter: '#c0c0c0', gutterText: '#404040',
      selection: '#b8b8e8', activeLine: '#f4f4f4', badSpace: '#ffc8c8', match: '#ffffa0', bracket: '#c8d8c8',
      add: '#ddf2dd', del: '#fbe0e0', note: '#f0f0f0', box: '#c0c0c0', button: '#c0c0c0', field: '#ffffff', codeBg: '#f0f0f0',
      radius: '0px', thumb: '#c0c0c0', track: '#e4e4e4', title: ['#000080', '#1084d0'],
      code: { keyword: '#0000ff', type: '#0000ff', string: '#800000', number: '#800080', comment: '#007000', preproc: '#0000ff', fn: '#000000', operator: '#000000' },
    },
    nicks: ['#000080', '#006000', '#a00000', '#800080', '#6e5000', '#006868', '#a02060', '#404040'],
  },
  paper: {
    parts: {
      light: true, page: '#fbf9f4', text: '#2b2a27', dim: '#66625a', faint: '#98938a', accent: '#2a4b8d', onAccent: '#ffffff', link: '#1c5f94',
      red: '#a8322c', amber: '#7a5600', green: '#35691f', desk: '#efebe2',
      bar: '#efebe2', barText: '#3a3833', barDim: '#66625a', sel: '#d9e2f1', selText: '#1f2b45', side: '#f5f2ea', pick: '#d9e2f1', pickText: '#1f2b45', hover: '#ebe6da',
      line: '#d8d2c4', gutterText: '#8a857a', selection: '#cfdcf2', activeLine: '#f3efe6', badSpace: '#f2cfc9', match: '#ecdfae', bracket: '#d5dfcf',
      add: '#e4efdc', del: '#f7e1dc', note: '#f1eee4', box: '#fbf9f4', button: '#ebe6da', field: '#ffffff', codeBg: '#f3efe6',
      radius: '6px', thumb: '#cfc8b8', track: '#f5f2ea',
      code: { keyword: '#7a3e9d', type: '#1f6b75', string: '#35691f', number: '#9c4a10', comment: '#6d695f', preproc: '#1c5f94', fn: '#2a4b8d', operator: '#2b2a27' },
    },
    nicks: ['#2a4b8d', '#35691f', '#a8322c', '#7a3e9d', '#7a5600', '#1f6b75', '#9c4a10', '#66625a'],
  },
  monokai: {
    parts: {
      page: '#272822', text: '#f8f8f2', dim: '#a19d86', faint: '#6b6857', accent: '#66d9ef', onAccent: '#1e1f1c', link: '#66d9ef',
      red: '#ff6d9c', amber: '#e6db74', green: '#a6e22e', desk: '#1e1f1c',
      bar: '#1e1f1c', barText: '#d6d5cb', barDim: '#a19d86', sel: '#49483e', selText: '#f8f8f2', side: '#21221d', pick: '#49483e', pickText: '#f8f8f2', hover: '#33342c',
      line: '#3e3f36', gutterText: '#7c7965', selection: '#49483e', activeLine: '#2f3029', badSpace: '#5c2438', match: '#5a5636', bracket: '#4d5a3a',
      add: '#2c3a1c', del: '#43222e', note: '#2f3029', box: '#2f3029', button: '#3e3f36', field: '#1e1f1c', codeBg: '#1e1f1c',
      radius: '5px', thumb: '#49483e', track: '#1e1f1c',
      code: { keyword: '#ff5c96', type: '#66d9ef', string: '#e6db74', number: '#b795ff', comment: '#a19d86', preproc: '#ff5c96', fn: '#a6e22e', operator: '#ff5c96' },
    },
    nicks: ['#66d9ef', '#a6e22e', '#e6db74', '#ff6d9c', '#b795ff', '#fd971f', '#a19d86', '#f8f8f2'],
    ansi: ['#1e1f1c', '#ff5c96', '#a6e22e', '#e6db74', '#66b2ff', '#b795ff', '#66d9ef', '#d6d5cb', '#7c7965', '#ff6d9c', '#b9ee4c', '#f0e68c', '#8cc6ff', '#cbb0ff', '#8ce6f7', '#f8f8f2'],
  },
};

// The theme list everyone else reads. Retro entries are filled in for the
// palette in use by applyTheme(); the label and flags never change.
export const THEMES = {
  blue: { label: 'Blue installer', retro: true, frame: 'double', cursorStyle: 'underline' },
  turbo: { label: 'Turbo C++', retro: true, frame: 'double', cursorStyle: 'underline' },
  norton: { label: 'Norton Commander', retro: true, frame: 'double', cursorStyle: 'underline' },
  amber: { label: 'Amber CRT', retro: true, frame: 'double', cursorStyle: 'underline', fixedPalette: true },
  modern: { label: 'Modern (Vim-style)', retro: false, frame: 'solid', cursorStyle: 'block' },
  calm: { label: 'Calm (low contrast)', retro: false, frame: 'solid', cursorStyle: 'block' },
  studio: { label: 'Studio 2005', retro: false, light: true, era: 'studio', frame: 'solid', cursorStyle: 'bar' },
  classic: { label: 'Classic 98', retro: false, light: true, era: 'classic', frame: 'solid', cursorStyle: 'bar' },
  paper: { label: 'Paper (light)', retro: false, light: true, frame: 'solid', cursorStyle: 'bar' },
  monokai: { label: 'Monokai', retro: false, frame: 'solid', cursorStyle: 'bar' },
  green: { label: 'Green CRT', retro: true, frame: 'double', cursorStyle: 'underline', fixedPalette: true },
};

// every colour of a theme (exported for the tests, which check they can be read)
export function resolve(name, palette, lang = null) {
  return byLanguage(resolveBase(name, palette, lang), name, palette, lang);
}
function resolveBase(name, palette, lang) {
  const t = THEMES[name];
  const base = palette === 'vga' ? VGA : SOFT;
  // colour by language, in the retro looks: the blues are swapped
  const swap = lang && LANG_COLOURS[palette === 'vga' ? 'vga' : 'soft'][lang];
  const P = swap ? { ...base, ...swap } : base;
  if (name === 'modern') {
    return { ...t, vars: MODERN, nicks: ['#7aa2f7', '#9ece6a', '#e0af68', '#bb9af7', '#f7768e', '#7dcfff', '#ff9e64', '#73daca'],
      ansi: ['#15161e', '#f7768e', '#9ece6a', '#e0af68', '#7aa2f7', '#bb9af7', '#7dcfff', '#a9b1d6', '#414868', '#f7768e', '#9ece6a', '#e0af68', '#7aa2f7', '#bb9af7', '#7dcfff', '#c0caf5'],
      selection: { bg: '#283457' } };
  }
  if (name === 'calm') {
    // warm greys, muted colours, no pure black or white: easy for long sessions
    const C = { bg: '#2a2c2f', bg2: '#25272a', bg3: '#313438', line: '#3a3d42', fg: '#cfcac0', dim: '#8f8a80', faint: '#5f6166', blue: '#8fa8c4', green: '#9fb88f', amber: '#d1b07c', rose: '#cc9a9a', violet: '#b4a2c6', teal: '#8fbcb5' };
    const vars = { ...MODERN,
      bg: C.bg2, fg: C.fg, muted: C.dim, accent: C.blue, link: C.teal, error: C.rose, warn: C.amber, ok: C.green, info: C.teal, desk: C.bg2,
      'menu-bg': C.bg2, 'menu-fg': C.fg, 'menu-hot': C.blue, 'menu-sel-bg': C.line, 'menu-sel-fg': C.fg, 'menu-disabled': C.faint,
      'panel-bg': C.bg, 'panel-fg': C.fg, 'panel-title': C.blue, 'panel-border': C.line,
      'side-bg': C.bg2, 'side-fg': C.fg, 'side-sel-bg': C.line, 'side-sel-fg': C.fg, 'side-hover-bg': C.bg3, 'side-dir': C.blue, 'side-head': C.dim, 'side-border': C.line,
      'tab-bg': C.bg2, 'tab-fg': C.dim, 'tab-active-bg': C.bg, 'tab-active-fg': C.fg, 'tab-border': C.blue,
      'editor-bg': C.bg, 'editor-fg': C.fg, 'gutter-bg': C.bg, 'gutter-fg': C.faint, 'gutter-active': C.dim,
      cursor: C.fg, selection: '#3d4450', 'active-line': '#2f3135', ruler: C.line, 'ws-bad': '#4a3434', 'match-bg': '#3f4a58', 'bracket-bg': C.line,
      'syn-keyword': C.violet, 'syn-type': C.teal, 'syn-string': C.green, 'syn-number': C.amber, 'syn-comment': C.dim,
      'syn-preproc': C.teal, 'syn-function': C.blue, 'syn-variable': C.fg, 'syn-operator': C.fg, 'syn-punct': C.dim, 'syn-constant': C.amber, 'syn-heading': C.blue, 'syn-link': C.teal,
      'diff-add-fg': C.green, 'diff-add-bg': '#2d3a2d', 'diff-del-fg': C.rose, 'diff-del-bg': '#3d2d2d', 'diff-hunk-fg': C.blue, 'diff-hunk-bg': C.bg3, 'diff-meta': C.amber, 'diff-ctx': C.fg,
      'status-bg': C.bg2, 'status-fg': C.dim, 'mode-bg': C.line, 'mode-fg': C.fg,
      'fkey-num-bg': C.bg2, 'fkey-num-fg': C.faint, 'fkey-label-bg': C.bg2, 'fkey-label-fg': C.dim,
      'dialog-bg': C.bg3, 'dialog-fg': C.fg, 'dialog-title': C.blue, 'bevel-light': C.line, 'bevel-dark': C.line, shadow: 'rgba(0,0,0,0.35)',
      'button-bg': C.line, 'button-fg': C.fg, 'button-focus-bg': C.blue, 'button-focus-fg': C.bg2,
      'input-bg': C.bg2, 'input-fg': C.fg, 'input-border': C.line, 'term-bg': C.bg2, 'term-fg': C.fg,
      'quote-1': C.teal, 'quote-2': C.green, 'quote-3': C.amber,
      'callout-bg': C.bg3, 'callout-fg': C.fg, 'callout-title': C.blue, 'callout-sw-bg': '#2c3533', 'callout-sw-fg': C.fg, 'callout-sw-title': C.teal,
      'callout-warn-bg': '#3a2f2f', 'callout-warn-fg': C.fg, 'callout-warn-title': C.rose, 'code-bg': C.bg2, 'code-fg': C.fg, 'inline-code': C.teal,
      'scroll-thumb': C.line, 'scroll-track': C.bg2 };
    return { ...t, vars, nicks: [C.blue, C.green, C.amber, C.violet, C.rose, C.teal, C.dim, C.fg],
      ansi: [C.bg2, C.rose, C.green, C.amber, C.blue, C.violet, C.teal, C.fg, C.faint, C.rose, C.green, C.amber, C.blue, C.violet, C.teal, '#e2ddd3'],
      selection: { bg: '#3d4450' } };
  }
  if (LATER[name]) {
    const L = LATER[name];
    return { ...t, vars: fromParts(L.parts), nicks: L.nicks, ansi: L.ansi || LIGHT_ANSI, selection: { bg: L.parts.selection } };
  }
  if (name === 'green') {
    const A = GREEN;
    return { ...t, vars: greenVars(), nicks: [A.hi, A.fg, A.mid, '#c5f06b', '#ff9b7c', '#a8f0b8', A.lo, '#9ad8c0'],
      ansi: [A.deep, '#e07a5f', A.mid, '#a9b250', A.lo, '#6fae9a', '#5fc0a0', A.fg, A.dim, '#ff9b7c', A.hi, '#d3e37a', A.mid, '#93d3bd', '#8cf0cc', '#c8f7d4'],
      selection: { bg: A.mid, fg: A.deep } };
  }
  if (name === 'amber') {
    const A = AMBER;
    return { ...t, vars: crtVars(A), nicks: [A.hi, A.fg, A.mid, '#f5cf6b', '#ff7b5c', '#c9d36a', A.lo, '#d8b27a'],
      ansi: [A.deep, '#d9603f', '#a9b250', A.mid, A.lo, '#c2794a', '#c9a35a', A.fg, A.dim, '#ff7b5c', '#c9d36a', '#f5cf6b', A.mid, '#e09366', A.hi, '#f7d9a0'],
      selection: { bg: A.mid, fg: A.deep } };
  }
  return { ...t, vars: RETRO[name].vars(P), nicks: RETRO[name].nicks(base), ansi: ansiOf(base), selection: { bg: P.grey, fg: P.black } };
}

let current = 'blue';
let look = { palette: 'soft', retroFont: 'vga', langColours: false };
let lastSize = 16;
let themeLang = 'cpp';
let resolved = resolve('blue', 'soft');
const watchers = new Set();

// look: { palette: 'soft' | 'vga', retroFont: 'vga' | 'modern' }
export function applyTheme(name, fontSize = 16, lookOpts) {
  if (lookOpts) look = { ...look, ...lookOpts };
  current = THEMES[name] ? name : 'blue';
  lastSize = fontSize;
  const t = resolved = resolve(current, look.palette, look.langColours ? themeLang : null);
  const root = document.documentElement;
  root.style.setProperty('--on-bright', '#000000');
  for (const [k, v] of Object.entries(t.vars)) root.style.setProperty(`--${k}`, v);
  t.nicks.forEach((c, i) => root.style.setProperty(`--nick-${i}`, c));
  const pixel = t.retro && look.retroFont !== 'modern';
  root.style.setProperty('--font', pixel ? VGA_FONT : MODERN_FONT);
  // Pixel fonts are only sharp at whole multiples of 16px.
  const size = pixel ? (fontSize >= 24 ? 32 : 16) : fontSize;
  root.style.setProperty('--font-size', `${size}px`);
  root.dataset.theme = current;
  root.dataset.retro = t.retro ? 'yes' : 'no';
  root.dataset.pixel = pixel ? 'yes' : 'no';
  root.dataset.palette = t.retro && !t.fixedPalette ? look.palette : 'own';
  root.dataset.langColours = look.langColours && !t.fixedPalette ? themeLang : 'off';
  root.dataset.era = t.era || 'none';
  root.style.colorScheme = t.light ? 'light' : 'dark';
  for (const fn of watchers) fn(current, t);
}

// The language switch moved: with "Colour by language" on, repaint
export function setThemeLanguage(lang) {
  if (lang === themeLang) return;
  themeLang = lang;
  if (look.langColours) applyTheme(current, lastSize);
}

export function themeName() { return current; }
export function theme() { return resolved; }
export function lookOptions() { return { ...look }; }
// Does this theme + font combination use the pixel font (fixed sizes)?
export function usesPixelFont(name = current, retroFont = look.retroFont) { return !!(THEMES[name] && THEMES[name].retro && retroFont !== 'modern'); }
export function onThemeChange(fn) { watchers.add(fn); return () => watchers.delete(fn); }

// What xterm.js needs: concrete colours, not CSS variables.
export function terminalTheme() {
  const t = resolved;
  const a = t.ansi;
  return {
    background: t.vars['term-bg'], foreground: t.vars['term-fg'], cursor: t.vars['term-fg'], cursorAccent: t.vars['term-bg'],
    selectionBackground: t.selection.bg, selectionForeground: t.selection.fg,
    black: a[0], red: a[1], green: a[2], yellow: a[3], blue: a[4], magenta: a[5], cyan: a[6], white: a[7],
    brightBlack: a[8], brightRed: a[9], brightGreen: a[10], brightYellow: a[11], brightBlue: a[12], brightMagenta: a[13], brightCyan: a[14], brightWhite: a[15],
  };
}
