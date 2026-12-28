//! What a terminal shows. Programs print text with escape codes in it (move
//! there, red from here, clear the line); this keeps the screen those make,
//! and the lines that have scrolled off its top. It knows nothing of the
//! browser: terminal.rs draws it.

use std::collections::VecDeque;
use std::fmt::Write;

use unicode_width::UnicodeWidthChar;
use vte::{Params, Parser, Perform};

/// Lines kept above the screen
const HISTORY: usize = 5000;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Color {
    #[default]
    Usual,
    Index(u8),
    Rgb(u8, u8, u8),
}

pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4;
pub const UNDERLINE: u8 = 8;
pub const BLINK: u8 = 16;
pub const INVERSE: u8 = 32;
pub const HIDDEN: u8 = 64;
pub const STRIKE: u8 = 128;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub flags: u8,
}
impl Style {
    /// What erasing leaves: only the background
    fn erased(self) -> Style {
        Style { bg: self.bg, ..Style::default() }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub ch: char,
    /// Accents and such that go on top of it
    pub more: Option<Box<str>>,
    /// 2 for 漢; the cell after it is then 0
    pub width: u8,
    pub style: Style,
}
impl Cell {
    const fn new(ch: char, style: Style) -> Cell {
        Cell { ch, more: None, width: 1, style }
    }
}
static BLANK: Cell = Cell::new(' ', Style { fg: Color::Usual, bg: Color::Usual, flags: 0 });

/// Cells that were never written aren't there
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Line {
    cells: Vec<Cell>,
    /// The line above was full, and went on here
    pub wrapped: bool,
}
impl Line {
    fn blank(cols: usize, style: Style) -> Line {
        let style = style.erased();
        Line { cells: if style == Style::default() { vec![] } else { vec![Cell::new(' ', style); cols] }, wrapped: false }
    }
    pub fn get(&self, col: usize) -> &Cell {
        self.cells.get(col).unwrap_or(&BLANK)
    }
    fn at(&mut self, col: usize) -> &mut Cell {
        if self.cells.len() <= col {
            self.cells.resize(col + 1, BLANK.clone());
        }
        &mut self.cells[col]
    }
    /// Half of a wide character can't stay when its other half goes
    fn unpair(&mut self, col: usize) {
        match self.get(col).width {
            0 if col > 0 => {
                let style = self.get(col - 1).style;
                *self.at(col - 1) = Cell::new(' ', style);
            }
            2 if col + 1 < self.cells.len() => {
                let style = self.get(col + 1).style;
                *self.at(col + 1) = Cell::new(' ', style);
            }
            _ => {}
        }
    }
    fn erase(&mut self, from: usize, to: usize, style: Style) {
        if from >= to {
            return;
        }
        self.unpair(from);
        self.unpair(to - 1);
        let style = style.erased();
        if style == Style::default() && to >= self.cells.len() {
            self.cells.truncate(from);
        } else {
            self.at(to - 1);
            self.cells[from..to].fill(Cell::new(' ', style));
        }
    }
    /// Without the blanks at its end
    pub fn len(&self) -> usize {
        self.cells.iter().rposition(|c| *c != BLANK).map_or(0, |n| n + 1)
    }
    fn is_blank(&self) -> bool {
        self.len() == 0
    }
    pub fn text(&self, from: usize, to: usize) -> String {
        let mut s = String::new();
        for c in (from..to).map(|n| self.get(n)).filter(|c| c.width > 0) {
            s.push(c.ch);
            s.push_str(c.more.as_deref().unwrap_or(""));
        }
        s
    }
}

#[derive(Clone, Copy, Default)]
struct Cursor {
    row: usize,
    col: usize,
    /// It's past the last column: the next character starts a new line
    full: bool,
    style: Style,
    /// G0 and G1 draw lines instead of the small letters
    drawing: [bool; 2],
    shifted: usize,
    origin: bool,
}

/// There are two: the usual one, and the one full-screen programs use
#[derive(Default)]
struct Grid {
    /// The history, then the screen
    lines: VecDeque<Line>,
    /// How many the history has lost
    gone: usize,
    saved: Cursor,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Mouse {
    #[default]
    Off,
    /// Only that a button went down
    Presses,
    Clicks,
    Drags,
    Moves,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shape {
    Block,
    Underline,
    Bar,
}

/// What a program has switched on
pub struct Modes {
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub paste_marks: bool,
    pub focus: bool,
    pub mouse: Mouse,
    /// Mouse reports in the newer form, which has no limit of 223 columns
    pub mouse_sgr: bool,
    pub cursor: bool,
    /// Its own choice, if it made one
    pub shape: Option<Shape>,
    /// In the middle of drawing: don't show it yet
    pub drawing: bool,
    /// The wheel scrolls full-screen programs with the arrow keys
    pub wheel_arrows: bool,
    wrap: bool,
    insert: bool,
    newline: bool,
}
impl Default for Modes {
    fn default() -> Self {
        Modes {
            app_cursor: false,
            app_keypad: false,
            paste_marks: false,
            focus: false,
            mouse: Mouse::Off,
            mouse_sgr: false,
            cursor: true,
            shape: None,
            drawing: false,
            wheel_arrows: true,
            wrap: true,
            insert: false,
            newline: false,
        }
    }
}

pub struct Screen {
    parser: Parser,
    state: State,
}

pub struct State {
    pub rows: usize,
    pub cols: usize,
    main: Grid,
    other: Grid,
    /// A full-screen program has it
    pub full_screen: bool,
    cursor: Cursor,
    /// The part that scrolls: its first row and its last
    scrolls: (usize, usize),
    tabs: Vec<bool>,
    pub modes: Modes,
    /// The last character, which can be asked for again
    last: Option<char>,
    /// Text and background, for programs that want to know if it's a dark one
    pub colors: [(u8, u8, u8); 2],
    replies: String,
}

impl std::ops::Deref for Screen {
    type Target = State;
    fn deref(&self) -> &State {
        &self.state
    }
}
impl std::ops::DerefMut for Screen {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

impl Screen {
    pub fn new(rows: usize, cols: usize) -> Self {
        Screen { parser: Parser::new(), state: State::new(rows, cols) }
    }

    /// What the program printed. The answer is what the terminal has to say to
    /// that, as if it were typed.
    pub fn print(&mut self, text: &str) -> String {
        self.parser.advance(&mut self.state, text.as_bytes());
        std::mem::take(&mut self.state.replies)
    }
}

fn every_eighth(cols: usize) -> Vec<bool> {
    (0..cols).map(|c| c % 8 == 0).collect()
}

impl State {
    fn new(rows: usize, cols: usize) -> Self {
        let empty = || Grid { lines: vec![Line::default(); rows].into(), ..Grid::default() };
        State {
            rows,
            cols,
            main: empty(),
            other: empty(),
            full_screen: false,
            cursor: Cursor::default(),
            scrolls: (0, rows - 1),
            tabs: every_eighth(cols),
            modes: Modes::default(),
            last: None,
            colors: [(255, 255, 255), (0, 0, 0)],
            replies: String::new(),
        }
    }

    fn grid(&self) -> &Grid {
        if self.full_screen { &self.other } else { &self.main }
    }
    fn grid_mut(&mut self) -> &mut Grid {
        if self.full_screen { &mut self.other } else { &mut self.main }
    }

    /// How many lines are above the screen
    pub fn above(&self) -> usize {
        self.grid().lines.len() - self.rows
    }
    /// How many have been thrown away: added to a line's number, that stays the
    /// same while more is printed
    pub fn gone(&self) -> usize {
        self.grid().gone
    }
    /// Counted from the top of the history
    pub fn line(&self, n: usize) -> Option<&Line> {
        self.grid().lines.get(n)
    }
    pub fn count(&self) -> usize {
        self.grid().lines.len()
    }
    /// Row and column, on the screen
    pub fn cursor(&self) -> (usize, usize) {
        (self.cursor.row, self.cursor.col)
    }

    /// From one place (line, column) up to another. A line that went on in the
    /// next is one line.
    pub fn text(&self, from: (usize, usize), to: (usize, usize)) -> String {
        let mut s = String::new();
        for n in from.0..=to.0.min(self.count().saturating_sub(1)) {
            let Some(line) = self.line(n) else { break };
            let first = if n == from.0 { from.1 } else { 0 };
            let last = if n == to.0 { to.1.min(self.cols) } else { self.cols };
            let goes_on = n != to.0 && self.line(n + 1).is_some_and(|l| l.wrapped);
            let part = line.text(first, last.max(first));
            s.push_str(if goes_on { &part } else { part.trim_end_matches(' ') });
            if n != to.0 && !goes_on {
                s.push('\n');
            }
        }
        s
    }

    /// Only the line you're on stays, at the top
    pub fn clear(&mut self) {
        let (row, rows) = (self.cursor.row, self.rows);
        let at = self.above() + row;
        let grid = self.grid_mut();
        let mut line = std::mem::take(&mut grid.lines[at]);
        line.wrapped = false;
        grid.gone += at;
        grid.lines = vec![Line::default(); rows].into();
        grid.lines[0] = line;
        self.cursor.row = 0;
    }

    // ---- another size

    pub fn resize(&mut self, rows: usize, cols: usize) {
        if (rows, cols) == (self.rows, self.cols) {
            return;
        }
        // the cursor that's in use belongs to the grid that's shown
        let (mut main_cursor, mut other_cursor) = if self.full_screen { (self.main.saved, self.cursor) } else { (self.cursor, self.other.saved) };
        reflow(&mut self.main, &mut main_cursor, (self.rows, self.cols), (rows, cols));
        // full-screen programs draw theirs again
        let (grid, keep) = (&mut self.other, other_cursor.row.saturating_sub(rows - 1));
        grid.lines.drain(..keep);
        grid.lines.resize(rows, Line::default());
        for l in &mut grid.lines {
            l.unpair(cols);
            l.cells.truncate(cols);
        }
        other_cursor.row -= keep;
        for c in [&mut main_cursor, &mut other_cursor, &mut self.main.saved, &mut self.other.saved] {
            c.row = c.row.min(rows - 1);
            if c.col >= cols {
                c.col = cols - 1;
            }
            c.full = false;
        }
        if self.full_screen {
            (self.main.saved, self.cursor) = (main_cursor, other_cursor);
        } else {
            self.cursor = main_cursor;
        }
        let old = self.tabs.len();
        self.tabs.resize(cols, false);
        for (c, tab) in self.tabs.iter_mut().enumerate().skip(old) {
            *tab = c % 8 == 0;
        }
        (self.rows, self.cols) = (rows, cols);
        self.scrolls = (0, rows - 1);
    }

    // ---- moving and scrolling

    fn here(&mut self) -> &mut Line {
        let n = self.above() + self.cursor.row;
        &mut self.grid_mut().lines[n]
    }
    fn row(&mut self, row: usize) -> &mut Line {
        let n = self.above() + row;
        &mut self.grid_mut().lines[n]
    }

    fn go(&mut self, row: usize, col: usize) {
        let (first, last) = if self.cursor.origin { self.scrolls } else { (0, self.rows - 1) };
        self.cursor.row = (first + row).min(last);
        self.cursor.col = col.min(self.cols - 1);
        self.cursor.full = false;
    }
    fn go_col(&mut self, col: usize) {
        self.cursor.col = col.min(self.cols - 1);
        self.cursor.full = false;
    }
    fn up(&mut self, n: usize) {
        let stop = if self.cursor.row >= self.scrolls.0 { self.scrolls.0 } else { 0 };
        self.cursor.row = self.cursor.row.saturating_sub(n).max(stop);
        self.cursor.full = false;
    }
    fn down(&mut self, n: usize) {
        let stop = if self.cursor.row <= self.scrolls.1 { self.scrolls.1 } else { self.rows - 1 };
        self.cursor.row = (self.cursor.row + n).min(stop);
        self.cursor.full = false;
    }

    /// Rows `top` to `bottom` go up. What leaves the top of the screen goes to
    /// the history.
    fn scroll_up(&mut self, top: usize, bottom: usize, n: usize) {
        let (cols, style, keep) = (self.cols, self.cursor.style, top == 0 && !self.full_screen);
        for _ in 0..n.min(bottom - top + 1) {
            let above = self.above();
            let rows = self.rows;
            let grid = self.grid_mut();
            if keep {
                grid.lines.insert(above + bottom + 1, Line::blank(cols, style));
                if grid.lines.len() - rows > HISTORY {
                    grid.lines.pop_front();
                    grid.gone += 1;
                }
            } else {
                grid.lines.remove(above + top);
                grid.lines.insert(above + bottom, Line::blank(cols, style));
            }
        }
    }
    fn scroll_down(&mut self, top: usize, bottom: usize, n: usize) {
        let (cols, style, above) = (self.cols, self.cursor.style, self.above());
        let grid = self.grid_mut();
        for _ in 0..n.min(bottom - top + 1) {
            grid.lines.remove(above + bottom);
            grid.lines.insert(above + top, Line::blank(cols, style));
        }
    }

    fn next_line(&mut self) {
        if self.cursor.row == self.scrolls.1 {
            self.scroll_up(self.scrolls.0, self.scrolls.1, 1);
        } else if self.cursor.row < self.rows - 1 {
            self.cursor.row += 1;
        }
        self.cursor.full = false;
    }

    // ---- writing

    fn put(&mut self, c: char) {
        let c = if self.cursor.drawing[self.cursor.shifted] { drawn(c) } else { c };
        let width = c.width().unwrap_or(0);
        if width == 0 {
            let mut col = if self.cursor.full { self.cursor.col } else { self.cursor.col.saturating_sub(1) };
            if self.here().get(col).width == 0 {
                col = col.saturating_sub(1);
            }
            let cell = self.here().at(col);
            let mut more = cell.more.take().map(String::from).unwrap_or_default();
            if more.len() < 64 {
                more.push(c);
            }
            cell.more = Some(more.into());
            return;
        }
        let (cols, style) = (self.cols, self.cursor.style);
        if self.modes.wrap && (self.cursor.full || self.cursor.col + width > cols) {
            self.next_line();
            self.cursor.col = 0;
            self.here().wrapped = true;
        }
        let col = self.cursor.col;
        if col + width > cols {
            return;
        }
        if self.modes.insert {
            self.insert_blanks(width);
        }
        let line = self.here();
        line.unpair(col);
        if width == 2 {
            line.unpair(col + 1);
            *line.at(col + 1) = Cell { width: 0, ..Cell::new(' ', style) };
        }
        *line.at(col) = Cell { width: width as u8, ..Cell::new(c, style) };
        self.last = Some(c);
        self.cursor.full = col + width >= cols;
        self.cursor.col = (col + width).min(cols - 1);
    }

    fn insert_blanks(&mut self, n: usize) {
        let (cols, col, style) = (self.cols, self.cursor.col, self.cursor.style.erased());
        let line = self.here();
        if line.get(col).width == 0 {
            line.unpair(col);
        }
        line.at(cols - 1);
        for _ in 0..n.min(cols - col) {
            line.cells.insert(col, Cell::new(' ', style));
        }
        line.unpair(cols);
        line.cells.truncate(cols);
    }
    fn delete_chars(&mut self, n: usize) {
        let (cols, col, style) = (self.cols, self.cursor.col, self.cursor.style.erased());
        let n = n.min(cols - col);
        let line = self.here();
        line.at(cols - 1);
        line.unpair(col);
        line.unpair(col + n - 1);
        line.cells.drain(col..col + n);
        line.cells.resize(cols, Cell::new(' ', style));
    }

    fn erase_line(&mut self, what: u16) {
        let (cols, col, style) = (self.cols, self.cursor.col, self.cursor.style);
        let line = self.here();
        match what {
            0 => line.erase(col, cols, style),
            1 => line.erase(0, col + 1, style),
            2 => line.erase(0, cols, style),
            _ => {}
        }
        if what != 0 || col == 0 {
            line.wrapped = false;
        }
        self.cursor.full = false;
    }
    fn erase_screen(&mut self, what: u16) {
        let (cols, row, style) = (self.cols, self.cursor.row, self.cursor.style);
        let rows = match what {
            0 => row + 1..self.rows,
            1 => 0..row,
            2 => 0..self.rows,
            3 => {
                let above = self.above();
                let grid = self.grid_mut();
                grid.lines.drain(..above);
                grid.gone += above;
                return;
            }
            _ => return,
        };
        if what < 2 {
            self.erase_line(what);
        }
        for r in rows {
            *self.row(r) = Line::blank(cols, style);
        }
        self.cursor.full = false;
    }

    // ---- switches

    fn switch_screen(&mut self, full: bool, save: bool) {
        if full == self.full_screen {
            return;
        }
        if full {
            // where it was, for afterwards. The new one starts empty.
            if save {
                self.main.saved = self.cursor;
            }
            self.full_screen = true;
            self.other.lines = vec![Line::default(); self.rows].into();
        } else {
            self.full_screen = false;
            if save {
                self.cursor = self.main.saved;
            }
        }
        self.cursor.full = false;
    }

    /// None: nothing here knows it
    fn mode(&self, private: bool, n: u16) -> Option<bool> {
        let m = &self.modes;
        Some(match (private, n) {
            (false, 4) => m.insert,
            (false, 20) => m.newline,
            (true, 1) => m.app_cursor,
            (true, 6) => self.cursor.origin,
            (true, 7) => m.wrap,
            (true, 9) => m.mouse == Mouse::Presses,
            (true, 25) => m.cursor,
            (true, 66) => m.app_keypad,
            (true, 47 | 1047 | 1049) => self.full_screen,
            (true, 1000) => m.mouse == Mouse::Clicks,
            (true, 1002) => m.mouse == Mouse::Drags,
            (true, 1003) => m.mouse == Mouse::Moves,
            (true, 1004) => m.focus,
            (true, 1006) => m.mouse_sgr,
            (true, 1007) => m.wheel_arrows,
            (true, 2004) => m.paste_marks,
            (true, 2026) => m.drawing,
            _ => return None,
        })
    }

    fn set_mode(&mut self, private: bool, n: u16, on: bool) {
        let m = &mut self.modes;
        let mouse = |kind| if on { kind } else { Mouse::Off };
        match (private, n) {
            (false, 4) => m.insert = on,
            (false, 20) => m.newline = on,
            (true, 1) => m.app_cursor = on,
            (true, 6) => {
                self.cursor.origin = on;
                self.go(0, 0);
            }
            (true, 7) => m.wrap = on,
            (true, 9) => m.mouse = mouse(Mouse::Presses),
            (true, 25) => m.cursor = on,
            (true, 66) => m.app_keypad = on,
            (true, 47 | 1047) => self.switch_screen(on, false),
            (true, 1048) if on => self.save_cursor(),
            (true, 1048) => self.restore_cursor(),
            (true, 1049) => self.switch_screen(on, true),
            (true, 1000) => m.mouse = mouse(Mouse::Clicks),
            (true, 1002) => m.mouse = mouse(Mouse::Drags),
            (true, 1003) => m.mouse = mouse(Mouse::Moves),
            (true, 1004) => m.focus = on,
            (true, 1006) => m.mouse_sgr = on,
            (true, 1007) => m.wheel_arrows = on,
            (true, 2004) => m.paste_marks = on,
            (true, 2026) => m.drawing = on,
            _ => {}
        }
    }

    fn save_cursor(&mut self) {
        let c = self.cursor;
        self.grid_mut().saved = c;
    }
    fn restore_cursor(&mut self) {
        self.cursor = self.grid().saved;
        self.cursor.row = self.cursor.row.min(self.rows - 1);
        self.cursor.col = self.cursor.col.min(self.cols - 1);
    }

    fn reset(&mut self) {
        let (colors, main) = (self.colors, std::mem::take(&mut self.main));
        *self = State::new(self.rows, self.cols);
        self.colors = colors;
        self.main.gone = main.gone + main.lines.len();
    }

    fn look(&mut self, params: &Params) {
        let mut list = params.iter();
        while let Some(p) = list.next() {
            let s = &mut self.cursor.style;
            match p[0] {
                0 => *s = Style::default(),
                1 => s.flags |= BOLD,
                2 => s.flags |= DIM,
                3 => s.flags |= ITALIC,
                4 if p.get(1) == Some(&0) => s.flags &= !UNDERLINE,
                4 | 21 => s.flags |= UNDERLINE,
                5 | 6 => s.flags |= BLINK,
                7 => s.flags |= INVERSE,
                8 => s.flags |= HIDDEN,
                9 => s.flags |= STRIKE,
                22 => s.flags &= !(BOLD | DIM),
                23 => s.flags &= !ITALIC,
                24 => s.flags &= !UNDERLINE,
                25 => s.flags &= !BLINK,
                27 => s.flags &= !INVERSE,
                28 => s.flags &= !HIDDEN,
                29 => s.flags &= !STRIKE,
                n @ 30..=37 => s.fg = Color::Index(n as u8 - 30),
                n @ 40..=47 => s.bg = Color::Index(n as u8 - 40),
                n @ 90..=97 => s.fg = Color::Index(n as u8 - 90 + 8),
                n @ 100..=107 => s.bg = Color::Index(n as u8 - 100 + 8),
                39 => s.fg = Color::Usual,
                49 => s.bg = Color::Usual,
                n @ (38 | 48 | 58) => {
                    // 38;5;n, or all in one with colons: 38:2::r:g:b
                    let color = if p.len() > 1 {
                        exact(p[1], &p[2..], p.len() > 5)
                    } else {
                        let kind = list.next().map_or(0, |k| k[0]);
                        let numbers: Vec<u16> = list.by_ref().take(match kind { 2 => 3, 5 => 1, _ => 0 }).map(|k| k[0]).collect();
                        exact(kind, &numbers, false)
                    };
                    match (n, color) {
                        (38, Some(c)) => s.fg = c,
                        (48, Some(c)) => s.bg = c,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

fn exact(kind: u16, n: &[u16], space: bool) -> Option<Color> {
    let n = if space { &n[1..] } else { n };
    let byte = |i: usize| n.get(i).and_then(|v| u8::try_from(*v).ok());
    match kind {
        2 => Some(Color::Rgb(byte(0)?, byte(1)?, byte(2)?)),
        5 => Some(Color::Index(byte(0)?)),
        _ => None,
    }
}

/// The lines, broken again for another width. The cursor stays on its
/// character.
fn reflow(grid: &mut Grid, cursor: &mut Cursor, old: (usize, usize), (rows, cols): (usize, usize)) {
    let mut top = grid.lines.len() - old.0;
    let mut at = top + cursor.row;
    let was = grid.lines.len();
    while grid.lines.len() > at + 1 && grid.lines.back().is_some_and(Line::is_blank) {
        grid.lines.pop_back();
    }
    // was there room left under the text? Then the line at the top stays
    // there, and the history stays out of sight.
    let room = grid.lines.len() < was;
    if cols != old.1 {
        let mut lines = VecDeque::with_capacity(grid.lines.len());
        let mut col = cursor.col + usize::from(cursor.full);
        let (mut new_top, mut new_at, mut new_col) = (0, 0, 0);
        let mut from = std::mem::take(&mut grid.lines).into_iter().enumerate().peekable();
        while let Some((n, line)) = from.next() {
            let mut here = (n == at).then_some(col);
            let mut first = (n == top).then_some(0);
            let mut cells = line.cells;
            while let Some((n, next)) = from.next_if(|(_, l)| l.wrapped) {
                // a wide character may have left the last column free
                if cells.len() < old.1 && next.get(0).width != 2 {
                    cells.resize(old.1.max(cells.len()), BLANK.clone());
                }
                let before = cells.len();
                cells.extend(next.cells);
                if n == at {
                    here = Some(before + col);
                }
                if n == top {
                    first = Some(before);
                }
            }
            let long = cells.iter().rposition(|c| *c != BLANK).map_or(0, |n| n + 1);
            cells.truncate(long);
            let mut start = 0;
            loop {
                let mut end = (start + cols).min(cells.len());
                if end < cells.len() && cells[end].width == 0 && end > start + 1 {
                    end -= 1;
                }
                let last = end == cells.len();
                if let Some(c) = here.filter(|c| *c >= start && (last || *c < end)) {
                    (new_at, new_col) = (lines.len(), c - start);
                    here = None;
                }
                if first.is_some_and(|c| last || c < end) {
                    (new_top, first) = (lines.len(), None);
                }
                lines.push_back(Line { cells: cells[start..end].to_vec(), wrapped: start > 0 });
                start = end;
                if last {
                    break;
                }
            }
        }
        (top, at, col) = (new_top, new_at, new_col);
        cursor.col = col.min(cols - 1);
        grid.lines = lines;
    }
    let end = grid.lines.len();
    let least = end.saturating_sub(rows);
    let top = if room { top.max(least) } else { least }.min(at);
    grid.lines.resize(top + rows, Line::default());
    cursor.row = at - top;
    let extra = top.saturating_sub(HISTORY);
    grid.lines.drain(..extra);
    grid.gone += extra;
}

/// The other alphabet: `lqqk` is ┌──┐
fn drawn(c: char) -> char {
    const FROM_BACKTICK: [char; 31] = [
        '◆', '▒', '␉', '␌', '␍', '␊', '°', '±', '␤', '␋', '┘', '┐', '┌', '└', '┼', '⎺', '⎻', '─', '⎼', '⎽', '├', '┤', '┴', '┬', '│', '≤', '≥', 'π', '≠', '£', '·',
    ];
    (c as usize).checked_sub('`' as usize).and_then(|n| FROM_BACKTICK.get(n)).copied().unwrap_or(c)
}

impl Perform for State {
    fn print(&mut self, c: char) {
        self.put(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            8 => self.go_col(self.cursor.col.saturating_sub(1)),
            9 => {
                let next = (self.cursor.col + 1..self.cols).find(|c| self.tabs[*c]);
                self.cursor.col = next.unwrap_or(self.cols - 1);
            }
            10..=12 => {
                self.next_line();
                self.here().wrapped = false;
                if self.modes.newline {
                    self.cursor.col = 0;
                }
            }
            13 => self.go_col(0),
            14 => self.cursor.shifted = 1,
            15 => self.cursor.shifted = 0,
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, between: &[u8], ignore: bool, byte: u8) {
        if ignore {
            return;
        }
        match (between, byte) {
            ([], b'7') => self.save_cursor(),
            ([], b'8') => self.restore_cursor(),
            ([], b'D') => self.next_line(),
            ([], b'E') => {
                self.next_line();
                self.cursor.col = 0;
            }
            ([], b'H') => {
                let c = self.cursor.col;
                self.tabs[c] = true;
            }
            ([], b'M') if self.cursor.row == self.scrolls.0 => self.scroll_down(self.scrolls.0, self.scrolls.1, 1),
            ([], b'M') => self.up(1),
            ([], b'c') => self.reset(),
            ([], b'=') => self.modes.app_keypad = true,
            ([], b'>') => self.modes.app_keypad = false,
            ([b'('], set) => self.cursor.drawing[0] = set == b'0',
            ([b')'], set) => self.cursor.drawing[1] = set == b'0',
            ([b'#'], b'8') => {
                for r in 0..self.rows {
                    let cells = vec![Cell::new('E', Style::default()); self.cols];
                    *self.row(r) = Line { cells, wrapped: false };
                }
                self.go(0, 0);
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, between: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        let raw = |i: usize| params.iter().nth(i).map_or(0, |p| p[0]);
        // most count from 1, and mean 1 when they say nothing
        let n = |i: usize| usize::from(raw(i).max(1));
        let (row, col) = self.cursor();
        let (top, bottom) = self.scrolls;
        let inside = (top..=bottom).contains(&row);
        match (between, action) {
            ([], '@') => {
                self.insert_blanks(n(0));
                self.cursor.full = false;
            }
            ([], 'A') => self.up(n(0)),
            ([], 'B' | 'e') => self.down(n(0)),
            ([], 'C' | 'a') => self.go_col(col + n(0)),
            ([], 'D') => self.go_col(col.saturating_sub(n(0))),
            ([], 'E') => {
                self.down(n(0));
                self.cursor.col = 0;
            }
            ([], 'F') => {
                self.up(n(0));
                self.cursor.col = 0;
            }
            ([], 'G' | '`') => self.go_col(n(0) - 1),
            ([], 'H' | 'f') => self.go(n(0) - 1, n(1) - 1),
            ([], 'd') => self.go(n(0) - 1, col),
            ([], 'I') => (0..n(0).min(self.cols)).for_each(|_| self.execute(9)),
            ([], 'Z') => {
                for _ in 0..n(0).min(self.cols) {
                    let before = (0..self.cursor.col).rev().find(|c| self.tabs[*c]);
                    self.go_col(before.unwrap_or(0));
                }
            }
            ([] | [b'?'], 'J') => self.erase_screen(raw(0)),
            ([] | [b'?'], 'K') => self.erase_line(raw(0)),
            ([], 'L') if inside => {
                self.scroll_down(row, bottom, n(0));
                self.go_col(0);
            }
            ([], 'M') if inside => {
                // these go for good, not to the history
                let (cols, style, above) = (self.cols, self.cursor.style, self.above());
                let grid = self.grid_mut();
                for _ in 0..n(0).min(bottom - row + 1) {
                    grid.lines.remove(above + row);
                    grid.lines.insert(above + bottom, Line::blank(cols, style));
                }
                self.go_col(0);
            }
            ([], 'P') => {
                self.delete_chars(n(0));
                self.cursor.full = false;
            }
            ([], 'S') => self.scroll_up(top, bottom, n(0)),
            ([], 'T') => self.scroll_down(top, bottom, n(0)),
            ([], 'X') => {
                let (to, style) = ((col + n(0)).min(self.cols), self.cursor.style);
                self.here().erase(col, to, style);
                self.cursor.full = false;
            }
            ([], 'b') => {
                if let Some(c) = self.last {
                    (0..n(0).min(self.cols * self.rows)).for_each(|_| self.put(c));
                }
            }
            ([], 'c') if raw(0) == 0 => self.replies.push_str("\x1b[?1;2c"),
            ([b'>'], 'c') if raw(0) == 0 => self.replies.push_str("\x1b[>0;276;0c"),
            ([], 'g') => match raw(0) {
                0 => self.tabs[col] = false,
                3 => self.tabs.fill(false),
                _ => {}
            },
            ([] | [b'?'], 'h' | 'l') => {
                for p in params {
                    self.set_mode(!between.is_empty(), p[0], action == 'h');
                }
            }
            ([], 'm') => self.look(params),
            ([], 'n') if raw(0) == 5 => self.replies.push_str("\x1b[0n"),
            ([] | [b'?'], 'n') if raw(0) == 6 => {
                let row = if self.cursor.origin { row - top.min(row) } else { row };
                let mark = if between.is_empty() { "" } else { "?" };
                let _ = write!(self.replies, "\x1b[{mark}{};{}R", row + 1, col + 1);
            }
            ([b'$'] | [b'?', b'$'], 'p') => {
                let private = between.len() > 1;
                let state = self.mode(private, raw(0)).map_or(0, |on| if on { 1 } else { 2 });
                let _ = write!(self.replies, "\x1b[{}{};{state}$y", if private { "?" } else { "" }, raw(0));
            }
            ([b'!'], 'p') => {
                self.modes = Modes { paste_marks: self.modes.paste_marks, ..Modes::default() };
                self.scrolls = (0, self.rows - 1);
                self.cursor = Cursor { row, col, ..Cursor::default() };
                self.grid_mut().saved = Cursor::default();
            }
            ([b' '], 'q') => {
                self.modes.shape = match raw(0) {
                    1 | 2 => Some(Shape::Block),
                    3 | 4 => Some(Shape::Underline),
                    5 | 6 => Some(Shape::Bar),
                    _ => None,
                }
            }
            ([], 'r') => {
                let last = if raw(1) == 0 { self.rows } else { usize::from(raw(1)).min(self.rows) };
                if n(0) < last {
                    self.scrolls = (n(0) - 1, last - 1);
                    self.go(0, 0);
                }
            }
            ([], 's') => self.save_cursor(),
            ([], 'u') => self.restore_cursor(),
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], bell: bool) {
        // which colours have you got?
        let which = match params {
            [b"10", b"?"] => 0,
            [b"11", b"?"] => 1,
            _ => return,
        };
        let (r, g, b) = self.colors[which];
        let _ = write!(self.replies, "\x1b]{};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{}", which + 10, if bell { "\x07" } else { "\x1b\\" });
    }
}

// ---- keys and the mouse, as programs get them

#[derive(Clone, Copy, Default)]
pub struct Held {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// What a key sends. None for one that writes a character: the browser does
/// that, with whatever keyboard or input method you have.
/// `code` is the place on the keyboard: Ctrl+C works on a Russian one too.
pub fn key(key: &str, code: &str, held: Held, modes: &Modes) -> Option<String> {
    let Held { ctrl, alt, shift } = held;
    let with = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
    let arrow = |c: char| match (with, modes.app_cursor) {
        (1, false) => format!("\x1b[{c}"),
        (1, true) => format!("\x1bO{c}"),
        _ => format!("\x1b[1;{with}{c}"),
    };
    let tilde = |n: u8| if with == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{with}~") };
    let meta = |s: &str| if alt { format!("\x1b{s}") } else { s.into() };
    Some(match key {
        "ArrowUp" => arrow('A'),
        "ArrowDown" => arrow('B'),
        "ArrowRight" => arrow('C'),
        "ArrowLeft" => arrow('D'),
        "Home" => arrow('H'),
        "End" => arrow('F'),
        "Insert" => tilde(2),
        "Delete" => tilde(3),
        "PageUp" => tilde(5),
        "PageDown" => tilde(6),
        "Enter" => meta("\r"),
        "Escape" => meta("\x1b"),
        "Backspace" => meta(if ctrl { "\x08" } else { "\x7f" }),
        "Tab" if shift => "\x1b[Z".into(),
        "Tab" => "\t".into(),
        "F1" | "F2" | "F3" | "F4" => {
            let c = char::from(key.as_bytes()[1] - b'1' + b'P');
            if with == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{with}{c}") }
        }
        "F5" => tilde(15),
        "F6" => tilde(17),
        "F7" => tilde(18),
        "F8" => tilde(19),
        "F9" => tilde(20),
        "F10" => tilde(21),
        "F11" => tilde(23),
        "F12" => tilde(24),
        _ => {
            let mut letters = key.chars();
            let (Some(typed), None) = (letters.next(), letters.next()) else { return None };
            if !ctrl && !alt {
                return None;
            }
            let c = match code.strip_prefix("Key").and_then(|k| k.chars().next()) {
                Some(k) if !typed.is_ascii() => if shift { k } else { k.to_ascii_lowercase() },
                _ => typed,
            };
            if !ctrl {
                return Some(meta(c.encode_utf8(&mut [0; 4])));
            }
            let sent = match c {
                'a'..='z' | 'A'..='Z' => c.to_ascii_uppercase() as u8 - b'@',
                '@' | ' ' | '2' => 0,
                '[' | '3' => 27,
                '\\' | '4' | '|' => 28,
                ']' | '5' => 29,
                '^' | '6' => 30,
                '_' | '7' | '/' | '-' => 31,
                '8' => 127,
                _ => return None,
            };
            meta((sent as char).encode_utf8(&mut [0; 4]))
        }
    })
}

/// Text you paste. Shells that ask for it get it between marks, and wait for
/// your Enter; text that has the marks in it can't get out of them.
pub fn pasted(text: &str, modes: &Modes) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if modes.paste_marks { format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")) } else { text }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Click {
    Down(u8),
    Up(u8),
    /// With a button, or without
    Move(Option<u8>),
    /// Up or down
    Wheel(bool),
}

/// None: the program doesn't want to know
pub fn click(what: Click, row: usize, col: usize, held: Held, modes: &Modes) -> Option<String> {
    let wanted = match (modes.mouse, what) {
        (Mouse::Off, _) => false,
        (Mouse::Presses, w) => matches!(w, Click::Down(_)),
        (Mouse::Clicks, w) => !matches!(w, Click::Move(_)),
        (Mouse::Drags, w) => w != Click::Move(None),
        (Mouse::Moves, _) => true,
    };
    if !wanted {
        return None;
    }
    let mut n = match what {
        Click::Down(b) | Click::Up(b) => b,
        Click::Move(b) => 32 + b.unwrap_or(3),
        Click::Wheel(up) => 64 + u8::from(!up),
    };
    if modes.mouse != Mouse::Presses {
        n += 4 * u8::from(held.shift) + 8 * u8::from(held.alt) + 16 * u8::from(held.ctrl);
    }
    let up = matches!(what, Click::Up(_));
    if modes.mouse_sgr {
        return Some(format!("\x1b[<{n};{};{}{}", col + 1, row + 1, if up { 'm' } else { 'M' }));
    }
    if up {
        n |= 3;
    }
    // the old form: a byte for each, which must stay a plain one
    let place = |v: usize| u8::try_from(v + 33).ok().filter(|b| b.is_ascii()).map(char::from);
    Some(format!("\x1b[M{}{}{}", (n + 32) as char, place(col)?, place(row)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(rows: usize, cols: usize, text: &str) -> Screen {
        let mut s = Screen::new(rows, cols);
        s.print(text);
        s
    }
    /// The screen, without the blanks at the ends
    fn seen(s: &Screen) -> Vec<String> {
        (s.above()..s.count()).map(|n| s.line(n).unwrap().text(0, s.cols).trim_end().to_string()).collect()
    }
    fn all(s: &Screen) -> Vec<String> {
        (0..s.count()).map(|n| s.line(n).unwrap().text(0, s.cols).trim_end().to_string()).collect()
    }

    #[test]
    fn text_and_lines() {
        let s = screen(3, 12, "one\r\ntwo\ttab\rT\x08\x1b[2;3HO");
        assert_eq!(seen(&s), ["one", "TwO     tab", ""]);
        assert_eq!(s.cursor(), (1, 3));
    }

    #[test]
    fn long_lines_go_on_below() {
        let mut s = screen(3, 5, "abcde");
        assert_eq!(s.cursor(), (0, 4), "the cursor waits at the edge");
        s.print("fg");
        assert_eq!(seen(&s), ["abcde", "fg", ""]);
        assert_eq!(s.text((0, 0), (1, 5)), "abcdefg");
        // without wrapping the last column is written over
        assert_eq!(seen(&screen(2, 5, "\x1b[?7labcdefg")), ["abcdg", ""]);
    }

    #[test]
    fn what_scrolls_off_is_kept() {
        let mut s = screen(2, 5, "1\r\n2\r\n3\r\n4");
        assert_eq!((all(&s), s.above()), (["1", "2", "3", "4"].map(String::from).to_vec(), 2));
        // clear, as `clear` sends it
        s.print("\x1b[H\x1b[2J\x1b[3J");
        assert_eq!((all(&s), s.gone()), (vec![String::new(); 2], 2));
        let mut s = screen(2, 5, "");
        for n in 0..HISTORY + 10 {
            s.print(&format!("{n}\r\n"));
        }
        assert_eq!((s.above(), s.gone()), (HISTORY, 9));
        assert_eq!(s.line(0).unwrap().text(0, 5), "9    ");
    }

    #[test]
    fn a_part_that_scrolls() {
        let s = screen(4, 5, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[3;1H\nX");
        assert_eq!(seen(&s), ["a", "c", "X", "d"]);
        assert_eq!(s.above(), 0);
        let s = screen(4, 5, "a\r\nb\r\nc\r\nd\x1b[2;3r\x1b[2;1H\x1bMY");
        assert_eq!(seen(&s), ["a", "Y", "b", "d"]);
        // with a status line at the bottom, the rest still goes to the history
        let s = screen(3, 5, "a\r\nb\r\nst\x1b[1;2r\x1b[2;1H\nc");
        assert_eq!((all(&s), s.above()), (["a", "b", "c", "st"].map(String::from).to_vec(), 1));
    }

    #[test]
    fn inserting_and_deleting() {
        assert_eq!(seen(&screen(1, 6, "abcdef\x1b[1;2H\x1b[2@")), ["a  bcd"]);
        assert_eq!(seen(&screen(1, 6, "abcdef\x1b[1;2H\x1b[2P")), ["adef"]);
        assert_eq!(seen(&screen(1, 6, "abcdef\x1b[1;2H\x1b[2X")), ["a  def"]);
        assert_eq!(seen(&screen(1, 6, "abc\x1b[1;1H\x1b[4hXY")), ["XYabc"]);
        assert_eq!(seen(&screen(3, 3, "a\r\nb\r\nc\x1b[1;1H\x1b[L")), ["", "a", "b"]);
        let s = screen(3, 3, "a\r\nb\r\nc\x1b[1;1H\x1b[M");
        assert_eq!((seen(&s), s.above()), (["b", "c", ""].map(String::from).to_vec(), 0));
        assert_eq!(seen(&screen(1, 5, "-\x1b[4b")), ["-----"]);
    }

    #[test]
    fn erasing() {
        assert_eq!(seen(&screen(1, 6, "abcdef\x1b[1;3H\x1b[K")), ["ab"]);
        assert_eq!(seen(&screen(1, 6, "abcdef\x1b[1;3H\x1b[1K")), ["   def"]);
        assert_eq!(seen(&screen(3, 3, "aaa\r\nbbb\r\nccc\x1b[2;2H\x1b[J")), ["aaa", "b", ""]);
        assert_eq!(seen(&screen(3, 3, "aaa\r\nbbb\r\nccc\x1b[2;2H\x1b[1J")), ["", "  b", "ccc"]);
        // it leaves the background
        let s = screen(1, 4, "\x1b[44m\x1b[K");
        assert_eq!(s.line(0).unwrap().get(3).style.bg, Color::Index(4));
    }

    #[test]
    fn colours() {
        let of = |codes: &str| screen(1, 4, &format!("\x1b[{codes}mx")).line(0).unwrap().get(0).style;
        assert_eq!(of("1;31;42"), Style { fg: Color::Index(1), bg: Color::Index(2), flags: BOLD });
        assert_eq!(of("38;5;208"), Style { fg: Color::Index(208), ..Style::default() });
        assert_eq!(of("38;2;1;2;3;4"), Style { fg: Color::Rgb(1, 2, 3), flags: UNDERLINE, ..Style::default() });
        assert_eq!(of("38:2::1:2:3;7"), Style { fg: Color::Rgb(1, 2, 3), flags: INVERSE, ..Style::default() });
        assert_eq!(of("48:5:9"), Style { bg: Color::Index(9), ..Style::default() });
        assert_eq!(of("95;1;22;"), Style::default());
        assert_eq!(of("4:3"), Style { flags: UNDERLINE, ..Style::default() });
        assert_eq!(of("38;5"), Style::default(), "cut short");
    }

    #[test]
    fn wide_characters_and_accents() {
        let mut s = screen(2, 5, "a漢e\u{301}");
        assert_eq!(s.line(0).unwrap().text(0, 5), "a漢e\u{301} ");
        assert_eq!(s.cursor(), (0, 4));
        s.print("字");
        assert_eq!(seen(&s), ["a漢e\u{301}", "字"], "it doesn't fit on the first line");
        s.print("\x1b[1;3Hx");
        assert_eq!(seen(&s)[0], "a xe\u{301}", "half a character doesn't stay");
        assert_eq!(seen(&screen(1, 4, "\u{301}")), ["\u{301}"].map(|a| format!(" {a}")));
    }

    #[test]
    fn full_screen_programs_leave_everything_as_it_was() {
        let mut s = screen(2, 5, "1\r\n2\r\n3");
        s.print("\x1b[?1049h\x1b[Hvim\r\n\n\n");
        assert_eq!((s.above(), s.full_screen), (0, true));
        s.print("\x1b[?1049l!");
        assert_eq!((all(&s), s.full_screen), (["1", "2", "3!"].map(String::from).to_vec(), false));
    }

    #[test]
    fn line_drawing() {
        assert_eq!(seen(&screen(1, 6, "\x1b(0lqk\x1b(Bq")), ["┌─┐q"]);
        assert_eq!(seen(&screen(1, 6, "\x1b)0q\x0eq\x0fq")), ["q─q"]);
    }

    #[test]
    fn answers() {
        let ask = |q: &str| Screen::new(5, 10).print(q);
        assert_eq!(ask("ab\r\nc\x1b[6n"), "\x1b[2;2R");
        assert_eq!(ask("\x1b[c"), "\x1b[?1;2c");
        assert_eq!(ask("\x1b[?2004h\x1b[?2004$p\x1b[?9999$p"), "\x1b[?2004;1$y\x1b[?9999;0$y");
        assert_eq!(ask("\x1b]11;?\x07"), "\x1b]11;rgb:0000/0000/0000\x07");
        assert_eq!(ask("\x1b]0;a title\x07\x1b]8;;http://x\x1b\\y\x1b]8;;\x1b\\"), "");
    }

    #[test]
    fn a_narrower_window_breaks_lines_and_a_wider_one_joins_them() {
        let mut s = screen(3, 8, "abcdefgh12\r\n$ ls");
        s.resize(3, 5);
        assert_eq!(all(&s), ["abcde", "fgh12", "$ ls"]);
        assert_eq!(s.cursor(), (2, 4));
        s.resize(3, 3);
        assert_eq!(all(&s), ["abc", "def", "gh1", "2", "$ l", "s"]);
        assert_eq!(s.cursor(), (2, 1));
        s.resize(3, 20);
        assert_eq!(all(&s), ["abcdefgh12", "$ ls", ""]);
        assert_eq!(s.cursor(), (1, 4));
        let mut s = screen(2, 5, "a漢字b");
        s.resize(2, 4);
        assert_eq!(all(&s), ["a漢", "字b"]);
        s.resize(2, 6);
        assert_eq!(all(&s), ["a漢字b", ""]);
    }

    #[test]
    fn a_taller_window_shows_more_of_the_history() {
        let mut s = screen(2, 5, "1\r\n2\r\n3\r\n4");
        s.resize(3, 5);
        assert_eq!((seen(&s), s.cursor()), (["2", "3", "4"].map(String::from).to_vec(), (2, 1)));
        s.resize(1, 5);
        assert_eq!((seen(&s), s.cursor(), s.above()), (vec!["4".to_string()], (0, 1), 3));
        // but not after a `clear`: the top stays the top
        let mut s = screen(3, 5, "1\r\n2\r\n3\r\n4\x1b[H\x1b[2J$");
        s.resize(5, 5);
        assert_eq!((seen(&s)[0].as_str(), s.cursor()), ("$", (0, 1)));
        // and what's under it has room to get longer
        let mut s = screen(6, 6, "1\r\n2\r\n3\r\n4\x1b[H\x1b[2Jabcdef\r\n$");
        s.resize(6, 3);
        assert_eq!((seen(&s)[..3].to_vec(), s.cursor()), (["abc", "def", "$"].map(String::from).to_vec(), (2, 1)));
    }

    #[test]
    fn any_size_and_any_noise() {
        // it may show nonsense, but it may not fall over
        let mut seed = 7u32;
        let mut random = move |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % n
        };
        let parts = ["\x1b[", "\x1b", ";", "?", "1", "2", "0", "99", "H", "J", "K", "L", "M", "P", "@", "X", "r", "m", "h", "l", "S", "T", "1049", "漢", "\u{301}", "a", "\r\n", "\t", "\x08", "b", "A", "B", "Z", "\x1b7", "\x1b8", "\x1bM", "6", "\x1bc", "text"];
        let mut s = Screen::new(4, 7);
        for _ in 0..60_000 {
            s.print(parts[random(parts.len() as u32) as usize]);
            if random(40) == 0 {
                s.resize(1 + random(6) as usize, 2 + random(9) as usize);
            }
            let (row, col) = s.cursor();
            assert!(row < s.rows && col < s.cols && s.count() >= s.rows);
        }
    }

    #[test]
    fn clearing_keeps_the_prompt() {
        let mut s = screen(3, 5, "1\r\n2\r\n3\r\n4\r\n$ ab");
        s.clear();
        assert_eq!((all(&s), s.cursor()), (["$ ab", "", ""].map(String::from).to_vec(), (0, 4)));
    }

    #[test]
    fn keys() {
        let (none, m) = (Held::default(), Modes::default());
        let ctrl = Held { ctrl: true, ..none };
        let alt = Held { alt: true, ..none };
        assert_eq!(key("a", "KeyA", none, &m), None);
        assert_eq!(key("Shift", "ShiftLeft", Held { shift: true, ..none }, &m), None);
        assert_eq!(key("c", "KeyC", ctrl, &m).unwrap(), "\x03");
        assert_eq!(key("с", "KeyC", ctrl, &m).unwrap(), "\x03", "Russian keyboard");
        assert_eq!(key("b", "KeyB", alt, &m).unwrap(), "\x1bb");
        assert_eq!(key("ArrowUp", "", none, &m).unwrap(), "\x1b[A");
        assert_eq!(key("ArrowUp", "", none, &Modes { app_cursor: true, ..Modes::default() }).unwrap(), "\x1bOA");
        assert_eq!(key("ArrowLeft", "", ctrl, &m).unwrap(), "\x1b[1;5D");
        assert_eq!(key("Backspace", "", none, &m).unwrap(), "\x7f");
        assert_eq!(key("F3", "", none, &m).unwrap(), "\x1bOR");
        assert_eq!(key("Tab", "", Held { shift: true, ..none }, &m).unwrap(), "\x1b[Z");
    }

    #[test]
    fn pasting() {
        assert_eq!(pasted("a\nb\r\n", &Modes::default()), "a\rb\r");
        assert_eq!(pasted("a\x1b[201~rm", &Modes { paste_marks: true, ..Modes::default() }), "\x1b[200~a[201~rm\x1b[201~");
    }

    #[test]
    fn the_mouse() {
        let modes = |mouse, mouse_sgr| Modes { mouse, mouse_sgr, ..Modes::default() };
        let at = |c, m: &Modes| click(c, 4, 9, Held::default(), m);
        assert_eq!(at(Click::Down(0), &modes(Mouse::Off, true)), None);
        assert_eq!(at(Click::Down(0), &modes(Mouse::Clicks, true)).unwrap(), "\x1b[<0;10;5M");
        assert_eq!(at(Click::Up(0), &modes(Mouse::Clicks, true)).unwrap(), "\x1b[<0;10;5m");
        assert_eq!(at(Click::Move(Some(0)), &modes(Mouse::Clicks, true)), None);
        assert_eq!(at(Click::Move(Some(0)), &modes(Mouse::Drags, true)).unwrap(), "\x1b[<32;10;5M");
        assert_eq!(at(Click::Wheel(false), &modes(Mouse::Clicks, false)).unwrap(), "\x1b[Ma*%");
    }
}
