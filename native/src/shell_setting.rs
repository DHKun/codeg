//! The shell new terminals start, on the settings page: the system's own,
//! or one the user names by path or by a name found on the search path.
//!
//! The choice is the core's setting (the Tauri build's "default terminal"),
//! stored and announced by the core; agents that ask the app to run a
//! command line for them use the same one.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

pub struct ShellSettingView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// What is stored: `None` is the system's shell.
    stored: Option<String>,
    /// What a terminal opened now would start.
    effective: SharedString,
    /// The box for a path is shown.
    custom: bool,
    path: Entity<InputState>,
    /// What is in the box names nothing on this machine.
    missing: bool,
    failure: Option<SharedString>,
    loaded: bool,
}

impl ShellSettingView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("GeneralSettings.terminalShellCustomPlaceholder")));
        cx.subscribe_in(&path, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let typed = this.path.read(cx).value().trim().to_string();
                this.missing = !typed.is_empty() && !this.core.shell_exists(&typed);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.save_custom(window, cx),
            _ => {}
        })
        .detach();

        let read = core.spawn({
            let core = core.clone();
            async move { core.terminal_shell().await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok((stored, effective)) = read.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                this.loaded = true;
                this.custom = stored.is_some();
                this.effective = effective.into();
                if let Some(shell) = &stored {
                    let shell = shell.clone();
                    this.path.update(cx, |path, cx| path.set_value(shell, window, cx));
                }
                this.stored = stored;
                cx.notify();
            });
        })
        .detach();

        Self {
            core,
            catalog,
            stored: None,
            effective: SharedString::default(),
            custom: false,
            path,
            missing: false,
            failure: None,
            loaded: false,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn stored(&self) -> Option<&str> {
        self.stored.as_deref()
    }

    pub fn effective(&self) -> &str {
        self.effective.as_ref()
    }

    pub fn is_custom(&self) -> bool {
        self.custom
    }

    pub fn is_missing(&self) -> bool {
        self.missing
    }

    fn store(&mut self, shell: Option<String>, cx: &mut Context<Self>) {
        let core = self.core.clone();
        self.failure = None;
        cx.spawn(async move |this, cx| {
            let stored = core.in_order({
                let core = core.clone();
                async move { core.set_terminal_shell(shell).await }
            });
            let result = stored.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((stored, effective)) => {
                        this.stored = stored;
                        this.effective = effective.into();
                    }
                    Err(error) => {
                        let said = this.catalog.tf("GeneralSettings.terminalSaveFailed", &[("message", error.as_str().into())]);
                        this.failure = Some(said.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Back to the system's own shell.
    pub fn choose_system(&mut self, cx: &mut Context<Self>) {
        self.custom = false;
        self.missing = false;
        if self.stored.is_some() {
            self.store(None, cx);
        }
        cx.notify();
    }

    /// Show the box for a path. Nothing is stored until it is saved.
    pub fn choose_custom(&mut self, cx: &mut Context<Self>) {
        self.custom = true;
        cx.notify();
    }

    /// Store what is in the box. An empty box is the system's shell. A path
    /// that names nothing here is stored as typed, with a warning beside
    /// it: the core takes it the same way, and a terminal says so when it
    /// cannot start.
    pub fn save_custom(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let typed = self.path.read(cx).value().trim().to_string();
        self.store((!typed.is_empty()).then_some(typed), cx);
    }
}

impl Render for ShellSettingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let muted = cx.theme().muted_foreground;
        let choices = h_flex()
            .gap_2()
            .child(
                div().id("shell-system").test_support().child(
                    Button::new("shell-system-button")
                        .small()
                        .label(t("GeneralSettings.terminalSystemDefault"))
                        .when(!self.custom, |button| button.primary())
                        .on_click(cx.listener(|this, _, _, cx| this.choose_system(cx))),
                ),
            )
            .child(
                div().id("shell-custom").test_support().child(
                    Button::new("shell-custom-button")
                        .small()
                        .label(t("GeneralSettings.terminalShellCustom"))
                        .when(self.custom, |button| button.primary())
                        .on_click(cx.listener(|this, _, _, cx| this.choose_custom(cx))),
                ),
            );
        let custom = self.custom.then(|| {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().id("shell-path").test_support().w(px(360.)).child(Input::new(&self.path).small()))
                        .child(
                            div().id("shell-save").test_support().child(
                                Button::new("shell-save-button")
                                    .small()
                                    .label(t("GeneralSettings.terminalShellCustomSave"))
                                    .on_click(cx.listener(|this, _, window, cx| this.save_custom(window, cx))),
                            ),
                        ),
                )
                .child(div().text_xs().text_color(if self.missing { cx.theme().danger } else { muted }).child(if self.missing {
                    t("GeneralSettings.terminalShellNotFoundWarning")
                } else {
                    t("GeneralSettings.terminalShellCustomHint")
                }))
        });
        let current: SharedString =
            self.catalog.tf("GeneralSettings.terminalCurrentShell", &[("path", self.effective.as_ref().into())]).into();
        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("GeneralSettings.terminalTitle")))
            .child(choices)
            .children(custom)
            .when(self.loaded, |section| section.child(div().text_xs().text_color(muted).child(current)))
            .children(self.failure.clone().map(|why| div().text_xs().text_color(cx.theme().danger).child(why)))
    }
}
