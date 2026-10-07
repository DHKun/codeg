//! The overlay window: what the desktop pet and the computer-use indicator
//! need. A Wayland layer-shell surface on the overlay layer, transparent, and
//! optionally with an empty input region so clicks fall through it.

use gpui_kit::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui_kit::*;

struct Pet {
    click_through: bool,
    clicks: u32,
}

impl Render for Pet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("pet")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("pet-body")
                    .size(px(160.))
                    .rounded_full()
                    .bg(hsla(0.58, 0.8, 0.55, 0.85))
                    .border_2()
                    .border_color(hsla(0., 0., 1., 0.9))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .text_color(hsla(0., 0., 1., 1.))
                    .child("桌宠 🐱")
                    .child(if self.click_through {
                        "鼠标穿透".to_string()
                    } else {
                        format!("点了 {} 次", self.clicks)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clicks += 1;
                        eprintln!("[spike] overlay-click count={}", this.clicks);
                        cx.notify();
                    })),
            )
    }
}

/// Open the overlay in the bottom-right corner of the active output.
pub fn open(click_through: bool, cx: &mut App) -> Option<AnyWindowHandle> {
    let options = WindowOptions {
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            size(px(200.), px(200.)),
        ))),
        kind: WindowKind::LayerShell(LayerShellOptions {
            namespace: "codeg-spike-overlay".into(),
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM | Anchor::RIGHT,
            margin: Some((px(0.), px(48.), px(48.), px(0.))),
            keyboard_interactivity: KeyboardInteractivity::None,
            ..Default::default()
        }),
        window_background: WindowBackgroundAppearance::Transparent,
        focus: false,
        is_movable: false,
        is_resizable: false,
        ..Default::default()
    };
    let opened = cx.open_window(options, move |window, cx| {
        if click_through {
            // No input region at all: every pointer event goes to whatever
            // is underneath.
            window.set_input_region(Some(&[]));
        }
        cx.new(|_| Pet { click_through, clicks: 0 })
    });
    match opened {
        Ok(handle) => {
            eprintln!("[spike] overlay-opened layer-shell=true click_through={click_through}");
            Some(handle.into())
        }
        Err(error) => {
            eprintln!("[spike] overlay-failed {error}");
            None
        }
    }
}
