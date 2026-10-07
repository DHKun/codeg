//! The terminal screen: the shared PTY + grid, drawn cell by cell, with key
//! input and an input-method handler so composed text (fcitx5) reaches the
//! shell and the candidate window knows where the cursor is.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::*;
use spike_common::term::{self, Key, Snapshot, Terminal};

const FONT_FAMILY: &str = "JetBrainsMono Nerd Font";
const FONT_SIZE: f32 = 14.0;
const LINE_HEIGHT: f32 = 20.0;

pub struct TerminalView {
    terminal: Terminal,
    focus: FocusHandle,
    /// Text the input method is still composing.
    marked: String,
    grid: (u16, u16),
    /// Where the cursor cell is on screen, for the candidate window.
    cursor_bounds: Option<Bounds<Pixels>>,
    _wake: Task<()>,
}

impl TerminalView {
    pub fn new(
        command: Option<String>,
        keys: Option<String>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The PTY reader thread cannot touch the UI; it pokes a channel and a
        // foreground task turns that into a redraw.
        let (poke, poked) = smol::channel::unbounded::<()>();
        let terminal = Terminal::spawn(command.as_deref(), 100, 30, move || {
            let _ = poke.try_send(());
        })
        .expect("start the terminal");

        let wake = cx.spawn(async move |this, cx| {
            while poked.recv().await.is_ok() {
                while poked.try_recv().is_ok() {}
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });

        if let Some(keys) = keys {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update(cx, |this, _| this.terminal.write(keys.as_bytes()));
            })
            .detach();
        }

        Self {
            terminal,
            focus: cx.focus_handle(),
            marked: String::new(),
            grid: (100, 30),
            cursor_bounds: None,
            _wake: wake,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let app_cursor = self.terminal.app_cursor();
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
            self.terminal.write(term::key_bytes(key, app_cursor));
            cx.stop_propagation();
            return;
        }
        if keystroke.modifiers.control {
            let mut chars = keystroke.key.chars();
            if let (Some(letter), None) = (chars.next(), chars.next()) {
                if let Some(byte) = term::ctrl_byte(letter) {
                    self.terminal.write(&[byte]);
                    cx.stop_propagation();
                }
            }
        }
        // Everything else is text: it arrives through the input handler
        // below, whether typed directly or committed by the input method.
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

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        self.terminal.write(text.as_bytes());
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

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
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
}

fn metrics(window: &Window) -> Metrics {
    let font = font(FONT_FAMILY);
    let text_system = window.text_system();
    let font_id = text_system.resolve_font(&font);
    let cell_width = text_system
        .advance(font_id, px(FONT_SIZE), 'm')
        .map(|advance| advance.width)
        .unwrap_or(px(FONT_SIZE * 0.6));
    Metrics { cell_width, line_height: px(LINE_HEIGHT), font }
}

/// Draw the grid. Runs of narrow cells with the same style are shaped
/// together; every double-width character is placed on its own so it lands
/// on its cell whatever advance the fallback font reports.
fn paint_grid(
    snapshot: &Snapshot,
    marked: &str,
    bounds: Bounds<Pixels>,
    metrics: &Metrics,
    window: &mut Window,
    cx: &mut App,
) -> Option<Bounds<Pixels>> {
    let cell = |col: usize, row: usize| {
        point(
            bounds.origin.x + metrics.cell_width * col as f32,
            bounds.origin.y + metrics.line_height * row as f32,
        )
    };
    let draw = |text: String, col: usize, row: usize, cells: usize, style: &term::Cell, window: &mut Window, cx: &mut App| {
        if style.bg != term::DEFAULT_BG {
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
            underline: style.underline.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(colour(style.fg)),
                wavy: false,
            }),
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text.into(), px(FONT_SIZE), &[run], None);
        let _ = line.paint(cell(col, row), metrics.line_height, TextAlign::Left, None, window, cx);
    };

    for row in 0..snapshot.rows {
        let cells = snapshot.row(row);
        let mut start = 0;
        let mut text = String::new();
        for (col, current) in cells.iter().enumerate() {
            let same_style = |a: &term::Cell, b: &term::Cell| {
                a.fg == b.fg && a.bg == b.bg && a.bold == b.bold && a.italic == b.italic && a.underline == b.underline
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

    let (col, row) = snapshot.cursor?;
    let cursor = Bounds::new(cell(col, row), size(metrics.cell_width, metrics.line_height));
    window.paint_quad(fill(cursor, colour(term::DEFAULT_FG).opacity(0.5)));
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
        let line = window.text_system().shape_line(marked.to_string().into(), px(FONT_SIZE), &[run], None);
        let _ = line.paint(cursor.origin, metrics.line_height, TextAlign::Left, None, window, cx);
    }
    Some(cursor)
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let focus = self.focus.clone();
        let snapshot = self.terminal.snapshot();
        let marked = self.marked.clone();

        div()
            .id("terminal")
            .track_focus(&self.focus)
            .size_full()
            .p_2()
            .bg(colour(term::DEFAULT_BG))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)),
            )
            .child(
                canvas(
                    |_, window, _| metrics(window),
                    move |bounds, metrics, window, cx| {
                        let cols = (bounds.size.width / metrics.cell_width).floor().max(2.0) as u16;
                        let rows = (bounds.size.height / metrics.line_height).floor().max(2.0) as u16;
                        let cursor = paint_grid(&snapshot, &marked, bounds, &metrics, window, cx);
                        view.update(cx, |this, _| {
                            if this.grid != (cols, rows) {
                                this.grid = (cols, rows);
                                this.terminal.resize(cols, rows);
                            }
                            this.cursor_bounds = cursor;
                        });
                        window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
                    },
                )
                .size_full(),
            )
    }
}
