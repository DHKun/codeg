//! The main window's size, and whether it was maximised, from one run to
//! the next.
//!
//! Kept in a small file in the data directory rather than in the database:
//! the window opens before the database does. Where the window is on the
//! screen is not kept: a Wayland client cannot place itself, the compositor
//! does (KWin has its own setting to remember positions).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "native-window.json";
/// No smaller than the window may be made, and no larger than any screen.
const SMALLEST: (f32, f32) = (720.0, 480.0);
const LARGEST: (f32, f32) = (16000.0, 16000.0);
/// What the window opens at when nothing is kept.
pub const USUAL: (f32, f32) = (1280.0, 800.0);

/// The size of the window while not maximised, and whether it is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self { width: USUAL.0, height: USUAL.1, maximized: false }
    }
}

impl WindowState {
    /// What is kept, with a size that makes no sense put right.
    fn checked(self) -> WindowState {
        let fit = |value: f32, usual: f32, least: f32, most: f32| if value.is_finite() { value.clamp(least, most) } else { usual };
        WindowState {
            width: fit(self.width, USUAL.0, SMALLEST.0, LARGEST.0),
            height: fit(self.height, USUAL.1, SMALLEST.1, LARGEST.1),
            maximized: self.maximized,
        }
    }

    /// The state after the window was seen at `size`, maximised or not.
    /// While maximised the size kept is the one from before: what the
    /// window goes back to.
    pub fn seen(self, size: (f32, f32), maximized: bool) -> WindowState {
        match maximized {
            true => WindowState { maximized: true, ..self },
            false => WindowState { width: size.0, height: size.1, maximized: false }.checked(),
        }
    }
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

/// What was kept in `data_dir`. Nothing kept, or nothing readable, is the
/// usual window.
pub fn load(data_dir: &Path) -> WindowState {
    std::fs::read(file(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_slice::<WindowState>(&raw).ok())
        .map(WindowState::checked)
        .unwrap_or_default()
}

/// Keep `state` in `data_dir`. Written beside and renamed over, so a crash
/// in the middle leaves the old one.
pub fn save(data_dir: &Path, state: WindowState) -> std::io::Result<()> {
    let path = file(data_dir);
    let beside = path.with_extension("json.tmp");
    std::fs::write(&beside, serde_json::to_vec(&state).map_err(std::io::Error::other)?)?;
    std::fs::rename(beside, path)
}

#[cfg(test)]
mod tests {
    use super::{load, save, WindowState, USUAL};

    #[test]
    fn the_size_is_kept_and_what_makes_no_sense_is_put_right() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), WindowState::default(), "nothing kept yet");
        save(dir.path(), WindowState { width: 1600., height: 1000., maximized: true }).unwrap();
        assert_eq!(load(dir.path()), WindowState { width: 1600., height: 1000., maximized: true });

        std::fs::write(dir.path().join("native-window.json"), br#"{"width":10,"height":1e9,"maximized":false}"#).unwrap();
        assert_eq!(load(dir.path()), WindowState { width: 720., height: 16000., maximized: false });
        std::fs::write(dir.path().join("native-window.json"), b"not json").unwrap();
        assert_eq!(load(dir.path()), WindowState::default());
        assert_eq!((WindowState::default().width, WindowState::default().height), USUAL);
    }

    #[test]
    fn a_maximised_window_keeps_the_size_it_goes_back_to() {
        let state = WindowState::default().seen((1500., 900.), false);
        assert_eq!(state, WindowState { width: 1500., height: 900., maximized: false });
        // Maximised: the size on screen is the screen's, not the window's own.
        let maximised = state.seen((2048., 1080.), true);
        assert_eq!(maximised, WindowState { width: 1500., height: 900., maximized: true });
        assert_eq!(maximised.seen((1400., 800.), false), WindowState { width: 1400., height: 800., maximized: false });
    }
}
