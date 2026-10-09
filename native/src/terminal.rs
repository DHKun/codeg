//! A terminal in the window: the core runs the shell in a pseudo-terminal,
//! [`crate::term::Emulator`] turns what it writes into a grid, and this
//! draws the grid cell by cell and sends back what is typed.
//!
//! Text reaches the shell through the input handler, so that what an input
//! method composes (fcitx5) arrives whole and its candidate window knows
//! where the cursor is; the keys that are not text are mapped by hand.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use codeg_lib::web::event_bridge::WebEvent;
use gpui_kit::*;

use crate::core::{terminal_channels, Core, TerminalControl};
use crate::fonts::TerminalFont;
use crate::term::{self, Emulator, Key, MouseAct, MouseKey, Select, Snapshot};

/// A line's height for a font size: 18 pixels at 13.
fn line_height_for(size: f32) -> f32 {
    (size * 18.0 / 13.0).round()
}
/// Lines moved by one notch of the wheel.
const WHEEL_LINES: i32 = 3;
/// Behind what the mouse has selected.
const SELECTION: [u8; 3] = [0x26, 0x4f, 0x78];

/// What comes from the core for one terminal.
enum Incoming {
    Output { data: String, seq: u64 },
    Exited,
    /// Output was dropped on the way: the view fell too far behind.
    Lagged,
}

/// The shell in the terminal ended (it was told to exit, or was killed).
#[derive(Clone, Copy, Debug)]
pub struct Exited;

/// A file named on the terminal's screen was clicked with Ctrl held: it
/// is to be shown, at this line when one was named after it.
pub struct OpenFile {
    pub path: std::path::PathBuf,
    pub line: Option<u32>,
}

impl EventEmitter<OpenFile> for TerminalView {}

impl EventEmitter<Exited> for TerminalView {}

pub struct TerminalView {
    core: Arc<Core>,
    id: String,
    title: SharedString,
    /// Where the shell was started: what a path on screen that does not
    /// start at the root is taken to be under.
    dir: std::path::PathBuf,
    screen: Emulator,
    /// The way to the shell's keyboard. Gone once the terminal has ended:
    /// letting go of it is what ends the shell.
    control: Option<TerminalControl>,
    focus: FocusHandle,
    /// Text the input method is still composing.
    marked: String,
    /// Where the cursor cell is on screen, for the candidate window.
    cursor_bounds: Option<Bounds<Pixels>>,
    /// Where the grid was last drawn, and the size of a cell in it: what
    /// turns a place under the mouse into a cell.
    grid: Option<(Point<Pixels>, Pixels, Pixels)>,
    /// The left button is down and what it started is being dragged on.
    selecting: bool,
    /// The web address under the pointer while Ctrl is held: its row and
    /// columns, to draw it as something that can be clicked.
    link: Option<(usize, Range<usize>)>,
    /// The button whose press the program was told of: it is told of the
    /// release too, whatever has changed meanwhile.
    reported: Option<MouseKey>,
    /// The cell the program was last told the mouse is over.
    mouse_cell: Option<(usize, usize)>,
    /// The count of the last piece of output taken in.
    seen: u64,
    exited: bool,
    _pump: Task<()>,
}

impl TerminalView {
    /// Start a shell in `working_dir` and show it. `shell` overrides the
    /// one the core would choose.
    pub fn open(
        core: Arc<Core>,
        working_dir: String,
        shell: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<Self, String> {
        // Subscribed before the shell exists, so that nothing it writes is missed.
        let mut events = core.subscribe();
        let id = core.terminal_open(working_dir.clone(), shell)?;
        let control = core.terminal_control(&id);
        let (output, exit) = terminal_channels(&id);

        let (forward, incoming) = smol::channel::unbounded::<Incoming>();
        core.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let next = match events.recv().await {
                    Ok(WebEvent { channel, payload }) if channel == output => Incoming::Output {
                        data: payload["data"].as_str().unwrap_or_default().to_string(),
                        seq: payload["seq"].as_u64().unwrap_or_default(),
                    },
                    Ok(WebEvent { channel, .. }) if channel == exit => Incoming::Exited,
                    Ok(_) => continue,
                    Err(RecvError::Lagged(_)) => Incoming::Lagged,
                    Err(RecvError::Closed) => break,
                };
                let last = matches!(next, Incoming::Exited);
                if forward.send(next).await.is_err() || last {
                    break;
                }
            }
        });
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(first) = incoming.recv().await {
                let mut batch = vec![first];
                while let Ok(next) = incoming.try_recv() {
                    batch.push(next);
                }
                if this.update(cx, |this, cx| this.take_in(batch, cx)).is_err() {
                    break;
                }
                // A program that floods the screen costs one redraw a frame.
                cx.background_executor().timer(Duration::from_millis(8)).await;
            }
        });

        let name = std::path::Path::new(&working_dir).file_name().map(|name| name.to_string_lossy().to_string());
        Ok(Self {
            core,
            id,
            dir: std::path::PathBuf::from(&working_dir),
            title: name.unwrap_or(working_dir).into(),
            screen: Emulator::new(80, 24),
            control: Some(control),
            focus: cx.focus_handle(),
            marked: String::new(),
            cursor_bounds: None,
            grid: None,
            selecting: false,
            link: None,
            reported: None,
            mouse_cell: None,
            seen: 0,
            exited: false,
            _pump: pump,
        })
    }

    /// A stand-in for a terminal whose shell could not be started, so that
    /// the caller has a view to discard and the reason to show.
    pub fn failed(core: Arc<Core>, reason: String, cx: &mut Context<Self>) -> Self {
        Self {
            core,
            id: String::new(),
            dir: std::path::PathBuf::new(),
            title: reason.into(),
            screen: Emulator::new(2, 1),
            control: None,
            focus: cx.focus_handle(),
            marked: String::new(),
            cursor_bounds: None,
            grid: None,
            selecting: false,
            link: None,
            reported: None,
            mouse_cell: None,
            seen: 0,
            exited: true,
            _pump: Task::ready(()),
        }
    }

    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    pub fn has_exited(&self) -> bool {
        self.exited
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// What is on the screen now.
    pub fn snapshot(&self) -> Snapshot {
        self.screen.snapshot()
    }

    /// Send text to the shell as if typed.
    pub fn type_text(&mut self, text: &str) {
        self.screen.scroll_to_bottom();
        self.write(text.as_bytes());
    }

    fn write(&self, bytes: impl Into<Vec<u8>>) {
        if let Some(control) = &self.control {
            control.write(bytes);
        }
    }

    /// End the terminal: the shell is killed if it still runs, and what is
    /// left of it is cleared away. Done by whoever closes the terminal,
    /// rather than left to the view being let go of: the window can hold on
    /// to a view for a while after it has left the screen.
    pub fn end(&mut self) {
        self.control = None;
    }

    fn take_in(&mut self, batch: Vec<Incoming>, cx: &mut Context<Self>) {
        for incoming in batch {
            match incoming {
                // A piece the catch-up below already brought.
                Incoming::Output { seq, .. } if seq != 0 && seq <= self.seen => {}
                Incoming::Output { data, seq } => {
                    self.screen.feed(data.as_bytes());
                    self.seen = self.seen.max(seq);
                }
                Incoming::Exited => {
                    self.exited = true;
                    self.end();
                    cx.emit(Exited);
                }
                Incoming::Lagged => {
                    // Start the screen again from what the core kept.
                    let (data, seq) = self.core.terminal_snapshot(&self.id);
                    let (cols, rows) = self.screen.size();
                    self.screen = Emulator::new(cols, rows);
                    self.screen.feed(data.as_bytes());
                    self.seen = seq;
                }
            }
        }
        // What the program asked the terminal and is waiting to hear back.
        let replies = self.screen.take_replies();
        if !replies.is_empty() {
            self.write(replies);
        }
        cx.notify();
    }

    /// The cell under a place in the window, and whether the place is in
    /// its right half. Places outside the grid count as its nearest edge.
    fn cell_at(&self, position: Point<Pixels>) -> Option<(usize, usize, bool)> {
        let (origin, cell_width, line_height) = self.grid?;
        let across = (f32::from(position.x - origin.x) / f32::from(cell_width)).max(0.);
        let down = (f32::from(position.y - origin.y) / f32::from(line_height)).max(0.);
        Some((across as usize, down as usize, across.fract() >= 0.5))
    }

    /// Where a cell of the grid is in the window, once it has been drawn.
    pub fn cell_bounds(&self, col: usize, row: usize) -> Option<Bounds<Pixels>> {
        let (origin, cell_width, line_height) = self.grid?;
        Some(Bounds::new(point(origin.x + cell_width * col as f32, origin.y + line_height * row as f32), size(cell_width, line_height)))
    }

    /// Drag the mouse along a row of the grid, from one cell to another:
    /// the events a hand would send, sent to the window. (For the smoke
    /// test, which has no mouse.)
    pub fn drag_along(&mut self, row: usize, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(first), Some(last)) = (self.cell_bounds(from, row), self.cell_bounds(to, row)) else { return };
        let inside = |cell: Bounds<Pixels>, across: f32| point(cell.origin.x + cell.size.width * across, cell.origin.y + cell.size.height * 0.5);
        let (from, to, handle) = (inside(first, 0.1), inside(last, 0.9), window.window_handle());
        cx.spawn(async move |this, cx| {
            if crate::pointer::drag(handle, from, to, cx).await {
                let _ = this.update(cx, |this, _| {
                    // How much, not what: what is on a terminal stays out of the log.
                    tracing::info!("[native] terminal selection: {} character(s)", this.selected_text().map_or(0, |text| text.chars().count()));
                });
            }
        })
        .detach();
    }

    /// Whether the program in it asked to be told of the mouse.
    pub fn takes_the_mouse(&self) -> bool {
        self.screen.mouse_wanted().is_some()
    }

    /// The file named on screen at a cell, when there is such a file: its
    /// whole path, the line named after it, and the columns it runs over.
    /// A name that does not start at the root is looked for where the
    /// shell was started (the shell may have gone elsewhere since; then
    /// it is not found, and nothing is offered).
    fn file_at(&self, col: usize, row: usize) -> Option<(std::path::PathBuf, Option<u32>, Range<usize>)> {
        let (name, line, columns) = self.screen.snapshot().path_at(col, row)?;
        let path = match name.strip_prefix("~/") {
            Some(under_home) => std::path::PathBuf::from(std::env::var("HOME").ok()?).join(under_home),
            None => self.dir.join(&name),
        };
        path.is_file().then_some((path, line, columns))
    }

    /// What the mouse has selected.
    pub fn selected_text(&self) -> Option<String> {
        self.screen.selected_text()
    }

    /// Tell the program something the mouse did, when it asked to be told
    /// of the mouse at all. Whether it was told.
    fn tell_mouse(&mut self, key: MouseKey, act: MouseAct, modifiers: Modifiers, position: Point<Pixels>) -> bool {
        let (Some(wanted), Some((col, row, _))) = (self.screen.mouse_wanted(), self.cell_at(position)) else { return false };
        let (cols, rows) = self.screen.size();
        let (col, row) = (col.min(cols - 1), row.min(rows - 1));
        self.mouse_cell = Some((col, row));
        // Shift is never passed on: held, the mouse is the terminal's own.
        if let Some(report) = term::mouse_report(wanted, key, act, (false, modifiers.alt, modifiers.control), col, row) {
            self.write(report);
        }
        true
    }

    /// A button goes down over a program that asked for the mouse: the
    /// program is told, unless Shift is held, which keeps the mouse for
    /// selecting as terminals have it. Whether the program took it.
    fn press_for_program(&mut self, key: MouseKey, event: &MouseDownEvent) -> bool {
        if event.modifiers.shift || !self.tell_mouse(key, MouseAct::Press, event.modifiers, event.position) {
            return false;
        }
        self.reported = Some(key);
        true
    }

    /// The left button goes down: once starts a selection by the cell,
    /// twice takes the word, three times the line. With Shift, the
    /// selection there is carries on to here instead.
    fn on_press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.press_for_program(MouseKey::Left, event) {
            // What was selected before the program took the mouse is let go.
            self.screen.clear_selection();
            cx.notify();
            return;
        }
        let Some((col, row, right)) = self.cell_at(event.position) else { return };
        // With Ctrl, a web address is opened, or a file named on screen
        // shown, and nothing is selected.
        if event.modifiers.control && !event.modifiers.shift {
            if let Some((address, _)) = self.screen.snapshot().link_at(col, row) {
                tracing::info!("[native] terminal link opened");
                cx.open_url(&address);
                return;
            }
            if let Some((path, line, _)) = self.file_at(col, row) {
                tracing::info!("[native] terminal file opened");
                cx.emit(OpenFile { path, line });
                return;
            }
        }
        if event.modifiers.shift && self.screen.selected_text().is_some() {
            self.screen.select_to(col, row, right);
        } else {
            let how = match event.click_count {
                0 | 1 => Select::Cells,
                2 => Select::Words,
                _ => Select::Lines,
            };
            self.screen.select(how, col, row, right);
        }
        self.selecting = true;
        cx.notify();
    }

    fn on_drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        // A program that asked for the mouse is told where it goes: with a
        // button it was told of held, or with none when it asked for that too.
        if let (Some(wanted), false) = (self.screen.mouse_wanted(), self.selecting) {
            let told = match self.reported {
                Some(_) => wanted.drags,
                None => wanted.motion && event.pressed_button.is_none() && !event.modifiers.shift,
            };
            let here = self.cell_at(event.position).map(|(col, row, _)| (col, row));
            if told && here.is_some() && here != self.mouse_cell {
                self.tell_mouse(self.reported.unwrap_or(MouseKey::None), MouseAct::Move, event.modifiers, event.position);
            }
            if self.reported.is_some() || !event.modifiers.shift {
                if self.link.take().is_some() {
                    cx.notify();
                }
                return;
            }
        }
        // With Ctrl held and nothing pressed: is there an address here to click?
        let link = match (event.modifiers.control && event.pressed_button.is_none(), self.cell_at(event.position)) {
            (true, Some((col, row, _))) => {
                let address = self.screen.snapshot().link_at(col, row).map(|(_, columns)| (row, columns));
                address.or_else(|| self.file_at(col, row).map(|(_, _, columns)| (row, columns)))
            }
            _ => None,
        };
        if link != self.link {
            self.link = link;
            cx.notify();
        }
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some((col, row, right)) = self.cell_at(event.position) {
            self.screen.select_to(col, row, right);
            cx.notify();
        }
    }

    /// The button comes up: what is selected is what a middle click
    /// elsewhere pastes, as terminals on this desktop have it.
    fn on_release(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The program was told of the press: it is told of the release.
        if let Some(key) = self.reported.take() {
            self.tell_mouse(key, MouseAct::Release, event.modifiers, event.position);
            return;
        }
        if std::mem::take(&mut self.selecting) {
            if let Some(text) = self.screen.selected_text() {
                cx.write_to_primary(ClipboardItem::new_string(text));
            }
        }
    }

    /// The middle button pastes what was last selected, here or elsewhere.
    fn on_middle(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.press_for_program(MouseKey::Middle, event) {
            return;
        }
        if let Some(text) = cx.read_from_primary().and_then(|item| item.text()) {
            self.screen.scroll_to_bottom();
            self.write(term::paste_bytes(&text, self.screen.bracketed_paste()));
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        // Copy, the way terminals have it: Ctrl+C is the program's.
        if modifiers.control && modifiers.shift && keystroke.key == "c" {
            if let Some(text) = self.screen.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            cx.stop_propagation();
            return;
        }
        // Paste, the way terminals have it: Ctrl+V is the program's.
        if modifiers.control && modifiers.shift && keystroke.key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.screen.scroll_to_bottom();
                self.write(term::paste_bytes(&text, self.screen.bracketed_paste()));
            }
            cx.stop_propagation();
            return;
        }
        let key = match keystroke.key.as_str() {
            "enter" => Some(Key::Enter),
            "backspace" => Some(Key::Backspace),
            "tab" => Some(Key::Tab),
            "escape" => Some(Key::Escape),
            "up" => Some(Key::Up),
            "down" => Some(Key::Down),
            "left" => Some(Key::Left),
            "right" => Some(Key::Right),
            "home" => Some(Key::Home),
            "end" => Some(Key::End),
            "pageup" => Some(Key::PageUp),
            "pagedown" => Some(Key::PageDown),
            "delete" => Some(Key::Delete),
            _ => None,
        };
        if let Some(key) = key {
            // Shift with the page keys looks back through the output.
            if modifiers.shift && matches!(key, Key::PageUp | Key::PageDown) && !self.screen.alternate_screen() {
                let page = self.screen.size().1 as i32 - 1;
                self.screen.scroll(if key == Key::PageUp { page } else { -page });
                cx.notify();
            } else {
                // What is typed changes what was selected: let it go.
                self.screen.clear_selection();
                self.screen.scroll_to_bottom();
                self.write(term::key_bytes(key, self.screen.app_cursor()));
            }
            cx.stop_propagation();
            return;
        }
        if modifiers.control && !modifiers.shift && !modifiers.alt {
            let mut chars = keystroke.key.chars();
            if let (Some(letter), None) = (chars.next(), chars.next()) {
                if let Some(byte) = term::ctrl_byte(letter) {
                    self.screen.scroll_to_bottom();
                    self.write(vec![byte]);
                    cx.stop_propagation();
                }
            }
        }
        // Everything else is text: it arrives through the input handler
        // below, whether typed directly or committed by the input method.
    }

    /// The right button is the program's when it asked for the mouse, and
    /// nothing's otherwise.
    fn on_right(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.press_for_program(MouseKey::Right, event);
    }

    fn on_wheel(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => (delta.y * WHEEL_LINES as f32).round() as i32,
            ScrollDelta::Pixels(delta) => (f32::from(delta.y) / line_height_for(TerminalFont::current(cx).size)).round() as i32,
        };
        if lines == 0 {
            return;
        }
        let steps = lines.unsigned_abs() as usize;
        // A program that asked for the mouse is told of the wheel, a
        // notch at a time (Shift keeps it for the history).
        if !event.modifiers.shift && self.screen.mouse_wanted().is_some() {
            let key = if lines > 0 { MouseKey::WheelUp } else { MouseKey::WheelDown };
            for _ in 0..steps {
                self.tell_mouse(key, MouseAct::Press, event.modifiers, event.position);
            }
            return;
        }
        // A full-screen program that did not (less, man) has no history
        // here to scroll: it gets the arrow keys, which move what it shows.
        if self.screen.wheel_as_arrows() {
            let key = if lines > 0 { Key::Up } else { Key::Down };
            self.write(term::key_bytes(key, self.screen.app_cursor()).repeat(steps));
            return;
        }
        if self.screen.alternate_screen() {
            return;
        }
        self.screen.scroll(lines);
        cx.notify();
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        self.screen.clear_selection();
        self.type_text(text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = new_text.to_string();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.cursor_bounds
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

fn colour(rgb: [u8; 3]) -> Hsla {
    Rgba { r: rgb[0] as f32 / 255.0, g: rgb[1] as f32 / 255.0, b: rgb[2] as f32 / 255.0, a: 1.0 }.into()
}

struct Metrics {
    cell_width: Pixels,
    line_height: Pixels,
    font: Font,
    size: Pixels,
}

fn metrics(chosen: TerminalFont, window: &Window) -> Metrics {
    let font = font(chosen.family);
    let size = px(chosen.size);
    let text_system = window.text_system();
    let font_id = text_system.resolve_font(&font);
    let cell_width = text_system.advance(font_id, size, 'm').map(|advance| advance.width).unwrap_or(size * 0.6);
    Metrics { cell_width, line_height: px(line_height_for(chosen.size)), font, size }
}

/// What is drawn over the grid's own cells.
struct Over {
    /// Text the input method is still composing, at the cursor.
    marked: String,
    /// The terminal has the keyboard: the cursor is a block.
    focused: bool,
    /// A web address a click would open: its row and columns.
    link: Option<(usize, Range<usize>)>,
}

/// Draw the grid. Runs of narrow cells with the same style are shaped
/// together; every double-width character is placed on its own so it lands
/// on its cell whatever advance the fallback font reports.
fn paint_grid(
    snapshot: &Snapshot,
    over: &Over,
    bounds: Bounds<Pixels>,
    metrics: &Metrics,
    window: &mut Window,
    cx: &mut App,
) -> Option<Bounds<Pixels>> {
    let Over { marked, focused, link } = over;
    let focused = *focused;
    let cell = |col: usize, row: usize| {
        point(bounds.origin.x + metrics.cell_width * col as f32, bounds.origin.y + metrics.line_height * row as f32)
    };
    // What the mouse has selected, under the text: one stretch per row.
    for row in 0..snapshot.rows {
        let cells = snapshot.row(row);
        let mut col = 0;
        while col < cells.len() {
            if !cells[col].selected {
                col += 1;
                continue;
            }
            let start = col;
            while col < cells.len() && cells[col].selected {
                col += 1;
            }
            window.paint_quad(fill(
                Bounds::new(cell(start, row), size(metrics.cell_width * (col - start) as f32, metrics.line_height)),
                colour(SELECTION),
            ));
        }
    }
    let draw = |text: String, col: usize, row: usize, cells: usize, style: &term::Cell, window: &mut Window, cx: &mut App| {
        // A cell with a background of its own keeps it, selected or not:
        // its text was written to be read against that.
        if style.bg != term::DEFAULT_BG && !style.selected {
            window.paint_quad(fill(
                Bounds::new(cell(col, row), size(metrics.cell_width * cells as f32, metrics.line_height)),
                colour(style.bg),
            ));
        }
        if text.trim().is_empty() {
            return;
        }
        let mut font = metrics.font.clone();
        if style.bold {
            font.weight = FontWeight::BOLD;
        }
        if style.italic {
            font.style = FontStyle::Italic;
        }
        let run = TextRun {
            len: text.len(),
            font,
            color: colour(style.fg),
            background_color: None,
            underline: style.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(colour(style.fg)), wavy: false }),
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text.into(), metrics.size, &[run], None);
        let _ = line.paint(cell(col, row), metrics.line_height, TextAlign::Left, None, window, cx);
    };

    for row in 0..snapshot.rows {
        let cells = snapshot.row(row);
        let mut start = 0;
        let mut text = String::new();
        for (col, current) in cells.iter().enumerate() {
            let same_style = |a: &term::Cell, b: &term::Cell| {
                a.fg == b.fg && a.bg == b.bg && a.bold == b.bold && a.italic == b.italic && a.underline == b.underline && a.selected == b.selected
            };
            let breaks = current.wide || current.spacer || (col > start && !same_style(&cells[start], current));
            if breaks && !text.is_empty() {
                draw(std::mem::take(&mut text), start, row, col - start, &cells[start], window, cx);
            }
            if current.spacer {
                start = col + 1;
            } else if current.wide {
                draw(current.ch.to_string(), col, row, 2, current, window, cx);
                start = col + 1;
            } else {
                if text.is_empty() {
                    start = col;
                }
                text.push(current.ch);
            }
        }
        if !text.is_empty() {
            draw(text, start, row, cells.len() - start, &cells[start], window, cx);
        }
    }

    // An address that a click would open: a line under it.
    if let Some((row, columns)) = link {
        let under = point(cell(columns.start, *row).x, cell(columns.start, *row).y + metrics.line_height - px(2.));
        window.paint_quad(fill(Bounds::new(under, size(metrics.cell_width * columns.len() as f32, px(1.))), colour(term::DEFAULT_FG)));
    }

    let (col, row) = snapshot.cursor?;
    let cursor = Bounds::new(cell(col, row), size(metrics.cell_width, metrics.line_height));
    // A block while the terminal has the keyboard, an outline otherwise.
    let tint = colour(term::DEFAULT_FG);
    if focused {
        window.paint_quad(fill(cursor, tint.opacity(0.5)));
    } else {
        window.paint_quad(outline(cursor, tint.opacity(0.5), BorderStyle::Solid));
    }
    if !marked.is_empty() {
        // The composition in progress, drawn at the cursor and underlined.
        let run = TextRun {
            len: marked.len(),
            font: metrics.font.clone(),
            color: colour([0xff, 0xd7, 0x5f]),
            background_color: Some(colour(term::DEFAULT_BG)),
            underline: Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
            strikethrough: None,
        };
        let line = window.text_system().shape_line(marked.to_string().into(), metrics.size, &[run], None);
        let _ = line.paint(cursor.origin, metrics.line_height, TextAlign::Left, None, window, cx);
    }
    Some(cursor)
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let focus = self.focus.clone();
        let focused = self.focus.is_focused(window);
        let snapshot = self.screen.snapshot();
        let over = Over { marked: self.marked.clone(), focused, link: self.link.clone() };
        let chosen = TerminalFont::current(cx);

        div()
            .id("terminal")
            // The window gives up the chords a shell uses while this has the keyboard.
            .key_context(crate::keys::TERMINAL)
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .bg(colour(term::DEFAULT_BG))
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll_wheel(cx.listener(Self::on_wheel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_middle))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right))
            .on_mouse_move(cx.listener(Self::on_drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_release))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_release))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::on_release))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_release))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::on_release))
            .child(
                canvas(
                    move |_, window, _| metrics(chosen, window),
                    move |bounds, metrics, window, cx| {
                        let cols = (bounds.size.width / metrics.cell_width).floor().max(2.0) as usize;
                        let rows = (bounds.size.height / metrics.line_height).floor().max(1.0) as usize;
                        let cursor = paint_grid(&snapshot, &over, bounds, &metrics, window, cx);
                        view.update(cx, |this, cx| {
                            // The shell is told its size; the screen follows at once.
                            if this.screen.size() != (cols, rows) {
                                this.screen.resize(cols, rows);
                                if let Some(control) = &this.control {
                                    control.resize(cols as u16, rows as u16);
                                }
                                cx.notify();
                            }
                            this.cursor_bounds = cursor;
                            this.grid = Some((bounds.origin, metrics.cell_width, metrics.line_height));
                        });
                        window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
                    },
                )
                .size_full(),
            )
    }
}
