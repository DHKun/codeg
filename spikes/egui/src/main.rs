//! Toolkit prototype: egui 0.36 (eframe, wgpu renderer).
//!
//! The same five screens and scripted benchmarks as the gpui and iced
//! prototypes; see `spikes/README.md` and `spike_common::cli`.
//!
//! What egui does not ship and this file has to do by hand: the virtual
//! list for rows of different heights, CJK fonts (egui does no system font
//! fallback, so a font file is loaded explicitly), the terminal widget, and
//! reading images from the clipboard.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, UiBuilder, Vec2};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use spike_common::cli::{self, Bench, Screen};
use spike_common::corpus::{self, Node, Role};
use spike_common::metrics::{self, FrameRecorder, Report};
use spike_common::script::{self, View};
use spike_common::stream::{self, StreamEvent, StreamHandle};
use spike_common::term::{self, Key, Terminal};

const TOOLKIT: &str = "egui";
const APP_ID: &str = "codeg-spike-egui";
const IDLE_SECONDS: u64 = 60;
const STREAM_RATE: u32 = 400;
const OVERSCAN: f32 = 600.0;
const TERM_FONT: f32 = 14.0;
const TERM_LINE: f32 = 20.0;

const SCREENS: [(Screen, &str); 6] = [
    (Screen::Chat, "对话"),
    (Screen::Markdown, "Markdown"),
    (Screen::Term, "终端"),
    (Screen::Code, "代码与 diff"),
    (Screen::Canvas, "画布"),
    (Screen::Overlay, "浮层"),
];

struct Row {
    role: Role,
    source: String,
    /// Measured the first time the row is laid out; a guess until then.
    height: f32,
}

impl Row {
    fn new(role: Role, source: String) -> Self {
        let lines = source.lines().count().max(1) as f32;
        Self { role, source, height: 56.0 + lines * 22.0 }
    }
}

struct Run {
    bench: Bench,
    first_frame: Instant,
    measuring_since: Option<Instant>,
    recorder: FrameRecorder,
}

#[derive(Default)]
struct Inbox {
    text: String,
    done: bool,
}

/// Set by a timer thread when a waiting benchmark (startup, idle) or
/// `--exit-after` is due; the thread then asks for one repaint.
#[derive(Default)]
struct Due {
    scenario: Mutex<Option<&'static str>>,
    span_cpu_ms: AtomicU64,
    quit: AtomicBool,
    paste: AtomicBool,
    keys: AtomicBool,
}

pub struct App {
    args: cli::Args,
    screen: Screen,

    rows: Vec<Row>,
    tops: Vec<f32>,
    markdown: CommonMarkCache,
    scroll_y: f32,
    viewport_height: f32,
    scroll_to: Option<f32>,
    composer: String,
    focus_composer: bool,
    pasted: Vec<egui::TextureHandle>,
    paste_note: Option<String>,
    inbox: Arc<Mutex<Inbox>>,
    stream: Option<StreamHandle>,
    follow: bool,

    terminal: Option<Terminal>,
    grid: (u16, u16),
    preedit: String,
    code: Option<(String, String)>,
    nodes: Vec<Node>,
    edges: Vec<(u32, u32)>,
    view: View,
    overlay: Option<bool>,
    overlay_clicks: u32,

    run: Option<Run>,
    due: Arc<Due>,
    first_frame_ms: Option<f64>,
    logged: Option<(Vec2, f32, bool)>,
    renderer: String,
}

impl App {
    pub fn new(args: cli::Args) -> Self {
        let rows: Vec<Row> = corpus::messages(args.messages)
            .into_iter()
            .map(|message| Row::new(message.role, message.markdown))
            .collect();
        let (nodes, edges) = corpus::canvas(500);
        let mut app = Self {
            screen: args.screen,
            rows,
            tops: Vec::new(),
            markdown: CommonMarkCache::default(),
            scroll_y: 0.0,
            viewport_height: 700.0,
            scroll_to: None,
            composer: String::new(),
            focus_composer: !args.no_focus,
            pasted: Vec::new(),
            paste_note: None,
            inbox: Arc::default(),
            stream: None,
            follow: true,
            terminal: None,
            grid: (100, 30),
            preedit: String::new(),
            code: None,
            nodes,
            edges,
            view: View { pan_x: 40.0, pan_y: 40.0, zoom: 0.6 },
            overlay: args.overlay,
            overlay_clicks: 0,
            run: None,
            due: Arc::default(),
            first_frame_ms: None,
            logged: None,
            renderer: String::new(),
            args,
        };
        app.reflow();
        // Open on the newest message, as a chat does.
        app.scroll_to = Some(f32::MAX);
        app
    }

    // ---- the virtual list -------------------------------------------------

    fn reflow(&mut self) {
        self.tops.clear();
        let mut y = 0.0;
        for row in &self.rows {
            self.tops.push(y);
            y += row.height;
        }
        self.tops.push(y);
    }

    fn total_height(&self) -> f32 {
        self.tops.last().copied().unwrap_or(0.0)
    }

    fn max_scroll(&self) -> f32 {
        (self.total_height() - self.viewport_height).max(0.0)
    }

    fn push_row(&mut self, row: Row) {
        self.rows.push(row);
        self.reflow();
    }

    fn start_stream(&mut self, follow: bool, ctx: &egui::Context) {
        self.push_row(Row::new(Role::Assistant, String::new()));
        self.follow = follow;
        if follow {
            self.scroll_to = Some(f32::MAX);
        }
        let inbox = Arc::clone(&self.inbox);
        let ctx = ctx.clone();
        self.stream = Some(stream::spawn(corpus::stream_text(), STREAM_RATE, move |event| {
            let mut inbox = inbox.lock().expect("stream inbox");
            match event {
                StreamEvent::Chunk(chunk) => inbox.text.push_str(&chunk),
                StreamEvent::Done => inbox.done = true,
            }
            // Wake the UI from the simulator's thread. However many chunks
            // land before the next frame, that frame applies them all at once.
            ctx.request_repaint();
        }));
    }

    fn drain_stream(&mut self) {
        let (text, done) = {
            let mut inbox = self.inbox.lock().expect("stream inbox");
            (std::mem::take(&mut inbox.text), std::mem::take(&mut inbox.done))
        };
        if done {
            self.stream = None;
        }
        if text.is_empty() {
            return;
        }
        if let Some(row) = self.rows.last_mut() {
            row.source.push_str(&text);
        }
        if self.follow {
            self.scroll_to = Some(f32::MAX);
        }
    }

    fn send(&mut self, ctx: &egui::Context) {
        let text = self.composer.trim_end().to_string();
        if text.trim().is_empty() && self.pasted.is_empty() {
            return;
        }
        self.push_row(Row::new(Role::User, text));
        self.composer.clear();
        self.pasted.clear();
        self.paste_note = None;
        self.start_stream(true, ctx);
    }

    /// The conversation: only the rows that intersect the viewport are laid
    /// out, each placed at its remembered offset inside a spacer as tall as
    /// the whole list.
    pub fn chat_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::bottom("composer").show(ui, |ui| {
            ui.add_space(8.0);
            if !self.pasted.is_empty() {
                ui.horizontal(|ui| {
                    for texture in &self.pasted {
                        ui.add(egui::Image::new(texture).max_size(Vec2::splat(64.0)));
                    }
                });
            }
            if let Some(note) = &self.paste_note {
                ui.small(note);
            }
            let response = ui.add(
                egui::TextEdit::multiline(&mut self.composer)
                    .hint_text("发送消息…（Enter 换行，点「发送」提交）")
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut self.focus_composer) {
                response.request_focus();
            }
            ui.horizontal(|ui| {
                if ui.button("粘贴图片").clicked() {
                    self.paste_image(&ctx);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("发送").clicked() {
                        self.send(&ctx);
                    }
                });
            });
            ui.add_space(8.0);
        });

        egui::CentralPanel::default().show(ui, |ui| {
            let total = self.total_height();
            let mut area = egui::ScrollArea::vertical().id_salt("chat").auto_shrink(false).animated(false);
            if let Some(target) = self.scroll_to.take() {
                area = area.vertical_scroll_offset(target.min(self.max_scroll()));
            }
            let mut measured: Vec<(usize, f32)> = Vec::new();
            let output = area.show_viewport(ui, |ui, viewport| {
                ui.set_height(total);
                let origin = ui.min_rect().min;
                let width = ui.available_width();
                let top = (viewport.min.y - OVERSCAN).max(0.0);
                let bottom = viewport.max.y + OVERSCAN;
                let first = self.tops.partition_point(|y| *y <= top).saturating_sub(1);
                let last = self.tops.partition_point(|y| *y < bottom).min(self.rows.len());
                for index in first..last {
                    let rect = Rect::from_min_size(
                        Pos2::new(origin.x, origin.y + self.tops[index]),
                        Vec2::new(width, self.rows[index].height),
                    );
                    let mut child = ui.new_child(
                        UiBuilder::new().id_salt(index).max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    row_ui(&mut child, &self.rows[index], &mut self.markdown, index);
                    let height = child.min_rect().height();
                    if (height - self.rows[index].height).abs() > 0.5 {
                        measured.push((index, height));
                    }
                }
            });
            self.scroll_y = output.state.offset.y;
            self.viewport_height = output.inner_rect.height();
            if !measured.is_empty() {
                // Rows above the viewport that changed size would shift what
                // is in view; move the offset by the same amount.
                let mut shift = 0.0;
                for (index, height) in measured {
                    if self.tops[index] < self.scroll_y {
                        shift += height - self.rows[index].height;
                    }
                    self.rows[index].height = height;
                }
                self.reflow();
                if shift != 0.0 && self.run.is_none() && self.scroll_to.is_none() {
                    self.scroll_to = Some(self.scroll_y + shift);
                }
                ctx.request_repaint();
            }
        });
    }

    fn paste_image(&mut self, ctx: &egui::Context) {
        // egui's clipboard only reads text, and a Ctrl+V with no text on the
        // clipboard produces no event at all, so images go through arboard.
        let image = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_image());
        match image {
            Ok(image) => {
                let bytes = image.bytes.len();
                let pixels = egui::ColorImage::from_rgba_unmultiplied([image.width, image.height], &image.bytes);
                self.pasted.push(ctx.load_texture("pasted", pixels, Default::default()));
                self.paste_note = Some(format!("已粘贴 1 张图片，{}x{}", image.width, image.height));
                eprintln!("[spike] pasted-image count=1 bytes={bytes}");
            }
            Err(error) => {
                self.paste_note = Some(format!("剪贴板里没有读到图片：{error}"));
                eprintln!("[spike] pasted-image count=0 error={error}");
            }
        }
    }

    // ---- the other screens ------------------------------------------------

    fn terminal_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let terminal = self.terminal.get_or_insert_with(|| {
            let wake = ctx.clone();
            Terminal::spawn(self.args.term_cmd.as_deref(), 100, 30, move || wake.request_repaint())
                .expect("start the terminal")
        });

        let font = FontId::monospace(TERM_FONT);
        let cell_width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, 'm'));
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        if response.clicked() || !self.args.no_focus && !response.has_focus() && self.first_frame_ms.is_none() {
            response.request_focus();
        }
        let cols = (rect.width() / cell_width).floor().max(2.0) as u16;
        let rows = (rect.height() / TERM_LINE).floor().max(2.0) as u16;
        if self.grid != (cols, rows) {
            self.grid = (cols, rows);
            terminal.resize(cols, rows);
        }

        if response.has_focus() {
            let app_cursor = terminal.app_cursor();
            let events = ui.input(|input| input.events.clone());
            for event in events {
                match event {
                    egui::Event::Text(text) | egui::Event::Paste(text) => terminal.write(text.as_bytes()),
                    egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => self.preedit = text,
                    egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                        self.preedit.clear();
                        terminal.write(text.as_bytes());
                    }
                    egui::Event::Key { key, pressed: true, modifiers, .. } => {
                        let mapped = match key {
                            egui::Key::Enter => Some(Key::Enter),
                            egui::Key::Backspace => Some(Key::Backspace),
                            egui::Key::Tab => Some(Key::Tab),
                            egui::Key::Escape => Some(Key::Escape),
                            egui::Key::ArrowUp => Some(Key::Up),
                            egui::Key::ArrowDown => Some(Key::Down),
                            egui::Key::ArrowLeft => Some(Key::Left),
                            egui::Key::ArrowRight => Some(Key::Right),
                            egui::Key::Home => Some(Key::Home),
                            egui::Key::End => Some(Key::End),
                            egui::Key::PageUp => Some(Key::PageUp),
                            egui::Key::PageDown => Some(Key::PageDown),
                            egui::Key::Delete => Some(Key::Delete),
                            _ => None,
                        };
                        if let Some(mapped) = mapped {
                            terminal.write(term::key_bytes(mapped, app_cursor));
                        } else if modifiers.ctrl {
                            let name = key.name();
                            if let (Some(letter), 1) = (name.chars().next(), name.len()) {
                                if let Some(byte) = term::ctrl_byte(letter) {
                                    terminal.write(&[byte]);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Keep Tab and the arrow keys for the terminal rather than focus
            // navigation.
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                );
            });
        }

        let snapshot = terminal.snapshot();
        let painter = ui.painter_at(rect);
        let colour = |rgb: [u8; 3]| Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        painter.rect_filled(rect, 0.0, colour(term::DEFAULT_BG));
        let cell = |col: usize, row: usize| Pos2::new(rect.min.x + col as f32 * cell_width, rect.min.y + row as f32 * TERM_LINE);
        let draw = |text: &str, col: usize, row: usize, cells: usize, style: &term::Cell| {
            if style.bg != term::DEFAULT_BG {
                painter.rect_filled(
                    Rect::from_min_size(cell(col, row), Vec2::new(cells as f32 * cell_width, TERM_LINE)),
                    0.0,
                    colour(style.bg),
                );
            }
            if !text.trim().is_empty() {
                painter.text(cell(col, row), Align2::LEFT_TOP, text, font.clone(), colour(style.fg));
            }
        };
        for row in 0..snapshot.rows {
            let cells = snapshot.row(row);
            let mut start = 0;
            let mut text = String::new();
            for (col, current) in cells.iter().enumerate() {
                let same = |a: &term::Cell, b: &term::Cell| a.fg == b.fg && a.bg == b.bg;
                let breaks = current.wide || current.spacer || (col > start && !same(&cells[start], current));
                if breaks && !text.is_empty() {
                    draw(&std::mem::take(&mut text), start, row, col - start, &cells[start]);
                }
                if current.spacer {
                    start = col + 1;
                } else if current.wide {
                    draw(&current.ch.to_string(), col, row, 2, current);
                    start = col + 1;
                } else {
                    if text.is_empty() {
                        start = col;
                    }
                    text.push(current.ch);
                }
            }
            if !text.is_empty() {
                draw(&text, start, row, cells.len() - start, &cells[start]);
            }
        }
        if let Some((col, row)) = snapshot.cursor {
            let cursor = Rect::from_min_size(cell(col, row), Vec2::new(cell_width, TERM_LINE));
            painter.rect_filled(cursor, 0.0, colour(term::DEFAULT_FG).gamma_multiply(0.5));
            if !self.preedit.is_empty() {
                painter.text(cursor.min, Align2::LEFT_TOP, &self.preedit, font.clone(), Color32::from_rgb(0xff, 0xd7, 0x5f));
            }
            if response.has_focus() {
                // Tell the input method where the caret is, for its candidate window.
                ui.output_mut(|output| {
                    output.ime = Some(egui::output::IMEOutput {
                        purpose: egui::IMEPurpose::Terminal,
                        rect,
                        cursor_rect: cursor,
                        should_interrupt_composition: false,
                    });
                });
            }
        }
    }

    fn code_ui(&mut self, ui: &mut egui::Ui) {
        let (file, diff) = self
            .code
            .get_or_insert_with(|| (corpus::code_file(5_000), corpus::unified_diff()));
        let theme = egui_extras::syntax_highlighting::CodeTheme::from_style(ui.style());
        let pane = |ui: &mut egui::Ui, title: &str, text: &mut String, language: &'static str| {
            ui.small(title);
            let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
                let mut job = egui_extras::syntax_highlighting::highlight(
                    ui.ctx(), ui.style(), &theme, buffer.as_str(), language,
                );
                job.wrap.max_width = wrap_width;
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            };
            egui::ScrollArea::both().id_salt(title).auto_shrink(false).show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(text)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .layouter(&mut layouter),
                );
            });
        };
        ui.columns(2, |columns| {
            pane(&mut columns[0], "src/handlers.rs（5000 行，可编辑）", file, "rs");
            pane(&mut columns[1], "unified diff", diff, "diff");
        });
    }

    fn canvas_ui(&mut self, ui: &mut egui::Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::drag());
        if response.dragged() {
            let delta = response.drag_delta();
            self.view.pan_x += delta.x / self.view.zoom;
            self.view.pan_y += delta.y / self.view.zoom;
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.view.zoom = (self.view.zoom * (1.0 + scroll * 0.002)).clamp(0.1, 3.0);
            }
        }
        let view = self.view;
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals();
        let (card, border, text) = (visuals.faint_bg_color, visuals.widgets.noninteractive.bg_stroke.color, visuals.text_color());
        let on_screen = |node: &Node| {
            Rect::from_min_size(
                Pos2::new(rect.min.x + (node.x + view.pan_x) * view.zoom, rect.min.y + (node.y + view.pan_y) * view.zoom),
                Vec2::new(node.w * view.zoom, node.h * view.zoom),
            )
        };
        let stroke = Stroke::new((1.5 * view.zoom).max(0.75), border);
        for (from, to) in &self.edges {
            let (a, b) = (on_screen(&self.nodes[*from as usize]), on_screen(&self.nodes[*to as usize]));
            if !a.intersects(rect) && !b.intersects(rect) {
                continue;
            }
            let (start, end) = (a.center(), b.center());
            let bend = Vec2::new(60.0 * view.zoom, 0.0);
            painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                [start, start + bend, end - bend, end],
                false,
                Color32::TRANSPARENT,
                stroke,
            ));
        }
        let font = FontId::proportional(13.0 * view.zoom);
        for node in &self.nodes {
            let screen = on_screen(node);
            if !screen.intersects(rect) {
                continue;
            }
            painter.rect(screen, 8.0 * view.zoom, card, Stroke::new(1.0, border), StrokeKind::Inside);
            if view.zoom >= 0.3 {
                painter.text(
                    screen.min + Vec2::new(10.0, 8.0) * view.zoom,
                    Align2::LEFT_TOP,
                    &node.title,
                    font.clone(),
                    text,
                );
            }
        }
    }

    fn overlay_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.label("浮层窗口：透明、置顶、可选鼠标穿透。egui 走 winit，没有 layer-shell，用的是普通顶层窗口。");
        ui.horizontal(|ui| {
            if ui.button("打开浮层（鼠标穿透）").clicked() {
                self.overlay = Some(true);
            }
            if ui.button("打开浮层（可点击）").clicked() {
                self.overlay = Some(false);
            }
            if ui.button("关闭浮层").clicked() {
                self.overlay = None;
            }
        });
        ui.label(if self.overlay.is_some() { "浮层已打开。" } else { "浮层未打开。" });
    }

    fn overlay_window(&mut self, ctx: &egui::Context) {
        let Some(click_through) = self.overlay else { return };
        let builder = egui::ViewportBuilder::default()
            .with_title("codeg spike overlay")
            .with_app_id(format!("{APP_ID}-overlay"))
            .with_inner_size([200.0, 200.0])
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_mouse_passthrough(click_through);
        let mut clicked = false;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("overlay"), builder, |ui, _| {
            let rect = ui.max_rect();
            let response = ui.allocate_rect(rect, Sense::click());
            clicked = response.clicked();
            let painter = ui.painter();
            painter.circle(rect.center(), 80.0, Color32::from_rgba_unmultiplied(51, 140, 242, 217), Stroke::new(2.0, Color32::WHITE));
            painter.text(rect.center(), Align2::CENTER_CENTER, "桌宠 🐱", FontId::proportional(16.0), Color32::WHITE);
        });
        if clicked {
            self.overlay_clicks += 1;
            eprintln!("[spike] overlay-click count={}", self.overlay_clicks);
        }
    }

    // ---- benchmarks -------------------------------------------------------

    fn schedule(&mut self, ctx: &egui::Context) {
        let settle = Duration::from_secs_f32(self.args.settle);
        let due = Arc::clone(&self.due);
        let wake = ctx.clone();
        let (bench, exit_after, paste, keys) =
            (self.args.bench, self.args.exit_after, self.args.paste, self.args.term_keys.is_some());
        match bench {
            Some(Bench::Startup | Bench::Idle) | None => {
                std::thread::spawn(move || {
                    if paste || keys {
                        std::thread::sleep(Duration::from_millis(if keys { 1000 } else { 1500 }));
                        due.paste.store(paste, Ordering::Release);
                        due.keys.store(keys, Ordering::Release);
                        wake.request_repaint();
                    }
                    match bench {
                        Some(Bench::Startup) => {
                            std::thread::sleep(Duration::from_millis(1500));
                            *due.scenario.lock().unwrap() = Some("startup");
                        }
                        Some(Bench::Idle) => {
                            std::thread::sleep(settle.max(Duration::from_secs(3)));
                            let before = metrics::cpu_time();
                            eprintln!("[spike] idle-span-begin");
                            std::thread::sleep(Duration::from_secs(IDLE_SECONDS));
                            eprintln!("[spike] idle-span-end");
                            due.span_cpu_ms.store((metrics::cpu_time() - before).as_millis() as u64, Ordering::Release);
                            *due.scenario.lock().unwrap() = Some("idle");
                        }
                        _ => match exit_after {
                            Some(seconds) => {
                                std::thread::sleep(Duration::from_secs_f32(seconds));
                                due.quit.store(true, Ordering::Release);
                            }
                            None => return,
                        },
                    }
                    wake.request_repaint();
                });
            }
            Some(bench) => {
                self.run = Some(Run { bench, first_frame: Instant::now(), measuring_since: None, recorder: FrameRecorder::default() });
            }
        }
    }

    fn on_frame(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(metrics::ms_since_process_start());
            if let Some(state) = frame.wgpu_render_state() {
                let info = state.adapter.get_info();
                self.renderer = format!("{} / {:?} {}", info.name, info.backend, info.driver_info);
            }
            self.schedule(ctx);
        }
        let size = ctx.content_rect().size();
        let now = (size, ctx.pixels_per_point(), ctx.input(|input| input.viewport().maximized.unwrap_or(false)));
        if self.logged != Some(now) {
            self.logged = Some(now);
            eprintln!(
                "[spike] toolkit={TOOLKIT} viewport={}x{} scale={} maximized={} renderer={}",
                size.x, size.y, now.1, now.2, self.renderer
            );
        }
        self.drain_stream();

        if self.due.paste.swap(false, Ordering::AcqRel) {
            self.paste_image(ctx);
        }
        if self.due.keys.swap(false, Ordering::AcqRel) {
            if let (Some(terminal), Some(keys)) = (&self.terminal, &self.args.term_keys) {
                terminal.write(keys.as_bytes());
            }
        }
        if self.due.quit.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let due = self.due.scenario.lock().unwrap().take();
        if let Some(scenario) = due {
            let span_cpu_ms = self.due.span_cpu_ms.load(Ordering::Acquire);
            self.finish(ctx, scenario, Default::default(), span_cpu_ms);
            return;
        }

        let Some(mut run) = self.run.take() else { return };
        ctx.request_repaint();
        if run.first_frame.elapsed().as_secs_f32() < self.args.settle {
            self.run = Some(run);
            return;
        }
        let started = match run.measuring_since {
            Some(started) => started,
            None => {
                run.recorder.reset();
                if matches!(run.bench, Bench::Stream | Bench::ScrollStream) {
                    self.start_stream(run.bench == Bench::Stream, ctx);
                }
                *run.measuring_since.insert(Instant::now())
            }
        };
        run.recorder.frame();
        let elapsed = started.elapsed().as_secs_f32();
        match run.bench {
            Bench::Scroll | Bench::ScrollStream => {
                self.scroll_to = Some(script::scroll_offset(elapsed, self.max_scroll()));
            }
            Bench::Canvas => self.view = script::canvas_view(elapsed),
            _ => {}
        }
        let length = match run.bench {
            Bench::Frames => self.args.exit_after.unwrap_or(script::BENCH_SECONDS),
            _ => script::BENCH_SECONDS,
        };
        if elapsed >= length {
            self.finish(ctx, run.bench.name(), run.recorder.stats(), 0);
        } else {
            self.run = Some(run);
        }
    }

    fn finish(&mut self, ctx: &egui::Context, scenario: &str, frames: metrics::FrameStats, span_cpu_ms: u64) {
        let size = ctx.content_rect().size();
        let report = Report {
            toolkit: TOOLKIT.into(),
            scenario: scenario.into(),
            messages: self.args.messages,
            scale_factor: ctx.pixels_per_point() as f64,
            window_logical: (size.x as f64, size.y as f64),
            renderer: self.renderer.clone(),
            first_frame_ms: self.first_frame_ms.unwrap_or_default(),
            content_ready_ms: self.first_frame_ms.unwrap_or_default(),
            frames,
            process: metrics::process_stats(),
            span_cpu_ms,
            notes: Vec::new(),
        };
        eprintln!("[spike] report {}", serde_json::to_string(&report).unwrap_or_default());
        if let Some(path) = &self.args.report {
            if let Err(error) = report.write(path) {
                eprintln!("[spike] could not write {}: {error}", path.display());
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn row_ui(ui: &mut egui::Ui, row: &Row, cache: &mut CommonMarkCache, index: usize) {
    let (label, tinted) = match row.role {
        Role::User => ("你", true),
        Role::Assistant => ("Agent", false),
    };
    let fill = if tinted { ui.visuals().faint_bg_color } else { Color32::TRANSPARENT };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(8.0)
        .inner_margin(12.0)
        .outer_margin(egui::Margin::symmetric(16, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.small(label);
            ui.push_id(index, |ui| CommonMarkViewer::new().show(ui, cache, &row.source));
        });
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // Transparent, so the overlay viewport can be see-through; the main
        // window's panels paint their own background.
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.on_frame(&ctx, frame);

        egui::Panel::left("nav").exact_size(128.0).resizable(false).show(ui, |ui| {
            ui.add_space(8.0);
            for (screen, label) in SCREENS {
                if ui.add_sized([112.0, 28.0], egui::Button::selectable(self.screen == screen, label)).clicked() {
                    self.screen = screen;
                }
            }
        });
        egui::CentralPanel::default().show(ui, |ui| match self.screen {
            Screen::Chat => self.chat_ui(ui),
            Screen::Markdown => {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    CommonMarkViewer::new().show(ui, &mut self.markdown, corpus::SAMPLE_DOC);
                });
            }
            Screen::Term => self.terminal_ui(ui),
            Screen::Code => self.code_ui(ui),
            Screen::Canvas => self.canvas_ui(ui),
            Screen::Overlay => self.overlay_ui(ui),
        });
        self.overlay_window(&ctx);
    }
}

/// egui falls back only among the fonts it was given, so a CJK font has to be
/// loaded from disk; fontconfig says which file and which face in it.
fn install_cjk_font(ctx: &egui::Context) {
    let query = std::process::Command::new("fc-match")
        .args(["-f", "%{file}\n%{index}", "Noto Sans CJK SC"])
        .output();
    let Ok(output) = query else { return };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let (Some(file), index) = (lines.next(), lines.next().and_then(|i| i.parse::<u32>().ok()).unwrap_or(0)) else {
        return;
    };
    let Ok(bytes) = std::fs::read(file) else { return };
    eprintln!("[spike] cjk-font file={file} index={index} bytes={}", bytes.len());
    let mut fonts = egui::FontDefinitions::default();
    let mut data = egui::FontData::from_owned(bytes);
    data.index = index;
    fonts.font_data.insert("cjk".to_owned(), Arc::new(data));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push("cjk".to_owned());
    }
    ctx.set_fonts(fonts);
}

fn main() -> eframe::Result {
    let args = cli::parse();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("codeg spike · egui")
            .with_app_id(APP_ID)
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "codeg spike · egui",
        options,
        Box::new(move |cc| {
            install_cjk_font(&cc.egui_ctx);
            cc.egui_ctx.set_theme(egui::Theme::Light);
            Ok(Box::new(App::new(args)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable as _;
    use egui_kittest::Harness;

    /// No display needed: kittest runs the UI closure against an off-screen
    /// context and finds widgets through the accessibility tree.
    #[test]
    fn typing_and_sending_adds_a_message() {
        let app = App::new(cli::Args { messages: 20, no_focus: true, ..Default::default() });
        let mut harness = Harness::builder()
            .with_size(Vec2::new(900.0, 700.0))
            .build_ui_state(|ui, app: &mut App| app.chat_ui(ui), app);
        harness.run();

        // Code blocks in the messages are text areas too; the composer is the
        // one with nothing in it.
        fn composer<'a>(harness: &'a Harness<'_, App>) -> egui_kittest::Node<'a> {
            harness
                .get_all_by_role(egui::accesskit::Role::MultilineTextInput)
                .find(|node| node.value().unwrap_or_default().is_empty())
                .expect("the composer is on screen")
        }
        composer(&harness).focus();
        harness.run();
        composer(&harness).type_text("你好 hello");
        harness.run();
        assert_eq!(harness.state().composer, "你好 hello");

        harness.get_by_label("发送").click();
        // One frame only: the reply starts streaming and would keep `run`
        // repainting until it is done.
        harness.step();
        // The user's message and the assistant row the reply streams into.
        assert_eq!(harness.state().rows.len(), 22);
        assert_eq!(harness.state().rows[20].source, "你好 hello");
    }
}
