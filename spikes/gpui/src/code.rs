//! The code screen: gpui-component's editor on a 5000-line file, next to the
//! same component showing a unified diff. The kit has no side-by-side diff
//! view; that part would have to be built on top of the editor.

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::*;
use spike_common::corpus;

pub struct CodeView {
    file: Entity<EditorState>,
    diff: Entity<EditorState>,
}

impl CodeView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = |language: &'static str, text: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .soft_wrap(false);
                state.set_value(text, window, cx);
                state
            })
        };
        Self {
            file: editor("rust", corpus::code_file(5_000), window, cx),
            diff: editor("diff", corpus::unified_diff(), window, cx),
        }
    }
}

impl Render for CodeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = |title: &'static str, state: &Entity<EditorState>| {
            v_flex()
                .flex_1()
                .h_full()
                .min_w_0()
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(title),
                )
                .child(div().flex_1().min_h_0().child(Editor::new(state).h_full()))
        };
        h_flex()
            .size_full()
            .child(pane("src/handlers.rs（5000 行，可编辑）", &self.file))
            .child(div().w(px(1.)).h_full().bg(cx.theme().border))
            .child(pane("unified diff", &self.diff))
    }
}
