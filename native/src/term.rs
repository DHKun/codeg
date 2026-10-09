//! A terminal's screen: the bytes a program writes go in, a grid of cells
//! to draw comes out.
//!
//! The emulation is `alacritty_terminal`'s. The pseudo-terminal itself, and
//! the program in it, belong to the core's terminal manager; this is only
//! the half that turns its output into something to look at, with no window
//! and no process involved, so it is tested by feeding it bytes.

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor};

pub const DEFAULT_FG: [u8; 3] = [0xd4, 0xd4, 0xd4];
pub const DEFAULT_BG: [u8; 3] = [0x1e, 0x1e, 0x1e];

/// The 16 base colours (a common dark scheme).
const ANSI: [[u8; 3]; 16] = [
    [0x1e, 0x1e, 0x1e],
    [0xf4, 0x47, 0x47],
    [0x6a, 0x99, 0x55],
    [0xd7, 0xba, 0x7d],
    [0x56, 0x9c, 0xd6],
    [0xc5, 0x86, 0xc0],
    [0x4e, 0xc9, 0xb0],
    [0xd4, 0xd4, 0xd4],
    [0x80, 0x80, 0x80],
    [0xf4, 0x47, 0x47],
    [0xb5, 0xce, 0xa8],
    [0xdc, 0xdc, 0xaa],
    [0x9c, 0xdc, 0xfe],
    [0xc5, 0x86, 0xc0],
    [0x4e, 0xc9, 0xb0],
    [0xff, 0xff, 0xff],
];

/// Lines kept above the screen for scrolling back.
const HISTORY: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub ch: char,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// The first half of a double-width character.
    pub wide: bool,
    /// The second half: nothing to draw, the character to its left covers it.
    pub spacer: bool,
    /// Part of what the mouse has selected.
    pub selected: bool,
}

/// How much a press of the mouse selects as it is dragged on: by the cell,
/// by the word (a double click), by the line (a triple one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Cells,
    Words,
    Lines,
}

/// The visible grid at one moment, row-major.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    /// Column and row of the cursor, when it is shown and on screen.
    pub cursor: Option<(usize, usize)>,
}

impl Snapshot {
    pub fn row(&self, row: usize) -> &[Cell] {
        &self.cells[row * self.cols..(row + 1) * self.cols]
    }

    /// The web address written across the cell at `col`, with the columns
    /// it runs over: what a click with Ctrl held on that cell opens.
    ///
    /// On one row only: an address the program broke over two lines is
    /// two pieces to this, and neither is found.
    pub fn link_at(&self, col: usize, row: usize) -> Option<(String, std::ops::Range<usize>)> {
        if row >= self.rows {
            return None;
        }
        // The row's characters, each with the column it starts in.
        let cells: Vec<(usize, char)> =
            self.row(row).iter().enumerate().filter(|(_, cell)| !cell.spacer).map(|(col, cell)| (col, cell.ch)).collect();
        let text: String = cells.iter().map(|(_, ch)| *ch).collect();
        let chars: Vec<char> = text.chars().collect();
        let mut from = 0;
        while from < chars.len() {
            let rest: String = chars[from..].iter().collect();
            let Some(found) = ["https://", "http://"].iter().filter_map(|scheme| rest.find(scheme)).min() else { break };
            let start = from + rest[..found].chars().count();
            // To the first thing an address does not hold.
            let mut end = start;
            while end < chars.len() && !chars[end].is_whitespace() && !matches!(chars[end], '"' | '\'' | '<' | '>' | '`' | '|') {
                end += 1;
            }
            // What ends a sentence, or closes a bracket the address did not open, is not part of it.
            while end > start {
                let last = chars[end - 1];
                let unopened = |open: char, close: char| last == close && !chars[start..end - 1].contains(&open);
                if matches!(last, '.' | ',' | ';' | ':' | '!' | '?') || unopened('(', ')') || unopened('[', ']') || unopened('{', '}') {
                    end -= 1;
                } else {
                    break;
                }
            }
            let (first, after) = (cells[start].0, cells.get(end).map_or(self.cols, |(col, _)| *col));
            let address: String = chars[start..end].iter().collect();
            // More than the scheme, and the cell asked about is on it.
            if address.len() > "https://".len() && (first..after).contains(&col) {
                return Some((address, first..after));
            }
            from = end.max(start + 1);
        }
        None
    }

    /// The row's text, for assertions.
    pub fn row_text(&self, row: usize) -> String {
        self.row(row).iter().filter(|cell| !cell.spacer).map(|cell| cell.ch).collect::<String>().trim_end().to_string()
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// What the terminal owes the program in reply to what it wrote (a cursor
/// position report, say). Collected here; the owner sends it down the PTY.
#[derive(Clone, Default)]
struct Replies(Arc<Mutex<Vec<u8>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            if let Ok(mut pending) = self.0.lock() {
                pending.extend_from_slice(text.as_bytes());
            }
        }
    }
}

pub struct Emulator {
    term: Term<Replies>,
    parser: Processor,
    replies: Replies,
}

impl Emulator {
    pub fn new(cols: usize, rows: usize) -> Self {
        let replies = Replies::default();
        let config = Config { scrolling_history: HISTORY, ..Config::default() };
        let term = Term::new(config, &Size { cols: cols.max(2), rows: rows.max(1) }, replies.clone());
        Self { term, parser: Processor::new(), replies }
    }

    /// Take in what the program wrote.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    /// What is to be written back to the program since the last call.
    pub fn take_replies(&mut self) -> Vec<u8> {
        self.replies.0.lock().map(|mut pending| std::mem::take(&mut *pending)).unwrap_or_default()
    }

    pub fn size(&self) -> (usize, usize) {
        (self.term.columns(), self.term.screen_lines())
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        if self.size() != (cols, rows) {
            self.term.resize(Size { cols, rows });
        }
    }

    /// Whether the program asked for application cursor keys (vim does).
    pub fn app_cursor(&self) -> bool {
        self.term.mode().contains(TermMode::APP_CURSOR)
    }

    /// Whether the program wants pasted text bracketed.
    pub fn bracketed_paste(&self) -> bool {
        self.term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Whether a full-screen program has the screen (vim, less): there is
    /// then no history to scroll through, and the wheel is the program's.
    pub fn alternate_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Move the view through the history by `lines`, upwards when positive.
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    /// Back to the latest output.
    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// The place in the grid of a cell on screen, wherever the view has
    /// been scrolled to.
    fn place(&self, col: usize, row: usize) -> Point {
        let (cols, rows) = self.size();
        let offset = self.term.grid().display_offset() as i32;
        Point::new(Line(row.min(rows - 1) as i32 - offset), Column(col.min(cols - 1)))
    }

    /// Start selecting at a cell on screen. `right` says the press was in
    /// the right half of the cell: a selection by cells then starts after it.
    pub fn select(&mut self, how: Select, col: usize, row: usize, right: bool) {
        let kind = match how {
            Select::Cells => SelectionType::Simple,
            Select::Words => SelectionType::Semantic,
            Select::Lines => SelectionType::Lines,
        };
        let side = if right { Side::Right } else { Side::Left };
        self.term.selection = Some(Selection::new(kind, self.place(col, row), side));
    }

    /// Carry the selection on to another cell on screen.
    pub fn select_to(&mut self, col: usize, row: usize, right: bool) {
        let place = self.place(col, row);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(place, if right { Side::Right } else { Side::Left });
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    /// What is selected, as text: lines as the program wrote them, without
    /// the blanks that pad them out to the screen's width.
    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string().filter(|text| !text.is_empty())
    }

    pub fn snapshot(&self) -> Snapshot {
        let (cols, rows) = self.size();
        let blank = Cell {
            ch: ' ',
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            bold: false,
            italic: false,
            underline: false,
            wide: false,
            spacer: false,
            selected: false,
        };
        let mut cells = vec![blank; cols * rows];
        let content = self.term.renderable_content();
        let selection = content.selection;
        // Scrolled back, the grid's lines are numbered from above the screen.
        let offset = content.display_offset as i32;
        for indexed in content.display_iter {
            let row = indexed.point.line.0 + offset;
            let col = indexed.point.column.0;
            if row < 0 || row as usize >= rows || col >= cols {
                continue;
            }
            let cell = indexed.cell;
            let flags = cell.flags;
            let (mut fg, mut bg) = (resolve(cell.fg, DEFAULT_FG), resolve(cell.bg, DEFAULT_BG));
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            cells[row as usize * cols + col] = Cell {
                ch: cell.c,
                fg,
                bg,
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                wide: flags.contains(Flags::WIDE_CHAR),
                spacer: flags.contains(Flags::WIDE_CHAR_SPACER),
                selected: selection.is_some_and(|selection| selection.contains(indexed.point)),
            };
        }
        let point = content.cursor.point;
        let row = point.line.0 + offset;
        let cursor = (content.cursor.shape != CursorShape::Hidden && row >= 0 && (row as usize) < rows)
            .then_some((point.column.0, row as usize));
        Snapshot { cols, rows, cells, cursor }
    }
}

fn resolve(color: Color, default: [u8; 3]) -> [u8; 3] {
    match color {
        Color::Spec(rgb) => [rgb.r, rgb.g, rgb.b],
        Color::Indexed(index) => indexed(index),
        Color::Named(name) => match name {
            NamedColor::Foreground | NamedColor::BrightForeground => DEFAULT_FG,
            NamedColor::Background => DEFAULT_BG,
            NamedColor::Cursor => DEFAULT_FG,
            other => {
                let index = other as usize;
                if index < 16 {
                    ANSI[index]
                } else {
                    default
                }
            }
        },
    }
}

/// xterm's 256-colour palette.
fn indexed(index: u8) -> [u8; 3] {
    match index {
        0..=15 => ANSI[index as usize],
        16..=231 => {
            let i = index - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            [level(i / 36), level(i / 6 % 6), level(i % 6)]
        }
        _ => {
            let grey = 8 + (index - 232) * 10;
            [grey, grey, grey]
        }
    }
}

/// The keys that are not text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
}

/// The bytes a key sends. `app_cursor` is [`Emulator::app_cursor`].
pub fn key_bytes(key: Key, app_cursor: bool) -> &'static [u8] {
    match (key, app_cursor) {
        (Key::Enter, _) => b"\r",
        (Key::Backspace, _) => b"\x7f",
        (Key::Tab, _) => b"\t",
        (Key::Escape, _) => b"\x1b",
        (Key::Up, false) => b"\x1b[A",
        (Key::Down, false) => b"\x1b[B",
        (Key::Right, false) => b"\x1b[C",
        (Key::Left, false) => b"\x1b[D",
        (Key::Up, true) => b"\x1bOA",
        (Key::Down, true) => b"\x1bOB",
        (Key::Right, true) => b"\x1bOC",
        (Key::Left, true) => b"\x1bOD",
        (Key::Home, _) => b"\x1b[H",
        (Key::End, _) => b"\x1b[F",
        (Key::PageUp, _) => b"\x1b[5~",
        (Key::PageDown, _) => b"\x1b[6~",
        (Key::Delete, _) => b"\x1b[3~",
    }
}

/// Ctrl plus a letter, as the control byte.
pub fn ctrl_byte(letter: char) -> Option<u8> {
    let upper = letter.to_ascii_uppercase();
    ('@'..='_').contains(&upper).then(|| upper as u8 - b'@')
}

/// Text as it is pasted: between the marks a program asked for, so that it
/// can tell a paste from typing, and with line ends as the Enter key sends
/// them.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        // The end mark inside the text would end the paste early.
        let text = text.replace("\x1b[201~", "");
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_characters_take_two_columns() {
        let mut screen = Emulator::new(40, 5);
        screen.feed("a中文b\r\n".as_bytes());
        let snapshot = screen.snapshot();
        assert_eq!(snapshot.row_text(0), "a中文b");
        let row = snapshot.row(0);
        assert_eq!(row[0].ch, 'a');
        assert!(row[1].wide && row[1].ch == '中');
        assert!(row[2].spacer);
        assert!(row[3].wide && row[3].ch == '文');
        assert!(row[4].spacer);
        assert_eq!(row[5].ch, 'b');
        assert_eq!(snapshot.cursor, Some((0, 1)));
    }

    #[test]
    fn colours_styles_and_cursor_movement_reach_the_grid() {
        let mut screen = Emulator::new(40, 5);
        screen.feed(b"\x1b[31mred\x1b[0m \x1b[1;4mbold\x1b[0m\x1b[3;1Hthird");
        let snapshot = screen.snapshot();
        let row = snapshot.row(0);
        assert_eq!(row[0].fg, ANSI[1]);
        assert_eq!(row[3].fg, DEFAULT_FG);
        assert!(row[4].bold && row[4].underline);
        assert_eq!(snapshot.row_text(2), "third");
        // Inverse video swaps the two colours.
        screen.feed(b"\x1b[5;1H\x1b[7mx");
        let inverse = screen.snapshot().row(4)[0];
        assert_eq!((inverse.fg, inverse.bg), (DEFAULT_BG, DEFAULT_FG));
    }

    #[test]
    fn a_program_that_asks_gets_its_answer_to_send_back() {
        let mut screen = Emulator::new(40, 5);
        screen.feed(b"ab\x1b[6n");
        // "Where is the cursor?" is answered with row 1, column 3.
        assert_eq!(screen.take_replies(), b"\x1b[1;3R");
        assert!(screen.take_replies().is_empty());
    }

    #[test]
    fn modes_a_program_sets_are_seen() {
        let mut screen = Emulator::new(40, 5);
        assert!(!screen.app_cursor() && !screen.bracketed_paste() && !screen.alternate_screen());
        screen.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1049h");
        assert!(screen.app_cursor() && screen.bracketed_paste() && screen.alternate_screen());
        assert_eq!(key_bytes(Key::Up, screen.app_cursor()), b"\x1bOA");
        assert_eq!(key_bytes(Key::Up, false), b"\x1b[A");
        assert_eq!(ctrl_byte('c'), Some(3));
        assert_eq!(ctrl_byte('1'), None);
    }

    #[test]
    fn output_that_scrolled_off_can_be_scrolled_back_to() {
        let mut screen = Emulator::new(20, 3);
        for line in 0..10 {
            screen.feed(format!("line {line}\r\n").as_bytes());
        }
        assert_eq!(screen.snapshot().row_text(0), "line 8");
        screen.scroll(4);
        let back = screen.snapshot();
        assert_eq!(back.row_text(0), "line 4");
        // The cursor is below what is shown now.
        assert_eq!(back.cursor, None);
        screen.scroll_to_bottom();
        assert_eq!(screen.snapshot().row_text(0), "line 8");
    }

    #[test]
    fn the_mouse_selects_by_the_cell_the_word_and_the_line() {
        let mut screen = Emulator::new(20, 4);
        screen.feed("cargo test --lib\r\n好的 done\r\n".as_bytes());
        let selected = |screen: &Emulator, row: usize| -> String {
            let snapshot = screen.snapshot();
            snapshot.row(row).iter().filter(|cell| cell.selected && !cell.spacer).map(|cell| cell.ch).collect()
        };
        assert_eq!(screen.selected_text(), None);
        // Dragged from the left half of one cell to the right half of another.
        screen.select(Select::Cells, 6, 0, false);
        screen.select_to(9, 0, true);
        assert_eq!(screen.selected_text().as_deref(), Some("test"));
        assert_eq!(selected(&screen, 0), "test");
        // A press with no drag selects nothing.
        screen.select(Select::Cells, 6, 0, false);
        assert_eq!(screen.selected_text(), None);
        // A double click takes the word, a wide character counting as its two cells.
        screen.select(Select::Words, 1, 1, false);
        assert_eq!(screen.selected_text().as_deref(), Some("好的"));
        assert_eq!(selected(&screen, 1), "好的");
        // A triple click takes the line, and dragging on takes the next.
        screen.select(Select::Lines, 3, 0, false);
        assert_eq!(screen.selected_text().as_deref(), Some("cargo test --lib\n"));
        screen.select_to(0, 1, false);
        assert_eq!(screen.selected_text().as_deref(), Some("cargo test --lib\n好的 done\n"));
        screen.clear_selection();
        assert_eq!((screen.selected_text(), selected(&screen, 0)), (None, String::new()));
    }

    #[test]
    fn a_selection_stays_on_its_text_when_the_view_is_scrolled() {
        let mut screen = Emulator::new(10, 3);
        for line in 0..10 {
            screen.feed(format!("line {line}\r\n").as_bytes());
        }
        // Scrolled back two lines, the top row shows "line 6".
        screen.scroll(2);
        assert_eq!(screen.snapshot().row_text(0), "line 6");
        screen.select(Select::Lines, 0, 0, false);
        assert_eq!(screen.selected_text().as_deref(), Some("line 6\n"));
        // Back at the bottom it is the same text, now off the top of the screen.
        screen.scroll_to_bottom();
        assert_eq!(screen.selected_text().as_deref(), Some("line 6\n"));
        assert!(screen.snapshot().cells.iter().all(|cell| !cell.selected));
    }

    #[test]
    fn a_web_address_is_found_under_a_cell_and_nothing_else_is() {
        let mut screen = Emulator::new(80, 4);
        screen.feed("见 https://example.com/a?b=1, 或者 (http://localhost:3000/路径).\r\n".as_bytes());
        screen.feed("没有地址 https:// 也没有 ftp://x.y\r\n".as_bytes());
        let snapshot = screen.snapshot();
        // "见 " is three columns: the address starts in the fourth.
        assert_eq!(snapshot.link_at(2, 0), None);
        let (address, columns) = snapshot.link_at(3, 0).expect("the first address");
        assert_eq!((address.as_str(), columns.clone()), ("https://example.com/a?b=1", 3..28), "the comma after it is not part of it");
        assert_eq!(snapshot.link_at(27, 0).map(|(address, _)| address).as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(snapshot.link_at(28, 0), None, "the comma");
        // The second is in brackets, and has wide characters in it.
        let second = (0..80).find_map(|col| snapshot.link_at(col, 0).filter(|(address, _)| address.starts_with("http://l")));
        let (address, columns) = second.expect("the second address");
        assert_eq!(address, "http://localhost:3000/路径");
        assert_eq!(columns.len(), "http://localhost:3000/".len() + 4, "two wide characters are four columns");
        // A scheme with nothing after it, and one that is not the web's.
        assert!((0..80).all(|col| snapshot.link_at(col, 1).is_none()));
        assert_eq!(snapshot.link_at(0, 9), None);
    }

    #[test]
    fn a_resize_keeps_what_was_there() {
        let mut screen = Emulator::new(20, 4);
        screen.feed(b"hello");
        screen.resize(10, 2);
        assert_eq!(screen.size(), (10, 2));
        assert_eq!(screen.snapshot().row_text(0), "hello");
    }

    #[test]
    fn pasted_text_is_marked_when_the_program_asked_for_it() {
        assert_eq!(paste_bytes("a\nb\r\nc", false), b"a\rb\rc");
        assert_eq!(paste_bytes("ls", true), b"\x1b[200~ls\x1b[201~");
        // An end mark smuggled into the text does not end the paste.
        assert_eq!(paste_bytes("x\x1b[201~rm -rf", true), b"\x1b[200~xrm -rf\x1b[201~");
    }
}
