//! The icon in the desktop's tray: what is left of the application on the
//! screen when its window has been closed and it goes on running.
//!
//! The tray is the desktop's (KDE's and others' StatusNotifierItem, over
//! the session bus); this registers one item with it, with a menu of two
//! lines. A click on the icon, or the first line, asks for the window; the
//! second asks for the application to end. What is asked goes out on a
//! channel, for whoever runs the application to act on.
//!
//! A desktop with no tray is told apart when the item is registered: the
//! registering fails, and closing the window then ends the application as
//! it does without any of this.

/// What was asked for at the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// The window: brought forward, or opened when there is none.
    Window,
    Quit,
}

/// What closing the last window does: whether the application stays, in
/// the tray. It stays only when that was asked for in the settings and
/// there is a tray to come back from; anything else ends it, so that a
/// closed window never leaves a process nobody can reach.
pub fn stays(asked_to_stay: bool, tray_is_up: bool) -> bool {
    asked_to_stay && tray_is_up
}

struct Item {
    asked: smol::channel::Sender<Asked>,
    /// The words of the menu's two lines.
    open: String,
    quit: String,
    pixmap: Vec<ksni::Icon>,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "codeg-native".into()
    }

    fn title(&self) -> String {
        "Codeg".into()
    }

    /// By name where the icon is installed (`install.sh` puts it in the
    /// user's icon theme); otherwise by the picture below.
    fn icon_name(&self) -> String {
        if self.pixmap.is_empty() {
            "codeg-native".into()
        } else {
            String::new()
        }
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.pixmap.clone()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.asked.try_send(Asked::Window);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: self.open.clone(),
                activate: Box::new(|item: &mut Self| {
                    let _ = item.asked.try_send(Asked::Window);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: self.quit.clone(),
                activate: Box::new(|item: &mut Self| {
                    let _ = item.asked.try_send(Asked::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// The application's icon as the tray takes one: a square of pixels, each
/// alpha, red, green, blue. Empty when the icon is installed in the user's
/// icon theme, where the tray finds it by name at whatever size it likes.
fn pixmap() -> Vec<ksni::Icon> {
    let installed = dirs::data_dir().is_some_and(|data| data.join("icons/hicolor/64x64/apps/codeg-native.png").is_file());
    if installed {
        return Vec::new();
    }
    let bundled: &[u8] = include_bytes!("../../src-tauri/icons/64x64.png");
    let Ok(decoded) = image::load_from_memory_with_format(bundled, image::ImageFormat::Png) else { return Vec::new() };
    let rgba = decoded.to_rgba8();
    let (width, height) = (rgba.width() as i32, rgba.height() as i32);
    let data = rgba.pixels().flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]]).collect();
    vec![ksni::Icon { width, height, data }]
}

/// The item in the tray, for as long as this is held.
pub struct Tray {
    handle: ksni::Handle<Item>,
    runtime: tokio::runtime::Handle,
}

impl Tray {
    /// Put the item in the tray. `open` and `quit` are the words of its
    /// menu. Fails where the desktop has no tray to put it in.
    pub async fn start(open: String, quit: String, asked: smol::channel::Sender<Asked>, runtime: tokio::runtime::Handle) -> Result<Tray, String> {
        use ksni::TrayMethods as _;
        let item = Item { asked, open, quit, pixmap: pixmap() };
        let spawned = runtime.spawn(async move { item.spawn().await });
        match spawned.await {
            Ok(Ok(handle)) => Ok(Tray { handle, runtime }),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(error.to_string()),
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // Taken out of the tray; nobody waits for that to be done.
        let gone = self.handle.shutdown();
        self.runtime.spawn(async move {
            gone.await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::stays;

    #[test]
    fn the_application_stays_only_where_it_can_be_come_back_to() {
        assert!(stays(true, true));
        assert!(!stays(true, false), "asked to stay, but no tray: it would be out of reach");
        assert!(!stays(false, true), "not asked to: closing the window ends it");
        assert!(!stays(false, false));
    }
}
