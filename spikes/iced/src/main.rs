//! Toolkit prototype: iced 0.14.
//!
//! The same five screens and scripted benchmarks as the gpui and egui
//! prototypes; see `spikes/README.md` and `spike_common::cli`.
//!
//! What iced does not ship and this file has to do by hand: the virtual
//! list (only the rows in view are built, around spacers sized from measured
//! heights) and reading images from the clipboard.

mod nodes;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::widget::{
    button, column, container, markdown, operation, row, scrollable, sensor, space, text,
    text_editor,
};
use iced::{highlighter, window, Color, Element, Fill, Font, Size, Subscription, Task, Theme};
use spike_common::cli::{self, Bench, Screen};
use spike_common::corpus::{self, Role};
use spike_common::metrics::{self, FrameRecorder, Report};
use spike_common::script;
use spike_common::stream::{self, StreamEvent, StreamHandle};

const TOOLKIT: &str = "iced";
const APP_ID: &str = "codeg-spike-iced";
const CHAT: &str = "chat";
const COMPOSER: &str = "composer";
const IDLE_SECONDS: u64 = 60;
const STREAM_RATE: u32 = 400;
/// Rows built beyond each edge of the viewport.
const OVERSCAN: f32 = 600.0;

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
    /// Parsed on first use: parsing 5000 messages up front would be most of
    /// the startup time.
    content: Option<markdown::Content>,
    height: f32,
}

impl Row {
    fn new(role: Role, source: String) -> Self {
        // A guess until the row has been laid out once.
        let lines = source.lines().count().max(1) as f32;
        Self { role, source, content: None, height: 56.0 + lines * 22.0 }
    }
}

struct Run {
    bench: Bench,
    first_frame: Instant,
    measuring_since: Option<Instant>,
    recorder: FrameRecorder,
}

/// What the stream simulator's thread leaves for the UI to pick up once a
/// frame: everything that arrived since the last one, as a single append.
#[derive(Default)]
struct Inbox {
    text: String,
    done: bool,
}

struct App {
    args: cli::Args,
    screen: Screen,
    theme: Theme,
    main: Option<window::Id>,
    overlay: Option<(window::Id, bool)>,

    rows: Vec<Row>,
    /// `tops[i]` is the y of row `i`; one extra entry holds the total height.
    tops: Vec<f32>,
    scroll_y: f32,
    viewport_height: f32,
    composer: text_editor::Content,
    paste_note: Option<String>,
    inbox: Arc<Mutex<Inbox>>,
    stream: Option<StreamHandle>,
    follow: bool,

    sample: markdown::Content,
    terminal: Option<iced_term::Terminal>,
    code: Option<(text_editor::Content, text_editor::Content)>,
    canvas: nodes::Canvas,

    run: Option<Run>,
    first_frame_ms: Option<f64>,
    content_ready_ms: Option<f64>,
    scale: f32,
    size: Size,
    renderer: String,
}

#[derive(Debug, Clone)]
enum Message {
    Opened(window::Id),
    Frame,
    Show(Screen),
    Scrolled(scrollable::Viewport),
    Measured(usize, f32),
    Link(markdown::Uri),
    Compose(text_editor::Action),
    Send,
    Terminal(iced_term::Event),
    TypeKeys,
    Code(bool, text_editor::Action),
    Canvas(nodes::Event),
    OpenOverlay(Option<bool>),
    OverlayOpened(window::Id, bool),
    OverlayClicked,
    Resized(window::Id, Size),
    Scale(f32),
    System(Box<iced::system::Information>),
    Paste,
    IdleBegin,
    Finish(&'static str, u64),
    Quit,
}

impl App {
    fn new(args: cli::Args) -> (Self, Task<Message>) {
        let rows: Vec<Row> = corpus::messages(args.messages)
            .into_iter()
            .map(|message| Row::new(message.role, message.markdown))
            .collect();
        let (_, open) = window::open(window::Settings {
            size: Size::new(1280.0, 800.0),
            platform_specific: window::settings::PlatformSpecific {
                application_id: APP_ID.into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut app = Self {
            screen: args.screen,
            theme: Theme::Light,
            main: None,
            overlay: None,
            rows,
            tops: Vec::new(),
            scroll_y: f32::MAX,
            viewport_height: 700.0,
            composer: text_editor::Content::new(),
            paste_note: None,
            inbox: Arc::default(),
            stream: None,
            follow: true,
            sample: markdown::Content::parse(corpus::SAMPLE_DOC),
            terminal: None,
            code: None,
            canvas: nodes::Canvas::new(),
            run: None,
            first_frame_ms: None,
            content_ready_ms: None,
            scale: 1.0,
            size: Size::new(1280.0, 800.0),
            renderer: String::new(),
            args,
        };
        app.reflow();
        app.scroll_y = app.max_scroll();
        app.parse_visible();
        app.prepare(app.screen);
        (app, open.map(Message::Opened))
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

    /// The rows that intersect the viewport, plus the overscan.
    fn visible(&self) -> std::ops::Range<usize> {
        if self.rows.is_empty() {
            return 0..0;
        }
        let top = (self.scroll_y - OVERSCAN).max(0.0);
        let bottom = self.scroll_y + self.viewport_height + OVERSCAN;
        let first = self.tops.partition_point(|y| *y <= top).saturating_sub(1);
        let last = self.tops.partition_point(|y| *y < bottom).min(self.rows.len());
        first..last.max(first + 1)
    }

    fn parse_visible(&mut self) {
        for index in self.visible() {
            let row = &mut self.rows[index];
            if row.content.is_none() {
                row.content = Some(markdown::Content::parse(&row.source));
            }
        }
    }

    fn push_row(&mut self, row: Row) {
        self.rows.push(row);
        self.reflow();
    }

    fn start_stream(&mut self, follow: bool) -> Task<Message> {
        let mut row = Row::new(Role::Assistant, String::new());
        row.content = Some(markdown::Content::new());
        self.push_row(row);
        self.follow = follow;
        let inbox = Arc::clone(&self.inbox);
        self.stream = Some(stream::spawn(corpus::stream_text(), STREAM_RATE, move |event| {
            let mut inbox = inbox.lock().expect("stream inbox");
            match event {
                StreamEvent::Chunk(chunk) => inbox.text.push_str(&chunk),
                StreamEvent::Done => inbox.done = true,
            }
        }));
        if follow {
            operation::snap_to_end(CHAT)
        } else {
            Task::none()
        }
    }

    /// Apply whatever streamed in since the last frame, as one append.
    fn drain_stream(&mut self) -> Task<Message> {
        let (text, done) = {
            let mut inbox = self.inbox.lock().expect("stream inbox");
            (std::mem::take(&mut inbox.text), std::mem::take(&mut inbox.done))
        };
        if done {
            self.stream = None;
        }
        if text.is_empty() {
            return Task::none();
        }
        if let Some(content) = self.rows.last_mut().and_then(|row| row.content.as_mut()) {
            content.push_str(&text);
        }
        if self.follow {
            operation::snap_to_end(CHAT)
        } else {
            Task::none()
        }
    }

    // ---- screens ----------------------------------------------------------

    fn prepare(&mut self, screen: Screen) {
        match screen {
            Screen::Term if self.terminal.is_none() => {
                let (program, args) = match &self.args.term_cmd {
                    Some(command) => ("/bin/sh".to_string(), vec!["-c".to_string(), command.clone()]),
                    None => (std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()), vec![]),
                };
                let settings = iced_term::settings::Settings {
                    backend: iced_term::settings::BackendSettings { program, args, ..Default::default() },
                    ..Default::default()
                };
                self.terminal = iced_term::Terminal::new(0, settings).ok();
            }
            Screen::Code if self.code.is_none() => {
                self.code = Some((
                    text_editor::Content::with_text(&corpus::code_file(5_000)),
                    text_editor::Content::with_text(&corpus::unified_diff()),
                ));
            }
            _ => {}
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Opened(id) => {
                self.main = Some(id);
                let mut tasks = vec![
                    operation::snap_to_end(CHAT),
                    window::scale_factor(id).map(Message::Scale),
                    iced::system::information().map(|info| Message::System(Box::new(info))),
                ];
                if !self.args.no_focus {
                    tasks.push(operation::focus_next());
                }
                let settle = Duration::from_secs_f32(self.args.settle);
                match self.args.bench {
                    Some(Bench::Startup) => tasks.push(after(Duration::from_millis(1500), Message::Finish("startup", 0))),
                    Some(Bench::Idle) => tasks.push(after(settle.max(Duration::from_secs(3)), Message::IdleBegin)),
                    Some(bench) => {
                        self.run = Some(Run {
                            bench,
                            first_frame: Instant::now(),
                            measuring_since: None,
                            recorder: FrameRecorder::default(),
                        });
                    }
                    None => {
                        if let Some(seconds) = self.args.exit_after {
                            tasks.push(after(Duration::from_secs_f32(seconds), Message::Quit));
                        }
                    }
                }
                if self.args.term_keys.is_some() {
                    tasks.push(after(Duration::from_secs(1), Message::TypeKeys));
                }
                if self.args.paste {
                    tasks.push(after(Duration::from_millis(1500), Message::Paste));
                }
                if let Some(click_through) = self.args.overlay {
                    tasks.push(Task::done(Message::OpenOverlay(Some(click_through))));
                }
                Task::batch(tasks)
            }
            Message::Frame => self.on_frame(),
            Message::Show(screen) => {
                self.screen = screen;
                self.prepare(screen);
                Task::none()
            }
            Message::Scrolled(viewport) => {
                self.scroll_y = viewport.absolute_offset().y;
                self.viewport_height = viewport.bounds().height;
                self.parse_visible();
                Task::none()
            }
            Message::Measured(index, height) => {
                let Some(row) = self.rows.get_mut(index) else { return Task::none() };
                let delta = height - row.height;
                if delta.abs() < 0.5 {
                    return Task::none();
                }
                row.height = height;
                let above = self.tops.get(index).is_some_and(|top| *top < self.scroll_y);
                self.reflow();
                // A row above the viewport changed size: move with it, or the
                // content in view would jump.
                if above && self.run.is_none() {
                    self.scroll_y += delta;
                    operation::scroll_by(CHAT, scrollable::AbsoluteOffset { x: 0.0, y: delta })
                } else {
                    Task::none()
                }
            }
            Message::Link(uri) => {
                eprintln!("[spike] link-clicked {uri}");
                Task::none()
            }
            Message::Compose(action) => {
                self.composer.perform(action);
                Task::none()
            }
            Message::Send => {
                let text = self.composer.text();
                if text.trim().is_empty() {
                    return Task::none();
                }
                let mut row = Row::new(Role::User, text.trim_end().to_string());
                row.content = Some(markdown::Content::parse(&row.source));
                self.push_row(row);
                self.composer = text_editor::Content::new();
                self.paste_note = None;
                self.start_stream(true)
            }
            Message::Terminal(iced_term::Event::BackendCall(_, command)) => {
                if let Some(terminal) = &mut self.terminal {
                    let _ = terminal.handle(iced_term::Command::ProxyToBackend(command));
                }
                Task::none()
            }
            Message::TypeKeys => {
                if let (Some(terminal), Some(keys)) = (&mut self.terminal, &self.args.term_keys) {
                    let write = iced_term::BackendCommand::Write(keys.as_bytes().to_vec());
                    let _ = terminal.handle(iced_term::Command::ProxyToBackend(write));
                }
                Task::none()
            }
            Message::Code(diff, action) => {
                if let Some((file, patch)) = &mut self.code {
                    if diff { patch.perform(action) } else { file.perform(action) }
                }
                Task::none()
            }
            Message::Canvas(event) => {
                self.canvas.apply(event);
                Task::none()
            }
            Message::OpenOverlay(mode) => {
                let close = match self.overlay.take() {
                    Some((id, _)) => window::close(id),
                    None => Task::none(),
                };
                let Some(click_through) = mode else { return close };
                // iced runs on winit, which has no layer-shell: this is an
                // ordinary top-level asked to stay on top, and on Wayland the
                // compositor is free to ignore that.
                let (_, open) = window::open(window::Settings {
                    size: Size::new(200.0, 200.0),
                    transparent: true,
                    decorations: false,
                    resizable: false,
                    level: window::Level::AlwaysOnTop,
                    platform_specific: window::settings::PlatformSpecific {
                        application_id: format!("{APP_ID}-overlay"),
                        ..Default::default()
                    },
                    ..Default::default()
                });
                Task::batch([close, open.map(move |id| Message::OverlayOpened(id, click_through))])
            }
            Message::OverlayOpened(id, click_through) => {
                self.overlay = Some((id, click_through));
                eprintln!("[spike] overlay-opened layer-shell=false click_through={click_through}");
                if click_through {
                    window::enable_mouse_passthrough(id)
                } else {
                    Task::none()
                }
            }
            Message::OverlayClicked => {
                eprintln!("[spike] overlay-click");
                Task::none()
            }
            Message::Resized(id, size) => {
                if Some(id) != self.main {
                    return Task::none();
                }
                self.size = size;
                self.log_geometry();
                window::scale_factor(id).map(Message::Scale)
            }
            Message::Scale(scale) => {
                if (scale - self.scale).abs() > f32::EPSILON {
                    self.scale = scale;
                    self.log_geometry();
                }
                Task::none()
            }
            Message::System(info) => {
                self.renderer = format!("{} / {}", info.graphics_adapter, info.graphics_backend);
                self.log_geometry();
                Task::none()
            }
            Message::Paste => {
                // iced's clipboard API is text only; images need another crate.
                eprintln!("[spike] pasted-image unsupported: iced::clipboard reads text only");
                self.paste_note = Some("iced 的剪贴板接口只支持文本，粘贴图片需要另接 crate".into());
                Task::none()
            }
            Message::IdleBegin => {
                eprintln!("[spike] idle-span-begin");
                let before = metrics::cpu_time();
                Task::perform(
                    async move {
                        tokio::time::sleep(Duration::from_secs(IDLE_SECONDS)).await;
                        (metrics::cpu_time() - before).as_millis() as u64
                    },
                    |used| Message::Finish("idle", used),
                )
            }
            Message::Finish(scenario, span_cpu_ms) => {
                if scenario == "idle" {
                    eprintln!("[spike] idle-span-end");
                }
                self.finish(scenario, Default::default(), span_cpu_ms)
            }
            Message::Quit => iced::exit(),
        }
    }

    fn log_geometry(&self) {
        eprintln!(
            "[spike] toolkit={TOOLKIT} viewport={}x{} scale={} maximized=? renderer={}",
            self.size.width, self.size.height, self.scale, self.renderer
        );
    }

    fn on_frame(&mut self) -> Task<Message> {
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(metrics::ms_since_process_start());
            self.content_ready_ms = self.first_frame_ms;
            if let Some(run) = &mut self.run {
                run.first_frame = Instant::now();
            }
        }
        let mut tasks = vec![self.drain_stream()];

        let Some(mut run) = self.run.take() else { return Task::batch(tasks) };
        if run.first_frame.elapsed().as_secs_f32() < self.args.settle {
            self.run = Some(run);
            return Task::batch(tasks);
        }
        let started = match run.measuring_since {
            Some(started) => started,
            None => {
                run.recorder.reset();
                if matches!(run.bench, Bench::Stream | Bench::ScrollStream) {
                    tasks.push(self.start_stream(run.bench == Bench::Stream));
                }
                *run.measuring_since.insert(Instant::now())
            }
        };
        run.recorder.frame();
        let elapsed = started.elapsed().as_secs_f32();
        match run.bench {
            Bench::Scroll | Bench::ScrollStream => {
                let y = script::scroll_offset(elapsed, self.max_scroll());
                self.scroll_y = y;
                self.parse_visible();
                tasks.push(operation::scroll_to(CHAT, scrollable::AbsoluteOffset { x: 0.0, y }));
            }
            Bench::Canvas => self.canvas.view = script::canvas_view(elapsed),
            _ => {}
        }
        let length = match run.bench {
            Bench::Frames => self.args.exit_after.unwrap_or(script::BENCH_SECONDS),
            _ => script::BENCH_SECONDS,
        };
        if elapsed >= length {
            tasks.push(self.finish(run.bench.name(), run.recorder.stats(), 0));
        } else {
            self.run = Some(run);
        }
        Task::batch(tasks)
    }

    fn finish(&mut self, scenario: &str, frames: metrics::FrameStats, span_cpu_ms: u64) -> Task<Message> {
        let report = Report {
            toolkit: TOOLKIT.into(),
            scenario: scenario.into(),
            messages: self.args.messages,
            scale_factor: self.scale as f64,
            window_logical: (self.size.width as f64, self.size.height as f64),
            renderer: self.renderer.clone(),
            first_frame_ms: self.first_frame_ms.unwrap_or_default(),
            content_ready_ms: self.content_ready_ms.unwrap_or_default(),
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
        iced::exit()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![window::resize_events().map(|(id, size)| Message::Resized(id, size))];
        // Frames are requested only while something moves: the first frame,
        // a benchmark, or a stream in progress. At rest nothing redraws.
        if self.first_frame_ms.is_none() || self.run.is_some() || self.stream.is_some() {
            subscriptions.push(window::frames().map(|_| Message::Frame));
        }
        if let Some(terminal) = &self.terminal {
            subscriptions.push(terminal.subscription().map(Message::Terminal));
        }
        Subscription::batch(subscriptions)
    }

    // ---- views ------------------------------------------------------------

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if self.overlay.is_some_and(|(overlay, _)| overlay == id) {
            return self.overlay_window();
        }
        let nav = column(SCREENS.map(|(screen, label)| {
            button(text(label).size(14).width(Fill).center())
                .width(Fill)
                .style(if self.screen == screen { button::primary } else { button::text })
                .on_press(Message::Show(screen))
                .into()
        }))
        .spacing(4)
        .padding(8)
        .width(128);

        let body: Element<'_, Message> = match self.screen {
            Screen::Chat => self.chat(),
            Screen::Markdown => scrollable(
                container(markdown::view(self.sample.items(), &self.theme).map(Message::Link)).padding(24),
            )
            .width(Fill)
            .height(Fill)
            .into(),
            Screen::Term => match &self.terminal {
                Some(terminal) => container(iced_term::TerminalView::show(terminal).map(Message::Terminal))
                    .width(Fill)
                    .height(Fill)
                    .into(),
                None => text("终端启动失败").into(),
            },
            Screen::Code => self.code_view(),
            Screen::Canvas => self.canvas.view().map(Message::Canvas),
            Screen::Overlay => column![
                text("浮层窗口：透明、置顶、可选鼠标穿透。iced 没有 layer-shell，用的是普通顶层窗口。"),
                row![
                    button("打开浮层（鼠标穿透）").on_press(Message::OpenOverlay(Some(true))),
                    button("打开浮层（可点击）").on_press(Message::OpenOverlay(Some(false))),
                    button("关闭浮层").on_press(Message::OpenOverlay(None)),
                ]
                .spacing(8),
                text(if self.overlay.is_some() { "浮层已打开。" } else { "浮层未打开。" }),
            ]
            .spacing(12)
            .padding(24)
            .into(),
        };
        row![nav, container(body).width(Fill).height(Fill)].into()
    }

    fn chat(&self) -> Element<'_, Message> {
        let visible = self.visible();
        let top = self.tops.get(visible.start).copied().unwrap_or(0.0);
        let bottom = self.total_height() - self.tops.get(visible.end).copied().unwrap_or(0.0);
        let mut list = column![space().height(top)];
        for index in visible {
            list = list.push(self.row(index));
        }
        list = list.push(space().height(bottom));

        let composer = text_editor(&self.composer)
            .placeholder("发送消息…（Enter 换行，点「发送」提交）")
            .id(COMPOSER)
            .on_action(Message::Compose)
            .height(96)
            .padding(10);
        let mut footer = column![].spacing(8).padding(12);
        if let Some(note) = &self.paste_note {
            footer = footer.push(text(note).size(12));
        }
        footer = footer.push(composer).push(iced::widget::right(
            button("发送").on_press(Message::Send),
        ));

        column![
            scrollable(list).id(CHAT).on_scroll(Message::Scrolled).width(Fill).height(Fill),
            footer,
        ]
        .into()
    }

    fn row(&self, index: usize) -> Element<'_, Message> {
        let row = &self.rows[index];
        let body: Element<'_, Message> = match &row.content {
            Some(content) => markdown::view(content.items(), &self.theme).map(Message::Link),
            None => text(&row.source).into(),
        };
        let (label, tinted) = match row.role {
            Role::User => ("你", true),
            Role::Assistant => ("Agent", false),
        };
        let bubble = container(column![text(label).size(11), body].spacing(4))
            .padding(12)
            .width(Fill)
            .style(move |theme: &Theme| {
                if tinted { container::rounded_box(theme) } else { container::transparent(theme) }
            });
        sensor(container(bubble).padding([8, 16]))
            .key(index)
            .on_show(move |size| Message::Measured(index, size.height))
            .on_resize(move |size| Message::Measured(index, size.height))
            .into()
    }

    fn code_view(&self) -> Element<'_, Message> {
        let Some((file, patch)) = &self.code else { return text("").into() };
        let pane = |title: &'static str, content, syntax: &'static str, diff: bool| {
            column![
                container(text(title).size(12)).padding([4, 12]),
                text_editor(content)
                    .on_action(move |action| Message::Code(diff, action))
                    .font(Font::MONOSPACE)
                    .size(13)
                    .height(Fill)
                    .highlight(syntax, highlighter::Theme::InspiredGitHub),
            ]
            .width(Fill)
        };
        row![
            pane("src/handlers.rs（5000 行，可编辑）", file, "rs", false),
            pane("unified diff", patch, "diff", true),
        ]
        .spacing(1)
        .into()
    }

    fn overlay_window(&self) -> Element<'_, Message> {
        let click_through = self.overlay.is_some_and(|(_, through)| through);
        let pet = container(
            column![text("桌宠 🐱"), text(if click_through { "鼠标穿透" } else { "可点击" }).size(12)]
                .align_x(iced::Center),
        )
        .center(160)
        .style(|_| container::Style {
            background: Some(Color::from_rgba(0.2, 0.55, 0.95, 0.85).into()),
            text_color: Some(Color::WHITE),
            border: iced::border::rounded(80).color(Color::WHITE).width(2),
            ..Default::default()
        });
        container(iced::widget::mouse_area(pet).on_press(Message::OverlayClicked)).center(Fill).into()
    }
}

fn after(delay: Duration, message: Message) -> Task<Message> {
    Task::perform(tokio::time::sleep(delay), move |_| message.clone())
}

fn main() -> iced::Result {
    let args = cli::parse();
    iced::daemon(move || App::new(args.clone()), App::update, App::view)
        .subscription(App::subscription)
        .title(|_: &App, _| "codeg spike · iced".to_string())
        .theme(|app: &App, _| app.theme.clone())
        .style(|app: &App, theme| {
            // Transparent clear colour, so the overlay window can be see-through;
            // the main window paints its own background.
            let _ = app;
            iced::theme::Style {
                background_color: Color::TRANSPARENT,
                text_color: theme.palette().text,
            }
        })
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No display needed: `iced_test` lays the view out and dispatches input
    /// to it in memory.
    #[test]
    fn typing_and_sending_adds_a_message() {
        let (mut app, _) = App::new(cli::Args { messages: 20, ..Default::default() });
        let before = app.rows.len();
        let window = window::Id::unique();

        let mut ui = iced_test::simulator(app.view(window));
        ui.click(iced::widget::Id::new(COMPOSER)).expect("the composer is on screen");
        ui.typewrite("你好 hello");
        let messages: Vec<Message> = ui.into_messages().collect();
        for message in messages {
            let _ = app.update(message);
        }
        assert_eq!(app.composer.text().trim(), "你好 hello");

        let mut ui = iced_test::simulator(app.view(window));
        ui.click("发送").expect("the send button is on screen");
        let messages: Vec<Message> = ui.into_messages().collect();
        for message in messages {
            let _ = app.update(message);
        }
        // The user's message and the assistant row the reply streams into.
        assert_eq!(app.rows.len(), before + 2);
        assert_eq!(app.rows[before].source, "你好 hello");
    }
}
