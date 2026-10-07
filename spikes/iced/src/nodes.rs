//! The node canvas: 500 cards and their edges on an `iced::widget::canvas`,
//! panned and zoomed by the benchmark script or with the mouse.

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Element, Fill, Point, Rectangle, Renderer, Size, Theme};
use spike_common::corpus::{self, Node};
use spike_common::script::View;

#[derive(Debug, Clone)]
pub enum Event {
    Pan(f32, f32),
    Zoom(f32),
}

pub struct Canvas {
    nodes: Vec<Node>,
    edges: Vec<(u32, u32)>,
    pub view: View,
}

impl Canvas {
    pub fn new() -> Self {
        let (nodes, edges) = corpus::canvas(500);
        Self { nodes, edges, view: View { pan_x: 40.0, pan_y: 40.0, zoom: 0.6 } }
    }

    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Pan(dx, dy) => {
                self.view.pan_x += dx / self.view.zoom;
                self.view.pan_y += dy / self.view.zoom;
            }
            Event::Zoom(lines) => self.view.zoom = (self.view.zoom * (1.0 + lines * 0.1)).clamp(0.1, 3.0),
        }
    }

    pub fn view(&self) -> Element<'_, Event> {
        canvas::Canvas::new(self).width(Fill).height(Fill).into()
    }
}

#[derive(Default)]
pub struct Drag(Option<Point>);

impl canvas::Program<Event> for Canvas {
    type State = Drag;

    fn update(
        &self,
        drag: &mut Drag,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Event>> {
        let position = cursor.position_in(bounds)?;
        match event {
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                drag.0 = Some(position);
                None
            }
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                drag.0 = None;
                None
            }
            iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let from = drag.0.replace(position)?;
                Some(canvas::Action::publish(Event::Pan(position.x - from.x, position.y - from.y)))
            }
            iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let lines = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 40.0,
                };
                Some(canvas::Action::publish(Event::Zoom(lines)))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _: &Drag,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let palette = theme.extended_palette();
        let view = self.view;
        let mut frame = Frame::new(renderer, bounds.size());
        let visible = Rectangle::new(Point::ORIGIN, bounds.size());
        let rect = |node: &Node| {
            Rectangle::new(
                Point::new((node.x + view.pan_x) * view.zoom, (node.y + view.pan_y) * view.zoom),
                Size::new(node.w * view.zoom, node.h * view.zoom),
            )
        };

        let stroke = Stroke::default()
            .with_width((1.5 * view.zoom).max(0.75))
            .with_color(palette.background.strong.color);
        for (from, to) in &self.edges {
            let (a, b) = (rect(&self.nodes[*from as usize]), rect(&self.nodes[*to as usize]));
            if !a.intersects(&visible) && !b.intersects(&visible) {
                continue;
            }
            let (start, end) = (a.center(), b.center());
            let bend = 60.0 * view.zoom;
            let path = Path::new(|builder| {
                builder.move_to(start);
                builder.bezier_curve_to(
                    Point::new(start.x + bend, start.y),
                    Point::new(end.x - bend, end.y),
                    end,
                );
            });
            frame.stroke(&path, stroke);
        }

        for node in &self.nodes {
            let screen = rect(node);
            if !screen.intersects(&visible) {
                continue;
            }
            let card = Path::rounded_rectangle(screen.position(), screen.size(), (8.0 * view.zoom).into());
            frame.fill(&card, palette.background.weak.color);
            frame.stroke(&card, Stroke::default().with_color(palette.background.strong.color));
            if view.zoom < 0.3 {
                continue;
            }
            frame.fill_text(Text {
                content: node.title.clone(),
                position: Point::new(screen.x + 10.0 * view.zoom, screen.y + 8.0 * view.zoom),
                color: Color::from(palette.background.base.text),
                size: (13.0 * view.zoom).into(),
                shaping: iced::widget::text::Shaping::Advanced,
                ..Text::default()
            });
        }
        vec![frame.into_geometry()]
    }
}
