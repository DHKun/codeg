//! A terminal: a PTY (portable-pty, as in the core) feeding an
//! `alacritty_terminal` grid. A prototype only has to draw [`Snapshot`] and
//! turn its key events into bytes, so what is compared between toolkits is the
//! drawing and the input path, not the emulation.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

pub const DEFAULT_FG: [u8; 3] = [0xd4, 0xd4, 0xd4];
pub const DEFAULT_BG: [u8; 3] = [0x1e, 0x1e, 0x1e];

/// The 16 base colours (a common dark scheme).
const ANSI: [[u8; 3]; 16] = [
    [0x1e, 0x1e, 0x1e], [0xf4, 0x47, 0x47], [0x6a, 0x99, 0x55], [0xd7, 0xba, 0x7d],
    [0x56, 0x9c, 0xd6], [0xc5, 0x86, 0xc0], [0x4e, 0xc9, 0xb0], [0xd4, 0xd4, 0xd4],
    [0x80, 0x80, 0x80], [0xf4, 0x47, 0x47], [0xb5, 0xce, 0xa8], [0xdc, 0xdc, 0xaa],
    [0x9c, 0xdc, 0xfe], [0xc5, 0x86, 0xc0], [0x4e, 0xc9, 0xb0], [0xff, 0xff, 0xff],
];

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
}

/// The visible grid at one moment, row-major.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    /// Column and row of the cursor, when it is shown.
    pub cursor: Option<(usize, usize)>,
}

impl Snapshot {
    pub fn row(&self, row: usize) -> &[Cell] {
        &self.cells[row * self.cols..(row + 1) * self.cols]
    }

    /// The row's text, for assertions and logs.
    pub fn row_text(&self, row: usize) -> String {
        self.row(row)
            .iter()
            .filter(|cell| !cell.spacer)
            .map(|cell| cell.ch)
            .collect::<String>()
            .trim_end()
            .to_string()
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

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

/// Answers the terminal owes the program (cursor position reports and the
/// like) go straight back down the PTY.
#[derive(Clone)]
struct Listener {
    writer: Writer,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            if let Ok(mut writer) = self.writer.lock() {
                let _ = writer.write_all(text.as_bytes());
                let _ = writer.flush();
            }
        }
    }
}

pub struct Terminal {
    term: Arc<Mutex<Term<Listener>>>,
    writer: Writer,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    dirty: Arc<AtomicBool>,
}

impl Terminal {
    /// Start `command` (or `$SHELL`) in a PTY of `cols` x `rows`. `wake` is
    /// called from the reader thread whenever the grid changed.
    pub fn spawn(
        command: Option<&str>,
        cols: u16,
        rows: u16,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let other = |e: Box<dyn std::error::Error + Send + Sync>| std::io::Error::other(e.to_string());
        let pair = native_pty_system()
            .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
            .map_err(|e| other(e.into()))?;

        let mut builder = match command {
            Some(command) => {
                let mut builder = CommandBuilder::new("/bin/sh");
                builder.args(["-c", command]);
                builder
            }
            None => CommandBuilder::new(
                std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string()),
            ),
        };
        builder.env("TERM", "xterm-256color");
        builder.env("COLORTERM", "truecolor");
        if let Ok(dir) = std::env::current_dir() {
            builder.cwd(dir);
        }
        let child = pair.slave.spawn_command(builder).map_err(|e| other(e.into()))?;
        drop(pair.slave);

        let writer: Writer = Arc::new(Mutex::new(
            pair.master.take_writer().map_err(|e| other(e.into()))?,
        ));
        let mut reader = pair.master.try_clone_reader().map_err(|e| other(e.into()))?;

        let size = Size { cols: cols as usize, rows: rows as usize };
        let term = Arc::new(Mutex::new(Term::new(
            Config::default(),
            &size,
            Listener { writer: Arc::clone(&writer) },
        )));
        let dirty = Arc::new(AtomicBool::new(true));

        let reader_term = Arc::clone(&term);
        let reader_dirty = Arc::clone(&dirty);
        std::thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || {
                let mut parser: Processor = Processor::new();
                let mut buffer = [0u8; 8192];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if let Ok(mut term) = reader_term.lock() {
                                parser.advance(&mut *term, &buffer[..n]);
                            }
                            reader_dirty.store(true, Ordering::Release);
                            wake();
                        }
                    }
                }
                wake();
            })?;

        Ok(Self { term, writer, master: pair.master, child, dirty })
    }

    pub fn write(&self, bytes: &[u8]) {
        if let Ok(mut writer) = self.writer.lock() {
            let _ = writer.write_all(bytes);
            let _ = writer.flush();
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        if cols == 0 || rows == 0 {
            return;
        }
        let _ = self.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
        if let Ok(mut term) = self.term.lock() {
            term.resize(Size { cols: cols as usize, rows: rows as usize });
        }
        self.dirty.store(true, Ordering::Release);
    }

    /// Whether the grid changed since the last call.
    pub fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::AcqRel)
    }

    /// Whether the program asked for application cursor keys (vim does).
    pub fn app_cursor(&self) -> bool {
        self.term
            .lock()
            .map(|term| term.mode().contains(TermMode::APP_CURSOR))
            .unwrap_or(false)
    }

    pub fn snapshot(&self) -> Snapshot {
        let term = self.term.lock().expect("terminal lock");
        let cols = term.columns();
        let rows = term.screen_lines();
        let blank = Cell {
            ch: ' ',
            fg: DEFAULT_FG,
            bg: DEFAULT_BG,
            bold: false,
            italic: false,
            underline: false,
            wide: false,
            spacer: false,
        };
        let mut cells = vec![blank; cols * rows];
        let content = term.renderable_content();
        for indexed in content.display_iter {
            let row = indexed.point.line.0;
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
            };
        }
        let point = content.cursor.point;
        let cursor = (content.cursor.shape != CursorShape::Hidden
            && point.line.0 >= 0
            && (point.line.0 as usize) < rows)
            .then_some((point.column.0, point.line.0 as usize));
        Snapshot { cols, rows, cells, cursor }
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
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

/// The keys a prototype maps its own key events onto.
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

/// The bytes a key sends. `app_cursor` is [`Terminal::app_cursor`].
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_for(terminal: &Terminal, what: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let snapshot = terminal.snapshot();
            if what(&snapshot) {
                return snapshot;
            }
            assert!(Instant::now() < deadline, "terminal never showed the expected output");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn wide_characters_take_two_columns() {
        let terminal = Terminal::spawn(Some("printf 'a中文b\\n'; sleep 1"), 40, 5, || {}).unwrap();
        let snapshot = wait_for(&terminal, |s| s.row_text(0) == "a中文b");
        let row = snapshot.row(0);
        assert_eq!(row[0].ch, 'a');
        assert!(row[1].wide && row[1].ch == '中');
        assert!(row[2].spacer);
        assert!(row[3].wide && row[3].ch == '文');
        assert!(row[4].spacer);
        assert_eq!(row[5].ch, 'b');
    }

    #[test]
    fn colours_and_typed_input_reach_the_grid() {
        let terminal = Terminal::spawn(Some("cat"), 40, 5, || {}).unwrap();
        terminal.write(b"\x1b[31mred\x1b[0m\r");
        let snapshot = wait_for(&terminal, |s| s.row_text(1).contains("red"));
        let red = snapshot.row(1).iter().find(|cell| cell.ch == 'r').unwrap();
        assert_eq!(red.fg, ANSI[1]);
        assert_eq!(ctrl_byte('c'), Some(3));
        assert_eq!(key_bytes(Key::Up, true), b"\x1bOA");
    }
}
