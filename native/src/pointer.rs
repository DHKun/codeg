//! A drag of the mouse, made inside the window.
//!
//! Nothing on this machine can move the real pointer from a script, and
//! selecting text has no button to press instead. So the smoke test has the
//! window send itself the events a hand would send: a press, the moves, a
//! release. They go through the same hit testing as real ones.

use std::time::Duration;

use gpui_kit::{point, AnyWindowHandle, AsyncApp, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point};

/// Press the left button at `from`, move to `to`, and let go.
///
/// One event to a frame, as a hand sends them: what a press starts is only
/// listening for the moves once it has been drawn. `false` when the window
/// went away meanwhile.
pub async fn drag(window: AnyWindowHandle, from: Point<Pixels>, to: Point<Pixels>, cx: &mut AsyncApp) -> bool {
    let modifiers = Modifiers::default();
    let moved = move |position, pressed_button| MouseMoveEvent { position, pressed_button, modifiers }.to_platform_input();
    let mut events = vec![
        moved(from, None),
        MouseDownEvent { button: MouseButton::Left, position: from, modifiers, click_count: 1, first_mouse: false }.to_platform_input(),
    ];
    events.extend((1..=8).map(|step| {
        let part = step as f32 / 8.;
        moved(point(from.x + (to.x - from.x) * part, from.y + (to.y - from.y) * part), Some(MouseButton::Left))
    }));
    events.push(MouseUpEvent { button: MouseButton::Left, position: to, modifiers, click_count: 1 }.to_platform_input());
    for event in events {
        let sent = window.update(cx, |_, window, cx| {
            window.dispatch_event(event, cx);
            window.refresh();
        });
        if sent.is_err() {
            return false;
        }
        cx.background_executor().timer(Duration::from_millis(40)).await;
    }
    true
}
