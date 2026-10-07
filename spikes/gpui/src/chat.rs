//! The conversation screen: a virtual list of Markdown messages, a streamed
//! reply appended to the last one, and a multi-line composer.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use spike_common::corpus::{self, Role};
use spike_common::metrics;
use spike_common::stream::{self, StreamEvent, StreamHandle};

/// Characters per second of the simulated reply.
const STREAM_RATE: u32 = 400;
/// Streamed chunks are applied at most this often, whatever rate they arrive at.
const FLUSH_INTERVAL: Duration = Duration::from_millis(8);

struct Row {
    role: Role,
    markdown: SharedString,
    /// Set for a message that is being streamed into: its text lives in the
    /// state so appends re-parse incrementally.
    live: Option<Entity<TextViewState>>,
}

pub struct ChatView {
    rows: Vec<Row>,
    list: ListState,
    composer: Entity<TextareaState>,
    pasted_images: Vec<Arc<Image>>,
    paste_note: Option<SharedString>,
    chunks: smol::channel::Sender<StreamEvent>,
    stream: Option<StreamHandle>,
    content_ready_ms: Option<f64>,
    _pump: Task<()>,
}

impl ChatView {
    pub fn new(count: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rows: Vec<Row> = corpus::messages(count)
            .into_iter()
            .map(|message| Row {
                role: message.role,
                markdown: message.markdown.into(),
                live: None,
            })
            .collect();
        // Bottom-aligned: the list opens on the newest message, as a chat does.
        let list = ListState::new(rows.len(), ListAlignment::Bottom, px(600.));
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("发送消息…（Enter 换行，点「发送」提交）")
        });

        // Chunks arrive from the simulator's tokio thread far faster than
        // frames; drain whatever has accumulated, apply it once, then hold
        // off for a moment so a burst costs one re-parse rather than many.
        let (chunks, incoming) = smol::channel::unbounded::<StreamEvent>();
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(first) = incoming.recv().await {
                let mut text = String::new();
                let mut done = false;
                let mut absorb = |event| match event {
                    StreamEvent::Chunk(chunk) => text.push_str(&chunk),
                    StreamEvent::Done => done = true,
                };
                absorb(first);
                while let Ok(event) = incoming.try_recv() {
                    absorb(event);
                }
                if this.update(cx, |this, cx| this.apply_stream(&text, done, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(FLUSH_INTERVAL).await;
            }
        });

        Self {
            rows,
            list,
            composer,
            pasted_images: Vec::new(),
            paste_note: None,
            chunks,
            stream: None,
            content_ready_ms: None,
            _pump: pump,
        }
    }

    /// Put the caret in the composer, which is where a chat window starts.
    pub fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Take the images on the clipboard, as pasting into the composer does.
    pub fn take_clipboard_images(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let images: Vec<Arc<Image>> = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(Arc::new(image.clone())),
                _ => None,
            })
            .collect();
        if images.is_empty() {
            eprintln!("[spike] pasted-image count=0");
            return false;
        }
        let bytes: usize = images.iter().map(|image| image.bytes.len()).sum();
        self.paste_note = Some(
            format!("已粘贴 {} 张图片，共 {} KB（{:?}）", images.len(), bytes / 1024, images[0].format).into(),
        );
        eprintln!("[spike] pasted-image count={} bytes={bytes}", images.len());
        self.pasted_images.extend(images);
        cx.notify();
        true
    }

    pub fn content_ready_ms(&self) -> Option<f64> {
        self.content_ready_ms
    }

    pub fn scroll_by(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.list.scroll_by(px(delta));
        cx.notify();
    }

    /// Append an assistant message and stream the sample reply into it.
    pub fn start_stream(&mut self, follow: bool, cx: &mut Context<Self>) {
        let live = cx.new(|cx| TextViewState::markdown("", cx));
        self.push_row(Row { role: Role::Assistant, markdown: SharedString::default(), live: Some(live) });
        if follow {
            self.list.set_follow_mode(FollowMode::Tail);
            self.list.scroll_to_end();
        }
        let chunks = self.chunks.clone();
        self.stream = Some(stream::spawn(corpus::stream_text(), STREAM_RATE, move |event| {
            let _ = chunks.try_send(event);
        }));
        cx.notify();
    }

    fn apply_stream(&mut self, text: &str, done: bool, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        if let Some(live) = self.rows.last().and_then(|row| row.live.clone()) {
            if !text.is_empty() {
                live.update(cx, |state, cx| state.push_str(text, cx));
                // The row grew; its cached height is stale.
                self.list.remeasure_items(last..last + 1);
            }
        }
        if done {
            self.stream = None;
        }
        cx.notify();
    }

    fn push_row(&mut self, row: Row) {
        let at = self.rows.len();
        self.rows.push(row);
        self.list.splice(at..at, 1);
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        if text.trim().is_empty() && self.pasted_images.is_empty() {
            return;
        }
        self.push_row(Row { role: Role::User, markdown: text.into(), live: None });
        self.composer.update(cx, |state, cx| state.set_value("", window, cx));
        self.pasted_images.clear();
        self.paste_note = None;
        self.start_stream(true, cx);
    }

    fn render_row(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.content_ready_ms.is_none() {
            self.content_ready_ms = Some(metrics::ms_since_process_start());
        }
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let body = match &row.live {
            Some(state) => TextView::new(state).into_any_element(),
            None => TextView::markdown(("message", index), row.markdown.clone()).into_any_element(),
        };
        let (label, tint) = match row.role {
            Role::User => ("你", cx.theme().accent),
            Role::Assistant => ("Agent", cx.theme().background),
        };
        div()
            .w_full()
            .px_4()
            .py_2()
            .child(
                v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .bg(tint)
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(label))
                    .child(body),
            )
            .into_any_element()
    }
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let composer = Textarea::new(&self.composer).h(px(96.)).on_paste(move |item, _, cx| {
            // Images are taken here; anything else falls through to the
            // default text paste.
            view.update(cx, |this, cx| this.take_clipboard_images(item, cx)).unwrap_or(false)
        });

        v_flex()
            .size_full()
            .child(
                list(self.list.clone(), cx.processor(Self::render_row))
                    .w_full()
                    .flex_1(),
            )
            .child(
                v_flex()
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(!self.pasted_images.is_empty(), |this| {
                        this.child(h_flex().gap_2().children(self.pasted_images.iter().map(|image| {
                            img(image.clone()).size(px(64.)).rounded_md()
                        })))
                    })
                    .children(self.paste_note.clone().map(|note| div().text_xs().child(note)))
                    .child(div().id("composer").test_support().child(composer))
                    .child(
                        h_flex().justify_end().child(
                            div().id("send-button").test_support().child(
                                Button::new("send")
                                    .primary()
                                    .label("发送")
                                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
                            ),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    // Named imports only: a glob of `gpui_kit` would bring in its `test`
    // macro and shadow the built-in `#[test]` the attribute expands to.
    use super::ChatView;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{px, size, AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions};

    /// No display needed: the window is headless and the clicks and text go
    /// through the same hit testing and input handling as real ones.
    #[gpui_kit::test]
    fn typing_and_sending_adds_a_message(cx: &mut TestAppContext) {
        let (window, chat) = cx.update(|cx| {
            gpui_kit::init(cx);
            let bounds = Bounds { origin: Point::default(), size: size(px(900.), px(700.)) };
            gpui_kit::open_window(
                WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
                cx,
                |window, cx| cx.new(|cx| ChatView::new(20, window, cx)),
            )
            .expect("open the test window")
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("composer", cx);
            window.input("你好 hello", cx);
            window.click("send-button", cx);
        })
        .expect("drive the window");
        chat.update(cx, |chat, _| {
            // The user's message and the assistant row the reply streams into.
            assert_eq!(chat.rows.len(), 22);
            assert_eq!(chat.rows[20].markdown.as_ref(), "你好 hello");
            assert!(chat.rows[21].live.is_some());
        });
    }
}
