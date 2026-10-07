//! The scripted motions, as functions of elapsed time, so each prototype
//! scrolls and pans exactly the same way without anyone at the mouse.

/// Seconds a scripted benchmark runs for.
pub const BENCH_SECONDS: f32 = 10.0;
/// Seconds to let the window settle before measuring.
pub const SETTLE_SECONDS: f32 = 2.0;

/// Scroll position for the long-conversation benchmark: a triangle wave
/// through `travel` logical pixels, at a speed a fast wheel flick reaches.
///
/// `max_offset` is the list's scrollable extent; the wave starts at the
/// bottom (the newest message) and stays inside it.
pub fn scroll_offset(elapsed: f32, max_offset: f32) -> f32 {
    const SPEED: f32 = 4000.0; // logical px per second
    const LEG: f32 = 2.5; // seconds before reversing
    let travel = (SPEED * LEG).min(max_offset);
    let phase = (elapsed / LEG) % 2.0;
    let along = if phase < 1.0 { phase } else { 2.0 - phase };
    max_offset - along * travel
}

/// Pan and zoom for the canvas benchmark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

/// A slow orbit over the node grid while the zoom breathes between 0.35 and
/// 1.2, which sweeps between "most nodes visible" and "a handful visible".
pub fn canvas_view(elapsed: f32) -> View {
    let angle = elapsed * 0.9;
    View {
        pan_x: -3400.0 + angle.cos() * 2600.0,
        pan_y: -1600.0 + angle.sin() * 1300.0,
        zoom: 0.775 + (elapsed * 1.7).sin() * 0.425,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_script_stays_inside_the_list() {
        let max = 500_000.0;
        for step in 0..1000 {
            let offset = scroll_offset(step as f32 * 0.01, max);
            assert!((0.0..=max).contains(&offset));
        }
        assert_eq!(scroll_offset(0.0, max), max);
        // Short lists are covered end to end rather than overshot.
        assert!(scroll_offset(2.5, 300.0).abs() < 1.0);
    }

    #[test]
    fn the_canvas_zoom_stays_in_range() {
        for step in 0..1000 {
            let view = canvas_view(step as f32 * 0.01);
            assert!((0.34..=1.21).contains(&view.zoom));
        }
    }
}
