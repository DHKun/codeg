//! Toolkit prototype: gpui, through gpui-kit 0.7.1.
//!
//! The same five screens and scripted benchmarks as the iced and egui
//! prototypes; see `spikes/README.md` and `spike_common::cli`.

mod canvas;
mod chat;
mod code;
mod overlay;
mod terminal;

use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _};
use gpui_kit::*;
use spike_common::cli::{self, Bench, Screen};
use spike_common::metrics::{self, FrameRecorder, Report};
use spike_common::{corpus, script};

const TOOLKIT: &str = "gpui";
/// How long the idle benchmark watches for.
const IDLE_SECONDS: u64 = 60;

const SCREENS: [(Screen, &str); 6] = [
    (Screen::Chat, "对话"),
    (Screen::Markdown, "Markdown"),
    (Screen::Term, "终端"),
    (Screen::Code, "代码与 diff"),
    (Screen::Canvas, "画布"),
    (Screen::Overlay, "浮层"),
];

/// A scripted benchmark in progress.
struct Run {
    bench: Bench,
    first_frame: Instant,
    measuring_since: Option<Instant>,
    recorder: FrameRecorder,
    last_scroll: Option<f32>,
}

struct Shell {
    args: cli::Args,
    screen: Screen,
    chat: Entity<chat::ChatView>,
    terminal: Option<Entity<terminal::TerminalView>>,
    code: Option<Entity<code::CodeView>>,
    canvas: Option<Entity<canvas::CanvasView>>,
    overlay: Option<AnyWindowHandle>,
    run: Option<Run>,
    first_frame_ms: Option<f64>,
    /// Viewport size and scale as last logged, so changes are reported once.
    logged: Option<(Size<Pixels>, f32, bool)>,
}

impl Shell {
    fn new(args: cli::Args, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let messages = args.messages;
        let chat = cx.new(|cx| chat::ChatView::new(messages, window, cx));
        let mut shell = Self {
            screen: args.screen,
            run: None,
            chat,
            terminal: None,
            code: None,
            canvas: None,
            overlay: None,
            first_frame_ms: None,
            logged: None,
            args,
        };
        shell.show(shell.screen, window, cx);
        shell.schedule(window, cx);
        if shell.screen == Screen::Chat && !shell.args.no_focus {
            shell.chat.update(cx, |chat, cx| chat.focus_composer(window, cx));
        }
        if let Some(click_through) = shell.args.overlay {
            shell.overlay = overlay::open(click_through, cx);
        }
        if shell.args.paste {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(1500)).await;
                let _ = this.update(cx, |this, cx| match cx.read_from_clipboard() {
                    Some(item) => {
                        this.chat.update(cx, |chat, cx| chat.take_clipboard_images(&item, cx));
                    }
                    None => eprintln!("[spike] pasted-image clipboard-empty"),
                });
            })
            .detach();
        }
        shell
    }

    /// Screens other than the conversation are built the first time they are
    /// shown, so they cost nothing in the startup and idle measurements.
    fn show(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = screen;
        match screen {
            Screen::Term if self.terminal.is_none() => {
                let command = self.args.term_cmd.clone();
                let keys = self.args.term_keys.clone();
                self.terminal =
                    Some(cx.new(|cx| terminal::TerminalView::new(command, keys, window, cx)));
            }
            Screen::Code if self.code.is_none() => {
                self.code = Some(cx.new(|cx| code::CodeView::new(window, cx)));
            }
            Screen::Canvas if self.canvas.is_none() => {
                self.canvas = Some(cx.new(|cx| canvas::CanvasView::new(cx)));
            }
            _ => {}
        }
        if let (Screen::Term, Some(terminal)) = (screen, &self.terminal) {
            let focus = terminal.read(cx).focus_handle();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// The benchmarks that only wait (startup, idle) and `--exit-after` run
    /// off timers; the scripted ones are driven frame by frame in `on_frame`.
    fn schedule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settle = Duration::from_secs_f32(self.args.settle);
        match self.args.bench {
            Some(Bench::Startup) => {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(1500)).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.finish("startup", Default::default(), 0, window, cx);
                    });
                })
                .detach();
            }
            Some(Bench::Idle) => {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(settle.max(Duration::from_secs(3))).await;
                    let before = metrics::cpu_time();
                    eprintln!("[spike] idle-span-begin");
                    cx.background_executor().timer(Duration::from_secs(IDLE_SECONDS)).await;
                    eprintln!("[spike] idle-span-end");
                    let used = (metrics::cpu_time() - before).as_millis() as u64;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.finish("idle", Default::default(), used, window, cx);
                    });
                })
                .detach();
            }
            Some(bench) => {
                self.run = Some(Run {
                    bench,
                    first_frame: Instant::now(),
                    measuring_since: None,
                    recorder: FrameRecorder::default(),
                    last_scroll: None,
                });
            }
            None => {
                if let Some(seconds) = self.args.exit_after {
                    cx.spawn(async move |_, cx| {
                        cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                        let _ = cx.update(|cx| cx.quit());
                    })
                    .detach();
                }
            }
        }
    }

    fn on_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.first_frame_ms.is_none() {
            self.first_frame_ms = Some(metrics::ms_since_process_start());
            if let Some(run) = &mut self.run {
                run.first_frame = Instant::now();
            }
        }
        let now = (window.viewport_size(), window.scale_factor(), window.is_maximized());
        if self.logged != Some(now) {
            self.logged = Some(now);
            eprintln!(
                "[spike] toolkit={TOOLKIT} viewport={}x{} scale={} maximized={} renderer={}",
                f32::from(now.0.width),
                f32::from(now.0.height),
                now.1,
                now.2,
                renderer(window),
            );
        }

        let Some(mut run) = self.run.take() else { return };
        window.request_animation_frame();
        if run.first_frame.elapsed().as_secs_f32() < self.args.settle {
            self.run = Some(run);
            return;
        }
        let started = *run.measuring_since.get_or_insert_with(|| {
            run.recorder.reset();
            if matches!(run.bench, Bench::Stream | Bench::ScrollStream) {
                let follow = run.bench == Bench::Stream;
                self.chat.update(cx, |chat, cx| chat.start_stream(follow, cx));
            }
            Instant::now()
        });
        run.recorder.frame();
        let elapsed = started.elapsed().as_secs_f32();
        match run.bench {
            Bench::Scroll | Bench::ScrollStream => {
                let target = script::scroll_offset(elapsed, 1_000_000.0);
                if let Some(previous) = run.last_scroll {
                    self.chat.update(cx, |chat, cx| chat.scroll_by(target - previous, cx));
                }
                run.last_scroll = Some(target);
            }
            Bench::Canvas => {
                if let Some(canvas) = &self.canvas {
                    canvas.update(cx, |canvas, cx| canvas.set_view(script::canvas_view(elapsed), cx));
                }
            }
            _ => {}
        }
        let length = match run.bench {
            Bench::Frames => self.args.exit_after.unwrap_or(script::BENCH_SECONDS),
            _ => script::BENCH_SECONDS,
        };
        if elapsed >= length {
            self.finish(run.bench.name(), run.recorder.stats(), 0, window, cx);
        } else {
            self.run = Some(run);
        }
    }

    fn finish(
        &mut self,
        scenario: &str,
        frames: metrics::FrameStats,
        span_cpu_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = window.viewport_size();
        let report = Report {
            toolkit: TOOLKIT.into(),
            scenario: scenario.into(),
            messages: self.args.messages,
            scale_factor: window.scale_factor() as f64,
            window_logical: (f32::from(viewport.width) as f64, f32::from(viewport.height) as f64),
            renderer: renderer(window),
            first_frame_ms: self.first_frame_ms.unwrap_or_default(),
            content_ready_ms: self.chat.read(cx).content_ready_ms().unwrap_or_default(),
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
        cx.quit();
    }

    fn overlay_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let open = |click_through: bool| {
            cx.listener(move |this: &mut Self, _, _, cx| {
                this.close_overlay(cx);
                this.overlay = overlay::open(click_through, cx);
                cx.notify();
            })
        };
        v_flex()
            .p_6()
            .gap_3()
            .child("浮层窗口：透明、置顶、可选鼠标穿透（Wayland layer-shell）")
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("overlay-through").primary().label("打开浮层（鼠标穿透）").on_click(open(true)))
                    .child(Button::new("overlay-solid").label("打开浮层（可点击）").on_click(open(false)))
                    .child(Button::new("overlay-close").label("关闭浮层").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.close_overlay(cx);
                            cx.notify();
                        },
                    ))),
            )
            .child(if self.overlay.is_some() {
                "浮层已打开，在屏幕右下角。穿透模式下点它应该点到它下面的窗口。"
            } else {
                "浮层未打开。"
            })
            .into_any_element()
    }

    fn close_overlay(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.overlay.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
}

fn renderer(window: &Window) -> String {
    match window.gpu_specs() {
        Some(specs) => format!(
            "{} / {} {}{}",
            specs.device_name,
            specs.driver_name,
            specs.driver_info,
            if specs.is_software_emulated { " (software)" } else { "" }
        ),
        None => "unknown".into(),
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.on_frame(window, cx);

        let nav = v_flex()
            .w(px(128.))
            .h_full()
            .flex_none()
            .gap_1()
            .p_2()
            .border_r_1()
            .border_color(cx.theme().border)
            .children(SCREENS.map(|(screen, label)| {
                Button::new(label)
                    .label(label)
                    .ghost()
                    .selected(self.screen == screen)
                    .on_click(cx.listener(move |this, _, window, cx| this.show(screen, window, cx)))
            }));

        let body = match self.screen {
            Screen::Chat => self.chat.clone().into_any_element(),
            Screen::Markdown => div()
                .id("markdown-sample")
                .size_full()
                .overflow_y_scroll()
                .p_6()
                .child(TextView::markdown("sample-doc", corpus::SAMPLE_DOC))
                .into_any_element(),
            Screen::Term => self.terminal.clone().map(IntoElement::into_any_element).unwrap_or_else(|| div().into_any_element()),
            Screen::Code => self.code.clone().map(IntoElement::into_any_element).unwrap_or_else(|| div().into_any_element()),
            Screen::Canvas => self.canvas.clone().map(IntoElement::into_any_element).unwrap_or_else(|| div().into_any_element()),
            Screen::Overlay => self.overlay_screen(cx),
        };

        h_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(nav)
            .child(div().flex_1().h_full().overflow_hidden().child(body))
    }
}

fn main() {
    let args = cli::parse();
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(800.)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("codeg spike · gpui".into()),
                ..Default::default()
            }),
            app_id: Some("codeg-spike-gpui".into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(args, window, cx)))
            .expect("open the main window");
        cx.activate(true);
    });
}
