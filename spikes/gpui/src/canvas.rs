//! The node canvas: 500 cards and their edges, panned and zoomed either by
//! the benchmark script or with the mouse (drag to pan, wheel to zoom).

use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use spike_common::corpus::{self, Node};
use spike_common::script::View;

pub struct CanvasView {
    nodes: Rc<Vec<Node>>,
    edges: Rc<Vec<(u32, u32)>>,
    view: View,
    drag_from: Option<Point<Pixels>>,
}

impl CanvasView {
    pub fn new(_: &mut Context<Self>) -> Self {
        let (nodes, edges) = corpus::canvas(500);
        Self {
            nodes: Rc::new(nodes),
            edges: Rc::new(edges),
            view: View { pan_x: 40.0, pan_y: 40.0, zoom: 0.6 },
            drag_from: None,
        }
    }

    pub fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        cx.notify();
    }
}

fn paint(
    nodes: &[Node],
    edges: &[(u32, u32)],
    view: View,
    bounds: Bounds<Pixels>,
    colors: (Hsla, Hsla, Hsla, Hsla),
    window: &mut Window,
    cx: &mut App,
) {
    let (card, border, text, edge_color) = colors;
    let to_screen = |x: f32, y: f32| {
        point(
            bounds.origin.x + px((x + view.pan_x) * view.zoom),
            bounds.origin.y + px((y + view.pan_y) * view.zoom),
        )
    };
    let rect = |node: &Node| {
        Bounds::new(to_screen(node.x, node.y), size(px(node.w * view.zoom), px(node.h * view.zoom)))
    };

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        for (from, to) in edges {
            let (a, b) = (rect(&nodes[*from as usize]), rect(&nodes[*to as usize]));
            if !a.intersects(&bounds) && !b.intersects(&bounds) {
                continue;
            }
            let (start, end) = (a.center(), b.center());
            let bend = px(60.0 * view.zoom);
            let mut path = PathBuilder::stroke(px((1.5 * view.zoom).max(0.75)));
            path.move_to(start);
            path.cubic_bezier_to(end, point(start.x + bend, start.y), point(end.x - bend, end.y));
            if let Ok(path) = path.build() {
                window.paint_path(path, edge_color);
            }
        }

        let font_size = px(13.0 * view.zoom);
        for node in nodes {
            let screen = rect(node);
            if !screen.intersects(&bounds) {
                continue;
            }
            window.paint_quad(quad(
                screen,
                px(8.0 * view.zoom),
                card,
                px(1.),
                border,
                BorderStyle::Solid,
            ));
            // Below this the title is a smudge; a real canvas would switch to
            // a simplified card here too.
            if view.zoom < 0.3 {
                continue;
            }
            let run = TextRun {
                len: node.title.len(),
                font: window.text_style().font(),
                color: text,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(node.title.clone().into(), font_size, &[run], None);
            let origin = point(screen.origin.x + px(10.0 * view.zoom), screen.origin.y + px(8.0 * view.zoom));
            let _ = line.paint(origin, font_size * 1.4, TextAlign::Left, None, window, cx);
        }
    });
}

impl Render for CanvasView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let nodes = Rc::clone(&self.nodes);
        let edges = Rc::clone(&self.edges);
        let view = self.view;
        let theme = cx.theme();
        let colors = (theme.secondary, theme.border, theme.foreground, theme.muted_foreground);

        div()
            .id("canvas")
            .size_full()
            .bg(theme.background)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, _| this.drag_from = Some(event.position)),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.drag_from = None))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(from) = this.drag_from {
                    let delta = event.position - from;
                    this.view.pan_x += f32::from(delta.x) / this.view.zoom;
                    this.view.pan_y += f32::from(delta.y) / this.view.zoom;
                    this.drag_from = Some(event.position);
                    cx.notify();
                }
            }))
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                let lines = f32::from(event.delta.pixel_delta(window.line_height()).y);
                this.view.zoom = (this.view.zoom * (1.0 + lines * 0.002)).clamp(0.1, 3.0);
                cx.notify();
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| paint(&nodes, &edges, view, bounds, colors, window, cx),
                )
                .size_full(),
            )
    }
}
