//! Backing up the application's data into one file, and putting a backup
//! back in its place.
//!
//! Both are the core's (`commands::backup`). A backup is the database and
//! the application's own directories, packed into an archive, with the
//! sessions the agents keep for themselves if that is asked for, and
//! locked with a passphrase if one is given. Without one the archive holds
//! keys and tokens in the clear, which is said before it is made.
//!
//! Putting one back happens in two steps, because the database cannot be
//! changed under a program that has it open: here the archive is opened
//! (with its passphrase), looked at, checked and laid ready, and the next
//! time the application starts, before it opens anything, what was laid
//! ready takes the place of what is there. What is there is kept first, as
//! a snapshot that can be gone back to the same way. Until the restart
//! nothing has changed, and what was laid ready can be thrown away.
//!
//! The agents' sessions in a backup are either left in the archive or put
//! in a directory of their own beside the data, never over the agents' own
//! files: that last is not offered here.
//!
//! A passphrase is typed into a masked box and handed to the core; it is
//! kept nowhere and logged nowhere.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::forge::Failure;
use crate::i18n::Catalog;

/// What an archive says of itself once it has been opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    /// The name the opened archive is kept under until it is laid ready or
    /// let go. `None` while it still waits for its passphrase.
    pub source: Option<String>,
    pub encrypted: bool,
    pub needs_passphrase: bool,
    /// It can be put back by this version of the application.
    pub compatible: bool,
    pub created: Option<String>,
    pub version: Option<String>,
    /// It holds the agents' own sessions as well.
    pub with_sessions: bool,
}

/// What was there before something was put back, kept to go back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub id: String,
    pub created: Option<String>,
    pub bytes: u64,
    /// It can be gone back to (an older kind of snapshot can only be looked at).
    pub can_go_back: bool,
}

/// A size, as a person reads one.
pub fn size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// A file name for a backup made now.
pub fn file_name(now: chrono::DateTime<chrono::Local>) -> String {
    format!("codeg-{}.codegbak", now.format("%Y%m%d-%H%M"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Export,
    Restore,
}

pub struct BackupView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    tab: Tab,
    /// Where the backup is written.
    dest: Entity<InputState>,
    with_sessions: bool,
    passphrase: Entity<InputState>,
    again: Entity<InputState>,
    /// The archive that is put back, and the passphrase it is opened with.
    source: Entity<InputState>,
    unlock: Entity<InputState>,
    preview: Option<Preview>,
    /// The agents' sessions in the archive go into a directory of their own beside the data.
    sessions_beside: bool,
    /// Whether putting the archive back was asked about, and is to be confirmed.
    confirming: bool,
    /// Something is laid ready and takes effect at the next start.
    pending: bool,
    /// Where the agents' sessions were put, when they were.
    beside: Option<String>,
    snapshots: Vec<Snapshot>,
    /// The snapshot that asks whether it is really to be gone back to.
    going_back: Option<String>,
    busy: bool,
    said: Option<(SharedString, bool)>,
    window: AnyWindowHandle,
}

impl BackupView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let start = home.join(file_name(chrono::Local::now())).to_string_lossy().to_string();
        let dest = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(start, window, cx);
            state
        });
        let passphrase = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(catalog.t("BackupSettings.export.passphrasePlaceholder")));
        let again = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(catalog.t("BackupSettings.export.passphraseConfirm")));
        let source = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("BackupSettings.restore.selectFile")));
        let unlock = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(catalog.t("BackupSettings.restore.passphrasePrompt")));
        Self {
            core,
            catalog,
            tab: Tab::Export,
            dest,
            with_sessions: false,
            passphrase,
            again,
            source,
            unlock,
            preview: None,
            sessions_beside: false,
            confirming: false,
            pending: false,
            beside: None,
            snapshots: Vec::new(),
            going_back: None,
            busy: false,
            said: None,
            window: window.window_handle(),
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    pub fn asks_to_restore(&self) -> bool {
        self.confirming
    }

    /// Something is laid ready and takes effect at the next start.
    pub fn is_pending(&self) -> bool {
        self.pending
    }

    pub fn snapshots(&self) -> &[Snapshot] {
        &self.snapshots
    }

    pub fn asks_to_go_back(&self) -> Option<&str> {
        self.going_back.as_deref()
    }

    /// This part of the page has come up: whether anything is laid ready, and what is kept to go back to.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.pending = self.core.restore_pending();
        self.snapshots = self.core.safety_snapshots();
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.said = None;
        self.show(cx);
    }

    pub fn toggle_sessions(&mut self, cx: &mut Context<Self>) {
        self.with_sessions = !self.with_sessions;
        cx.notify();
    }

    pub fn toggle_beside(&mut self, cx: &mut Context<Self>) {
        self.sessions_beside = !self.sessions_beside;
        cx.notify();
    }

    fn words(&self, failure: &Failure) -> SharedString {
        failure.words(&self.catalog).into()
    }

    /// Ask the desktop where the backup is to be written, or which archive is to be put back.
    pub fn browse(&mut self, for_dest: bool, cx: &mut Context<Self>) {
        let (window, input) = (self.window, if for_dest { self.dest.clone() } else { self.source.clone() });
        let put = move |path: PathBuf, cx: &mut AsyncApp| {
            let _ = window.update(cx, |_, window, cx| input.update(cx, |state, cx| state.set_value(path.to_string_lossy().to_string(), window, cx)));
        };
        if for_dest {
            let typed = PathBuf::from(self.dest.read(cx).value().to_string());
            let directory = typed.parent().map(PathBuf::from).unwrap_or_default();
            let name = typed.file_name().map(|name| name.to_string_lossy().to_string());
            let asked = cx.prompt_for_new_path(&directory, name.as_deref());
            cx.spawn(async move |_, cx| {
                if let Ok(Ok(Some(path))) = asked.await {
                    put(path, cx);
                }
            })
            .detach();
        } else {
            let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
            cx.spawn(async move |_, cx| {
                if let Ok(Ok(Some(paths))) = asked.await {
                    if let Some(path) = paths.into_iter().next() {
                        put(path, cx);
                    }
                }
            })
            .detach();
        }
    }

    /// Make the backup. A passphrase has to be typed the same twice.
    pub fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let (dest, passphrase, again) = (typed(&self.dest).trim().to_string(), typed(&self.passphrase), typed(&self.again));
        if dest.is_empty() {
            return;
        }
        if passphrase != again {
            self.said = Some((self.catalog.t("BackupSettings.export.passphraseMismatch").into(), true));
            cx.notify();
            return;
        }
        self.busy = true;
        self.said = None;
        let (core, with_sessions) = (self.core.clone(), self.with_sessions);
        let made = self.core.spawn(async move { core.backup_to(PathBuf::from(dest), with_sessions, Some(passphrase).filter(|passphrase| !passphrase.is_empty())).await });
        cx.spawn(async move |this, cx| {
            let made = made.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match made {
                    Ok(()) => {
                        tracing::info!("[native] backup made");
                        (this.catalog.t("BackupSettings.export.success").into(), false)
                    }
                    Err(failure) => (this.words(&failure), true),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Open the archive that is named, with the passphrase that is typed
    /// where it has one, and say what it is.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let path = self.source.read(cx).value().trim().to_string();
        if path.is_empty() {
            return;
        }
        let passphrase = Some(self.unlock.read(cx).value().to_string()).filter(|passphrase| !passphrase.is_empty());
        self.busy = true;
        self.said = None;
        self.confirming = false;
        let core = self.core.clone();
        let opened = self.core.spawn(async move { core.backup_preview(PathBuf::from(path), passphrase).await });
        cx.spawn(async move |this, cx| {
            let opened = opened.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match opened {
                    Ok(preview) => this.preview = Some(preview),
                    Err(failure) => this.said = Some((this.words(&failure), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether the archive that was opened can be laid ready now.
    pub fn can_restore(&self) -> bool {
        !self.pending && self.preview.as_ref().is_some_and(|preview| preview.source.is_some() && preview.compatible)
    }

    /// Ask whether what is there is really to give way to the archive.
    pub fn ask_restore(&mut self, cx: &mut Context<Self>) {
        if self.can_restore() && !self.busy {
            self.confirming = true;
            cx.notify();
        }
    }

    pub fn leave_restore(&mut self, cx: &mut Context<Self>) {
        self.confirming = false;
        cx.notify();
    }

    /// Lay the archive ready to take the place of what is there at the next start. It was asked about first.
    pub fn restore(&mut self, cx: &mut Context<Self>) {
        let (true, true, false) = (self.confirming, self.can_restore(), self.busy) else { return };
        let Some(source) = self.preview.as_ref().and_then(|preview| preview.source.clone()) else { return };
        self.confirming = false;
        self.busy = true;
        self.said = None;
        let (core, beside) = (self.core.clone(), self.sessions_beside);
        let laid = self.core.spawn(async move { core.stage_restore(source, beside).await });
        cx.spawn(async move |this, cx| {
            let laid = laid.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match laid {
                    Ok(beside) => {
                        tracing::info!("[native] restore laid ready");
                        this.preview = None;
                        this.beside = beside;
                        this.said = Some((format!("{} {}", this.catalog.t("BackupSettings.restore.result.title"), this.catalog.t("BackupSettings.restore.result.needsRestart")).into(), false));
                    }
                    Err(failure) => this.said = Some((this.words(&failure), true)),
                }
                this.show(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Throw away what is laid ready: nothing changes at the next start.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.said = Some(match self.core.discard_restore() {
            Ok(true) => (self.catalog.t("BackupSettings.restore.discarded").into(), false),
            Ok(false) => return self.show(cx),
            Err(failure) => (self.words(&failure), true),
        });
        self.beside = None;
        self.show(cx);
    }

    pub fn ask_to_go_back(&mut self, snapshot: Option<String>, cx: &mut Context<Self>) {
        self.going_back = snapshot;
        cx.notify();
    }

    /// Lay the snapshot that was asked about ready to take the place of what is there at the next start.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.going_back.take() else { return };
        self.said = Some(match self.core.roll_back(&id) {
            Ok(()) => (format!("{} {}", self.catalog.t("BackupSettings.restore.result.title"), self.catalog.t("BackupSettings.restore.result.needsRestart")).into(), false),
            Err(failure) => (self.words(&failure), true),
        });
        self.show(cx);
    }

    fn render_export(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("BackupSettings.export.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let has_passphrase = !self.passphrase.read(cx).value().is_empty();
        v_flex()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(t("description")))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("backup-dest").test_support().flex_1().child(Input::new(&self.dest).small()))
                    .child(Button::new("backup-dest-browse").outline().small().label(SharedString::from(self.catalog.t("Native.backup.browse"))).on_click(cx.listener(|this, _, _, cx| this.browse(true, cx)))),
            )
            .child(
                h_flex()
                    .id("backup-with-sessions")
                    .test_support()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sessions(cx)))
                    .child(div().flex_none().child(if self.with_sessions { "☑" } else { "☐" }))
                    .child(t("includeExternal")),
            )
            .child(div().text_xs().text_color(muted).child(t("includeExternalHint")))
            .child(div().text_xs().text_color(muted).child(t("passphrase")))
            .child(div().id("backup-passphrase").test_support().child(Input::new(&self.passphrase).small()))
            .child(div().id("backup-passphrase-again").test_support().child(Input::new(&self.again).small()))
            // What becomes of the keys in it, either way.
            .child(div().text_xs().text_color(theme.warning).child(t(if has_passphrase { "passphraseLossWarning" } else { "noPassphraseWarning" })))
            .child(h_flex().child(div().id("backup-export").test_support().child(
                Button::new("backup-export-button").primary().small().label(t(if self.busy { "inProgress" } else { "button" })).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.export(cx))),
            )))
    }

    fn render_restore(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("BackupSettings.restore.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let locked = self.preview.as_ref().is_some_and(|preview| preview.needs_passphrase);
        let preview = self.preview.as_ref().filter(|preview| preview.source.is_some()).map(|preview| {
            let mut lines = Vec::new();
            lines.extend(preview.created.clone().map(|value| self.catalog.tf("BackupSettings.restore.preview.createdAt", &[("value", value.into())])));
            lines.extend(preview.version.clone().map(|value| self.catalog.tf("BackupSettings.restore.preview.appVersion", &[("value", value.into())])));
            if preview.encrypted {
                lines.push(self.catalog.t("BackupSettings.restore.preview.encrypted"));
            }
            lines.push(self.catalog.t(if preview.compatible { "BackupSettings.restore.preview.compatible" } else { "BackupSettings.restore.preview.incompatible" }));
            v_flex()
                .id("backup-preview")
                .test_support()
                .p_2()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("preview.title")))
                .child(div().text_xs().text_color(muted).child(SharedString::from(lines.join(" · "))))
                .when(!preview.compatible, |card| card.child(div().text_xs().text_color(theme.danger).child(t("preview.incompatibleHint"))))
                // The agents' sessions in it: left in the archive, or put in a directory of their own.
                .when(preview.with_sessions, |card| {
                    card.child(
                        h_flex()
                            .id("backup-sessions-beside")
                            .test_support()
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .text_xs()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_beside(cx)))
                            .child(div().flex_none().child(if self.sessions_beside { "☑" } else { "☐" }))
                            .child(t("external.modeSide")),
                    )
                })
        });
        let ask = match (self.confirming, self.can_restore()) {
            (true, _) => Some(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_xs().text_color(theme.danger).child(t("confirmBody")))
                    .child(div().id("backup-restore-confirm").test_support().child(
                        Button::new("backup-restore-confirm-button").danger().small().label(t("button")).on_click(cx.listener(|this, _, _, cx| this.restore(cx))),
                    ))
                    .child(Button::new("backup-restore-leave").ghost().small().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| this.leave_restore(cx)))),
            ),
            (false, true) => Some(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("backup-restore").test_support().child(
                        Button::new("backup-restore-button").primary().small().label(t(if self.busy { "staging" } else { "button" })).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.ask_restore(cx))),
                    ))
                    .child(div().flex_1().min_w_0().text_xs().text_color(muted).child(t("replaceWarning"))),
            ),
            _ => None,
        };
        // What is laid ready waits for the next start; it can be thrown away until then.
        let pending = self.pending.then(|| {
            v_flex()
                .id("backup-pending")
                .test_support()
                .p_2()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(theme.warning)
                .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("result.title")))
                .child(div().text_xs().text_color(muted).child(format!("{} {}", self.catalog.t("BackupSettings.restore.result.needsRestart"), self.catalog.t("Native.backup.restart"))))
                .children(self.beside.clone().map(|path| div().text_xs().text_color(muted).child(self.catalog.tf("BackupSettings.restore.externalSideLocation", &[("path", path.into())]))))
                .child(h_flex().child(div().id("backup-discard").test_support().child(
                    Button::new("backup-discard-button").outline().small().label(t("discardPending")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                )))
        });
        let snapshots = self.snapshots.iter().enumerate().map(|(index, snapshot)| {
            let id = snapshot.id.clone();
            let asked = self.going_back.as_deref() == Some(snapshot.id.as_str());
            let mut says = vec![snapshot.created.clone().unwrap_or_else(|| snapshot.id.clone())];
            says.push(size(snapshot.bytes));
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(says.join(" · "))))
                .when(!snapshot.can_go_back, |row| row.child(div().flex_none().text_color(muted).child(SharedString::from(self.catalog.t("BackupSettings.snapshots.unsupported")))))
                .when(snapshot.can_go_back && !asked, |row| {
                    row.child(div().id(("backup-snapshot", index)).test_support().child(
                        Button::new(("backup-snapshot-button", index))
                            .ghost()
                            .xsmall()
                            .label(SharedString::from(self.catalog.t("BackupSettings.snapshots.rollback")))
                            .disabled(self.pending || self.busy)
                            .on_click(cx.listener(move |this, _, _, cx| this.ask_to_go_back(Some(id.clone()), cx))),
                    ))
                })
                .when(asked, |row| {
                    row.child(div().flex_none().text_color(theme.danger).child(SharedString::from(self.catalog.t("BackupSettings.snapshots.rollbackConfirmBody"))))
                        .child(div().id("backup-snapshot-confirm").test_support().child(
                            Button::new("backup-snapshot-confirm-button").danger().xsmall().label(SharedString::from(self.catalog.t("BackupSettings.snapshots.rollback"))).on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
                        ))
                        .child(Button::new("backup-snapshot-leave").ghost().xsmall().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| this.ask_to_go_back(None, cx))))
                })
        });
        v_flex()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(t("description")))
            .children(pending)
            .when(self.pending, |page| page.child(div().text_xs().text_color(muted).child(t("pendingBlockedHint"))))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("backup-source").test_support().flex_1().child(Input::new(&self.source).small()))
                    .child(Button::new("backup-source-browse").outline().small().label(SharedString::from(self.catalog.t("Native.backup.browse"))).on_click(cx.listener(|this, _, _, cx| this.browse(false, cx)))),
            )
            .when(locked, |page| {
                page.child(div().text_xs().text_color(muted).child(t("passphrasePrompt"))).child(div().id("backup-unlock").test_support().child(Input::new(&self.unlock).small()))
            })
            .child(h_flex().child(div().id("backup-read").test_support().child(
                Button::new("backup-read-button").outline().small().label(if locked { t("unlock") } else { SharedString::from(self.catalog.t("Native.backup.open")) }).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.read(cx))),
            )))
            .children(preview)
            .children(ask)
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(SharedString::from(self.catalog.t("BackupSettings.snapshots.title"))))
            .child(div().text_xs().text_color(muted).child(SharedString::from(self.catalog.t("BackupSettings.snapshots.hint"))))
            .when(self.snapshots.is_empty(), |page| page.child(div().text_xs().text_color(muted).child(SharedString::from(self.catalog.t("BackupSettings.snapshots.empty")))))
            .children(snapshots)
    }
}

impl Render for BackupView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.tab {
            Tab::Export => self.render_export(cx).into_any_element(),
            Tab::Restore => self.render_restore(cx).into_any_element(),
        };
        let theme = cx.theme();
        let (danger, success) = (theme.danger, theme.success);
        let tabs = [(Tab::Export, "BackupSettings.tabs.backup", "backup-tab-export"), (Tab::Restore, "BackupSettings.tabs.restore", "backup-tab-restore")].map(|(tab, label, id)| {
            let on = self.tab == tab;
            div().id(id).test_support().child(
                Button::new(SharedString::from(format!("{id}-button")))
                    .small()
                    .selected(on)
                    .when(on, |button| button.outline())
                    .when(!on, |button| button.ghost())
                    .label(SharedString::from(self.catalog.t(label)))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx))),
            )
        });
        v_flex()
            .w_full()
            .gap_3()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(SharedString::from(self.catalog.t("Native.backup.title"))))
            .child(h_flex().gap_1().children(tabs))
            .child(body)
            .children(self.said.clone().map(|(said, failed)| div().id("backup-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
    }
}

#[cfg(test)]
mod tests {
    use super::{file_name, size};

    #[test]
    fn a_size_and_a_file_name_as_a_person_reads_them() {
        assert_eq!((size(0), size(1023), size(1024), size(1_572_864)), ("0 B".into(), "1023 B".into(), "1.0 KB".into(), "1.5 MB".into()));
        let name = file_name(chrono::Local::now());
        assert!(name.starts_with("codeg-") && name.ends_with(".codegbak") && name.len() == "codeg-20261013-2230.codegbak".len(), "{name}");
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for key in ["title", "open", "restart", "browse"] {
            assert!(catalog.has(&format!("Native.backup.{key}")), "{key}");
        }
        for key in ["backup.restore.error.badPassphrase", "backup.restore.error.alreadyPending", "BackupSettings.restore.result.needsRestart", "BackupSettings.snapshots.rollback"] {
            assert!(catalog.has(key), "{key}");
        }
    }
}
