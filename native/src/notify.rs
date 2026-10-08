//! Telling the user, through the desktop's notifications, that an agent
//! has finished or waits on them, when they are not looking at it.
//!
//! Sent over the session bus to the desktop's notification service
//! (`org.freedesktop.Notifications`), which here is Plasma's. A click on
//! one comes back as the conversation it was about.

/// Why a conversation wants the user's eye.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Its turn is over.
    Done,
    /// It waits on the user: a permission, a question.
    Waits,
}

/// One notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The conversation it is about, to go to when it is clicked. `None`
    /// for one that is about nothing in particular (the test notification).
    pub conversation: Option<i32>,
    pub title: String,
    pub body: String,
}

/// Whether the user is told. Not when they are looking at it: the window
/// has the keyboard and the conversation is the one on screen.
pub fn due(enabled: bool, window_active: bool, on_screen: bool) -> bool {
    enabled && !(window_active && on_screen)
}

/// Show `notice`. A click on it sends its conversation down `clicked`.
///
/// On a thread of its own: showing waits on the bus, and hearing of the
/// click means waiting for as long as the notification lives. Returns at
/// once; failures (no notification service on the bus) are logged and
/// otherwise nothing.
pub fn send(notice: Notice, clicked: smol::channel::Sender<i32>) {
    let spawned = std::thread::Builder::new().name("notification".into()).spawn(move || {
        let shown = notify_rust::Notification::new()
            .appname("Codeg")
            .summary(&notice.title)
            .body(&notice.body)
            .icon("codeg")
            .action("default", "default")
            .show();
        match shown {
            Ok(handle) => handle.wait_for_action(|action| {
                if let ("default", Some(conversation)) = (action, notice.conversation) {
                    let _ = clicked.send_blocking(conversation);
                }
            }),
            Err(error) => tracing::warn!("[native] no notification: {error}"),
        }
    });
    if let Err(error) = spawned {
        tracing::warn!("[native] no notification: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::due;

    #[test]
    fn the_user_is_told_unless_they_are_looking_at_it() {
        assert!(!due(true, true, true), "looking at it");
        assert!(due(true, true, false), "another tab, or the settings, is on screen");
        assert!(due(true, false, true), "the window does not have the keyboard");
        assert!(due(true, false, false));
        assert!(!due(false, false, false), "switched off");
    }
}
