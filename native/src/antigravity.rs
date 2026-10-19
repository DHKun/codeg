//! Antigravity's part of the config page.
//!
//! Antigravity's ACP server signs in by one of four methods, and reads which
//! from `auth.type` in its own `settings.json`. The application keeps the
//! choice in Antigravity's environment (`AGY_AUTH_METHOD`) with the
//! credentials that method uses, and writes it into that file (the core's
//! `sync_antigravity_settings`): a file the core will not touch is said, with
//! why, since Antigravity then signs in as the file says. Only the
//! credentials of the method chosen are kept: one left over from another
//! method would sign in as something that was not chosen.
//!
//! Its Google sign-in is run by the agent itself, which opens a browser on
//! the machine it runs on and waits for the redirect there. Where there is
//! no browser, the core runs the same sign-in out of band: it hands over the
//! link to open anywhere, and delivers the address the browser was sent to,
//! once that is pasted back. Signing out takes the saved credential away
//! (after ending the Antigravity sessions that would write it back).
//!
//! Older versions left what Antigravity unpacks each launch in the system's
//! temporary directory; they can be found and, once each is looked at and
//! confirmed, deleted.
//!
//! Signing in, scanning the temporary directory and deleting from it reach
//! outside this run's own directories: only the program does them.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::acp::connection::{AntigravitySyncReport, AntigravitySyncStatus};
use codeg_lib::acp::temp_reclaim::LeakedTempScan;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agent_env::Env;
use crate::agent_forms::Saved;
use crate::core::Core;
use crate::i18n::Catalog;

/// The ways Antigravity's server signs in, in the order it offers them.
pub const METHODS: [&str; 4] = ["oauth-personal", "oauth-business", "gemini-api-key", "agent-platform"];

const METHOD_ENV: &str = "AGY_AUTH_METHOD";
const GEMINI_KEY: &str = "GEMINI_API_KEY";
const GOOGLE_KEY: &str = "GOOGLE_API_KEY";
const PROJECT: &str = "GOOGLE_CLOUD_PROJECT";
const LOCATION: &str = "GOOGLE_CLOUD_LOCATION";

/// The method the environment records; the Google account where none is.
pub fn method_of(env: &Env) -> &'static str {
    env.get(METHOD_ENV).and_then(|method| METHODS.iter().find(|known| **known == method.trim())).copied().unwrap_or(METHODS[0])
}

/// What the form holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Values {
    pub method: &'static str,
    pub gemini_key: String,
    pub google_key: String,
    pub project: String,
    pub location: String,
}

/// Antigravity's environment after the form: the method recorded, and only
/// the credentials it uses, the others taken out. With a key of its own,
/// the agent platform ignores a project and a location, so none is written.
pub fn env_of(before: &Env, values: &Values) -> Env {
    let mut env = before.clone();
    env.insert(METHOD_ENV.to_string(), values.method.to_string());
    for name in [GEMINI_KEY, GOOGLE_KEY, PROJECT, LOCATION] {
        env.remove(name);
    }
    let mut set = |name: &str, value: &str| {
        if !value.trim().is_empty() {
            env.insert(name.to_string(), value.trim().to_string());
        }
    };
    match values.method {
        "gemini-api-key" => set(GEMINI_KEY, &values.gemini_key),
        "agent-platform" => {
            set(GOOGLE_KEY, &values.google_key);
            if values.google_key.trim().is_empty() {
                set(PROJECT, &values.project);
                set(LOCATION, &values.location);
            }
        }
        "oauth-business" => {
            set(PROJECT, &values.project);
            set(LOCATION, &values.location);
        }
        _ => {}
    }
    env
}

/// Why a session would not start with what the form holds, by the catalog's
/// name for it (under `AcpAgentSettings.antigravity`), as the server says it.
pub fn incomplete(values: &Values) -> Option<&'static str> {
    let has = |text: &str| !text.trim().is_empty();
    match values.method {
        "gemini-api-key" if !has(&values.gemini_key) => Some("missingGeminiApiKey"),
        "agent-platform" if !has(&values.google_key) && !(has(&values.project) && has(&values.location)) => Some("missingAgentPlatformConfig"),
        "oauth-business" if !(has(&values.project) && has(&values.location)) => Some("missingEnterpriseConfig"),
        _ => None,
    }
}

/// The two methods that sign in through a browser.
pub fn browser_sign_in(method: &str) -> bool {
    matches!(method, "oauth-personal" | "oauth-business")
}

/// A size, in the unit that reads best.
pub fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", bytes as f64 / 1_073_741_824.0),
    }
}

/// A sign-in without a browser, as far as it has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Login {
    Asking,
    /// The link to open, where the browser will be sent, and the name of the sign-in.
    Waiting { handle: String, link: String, redirect: String, failed: Option<String> },
    /// Signed in; where the credential is kept, where it can be named.
    Done { already: bool, credential: Option<String> },
    Failed(String),
}

pub struct AntigravityForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    env: Env,
    method: &'static str,
    gemini_key: Entity<InputState>,
    google_key: Entity<InputState>,
    project: Entity<InputState>,
    location: Entity<InputState>,
    pasted: Entity<InputState>,
    login: Option<Login>,
    asking_sign_out: bool,
    scan: Option<Result<LeakedTempScan, String>>,
    chosen: BTreeSet<String>,
    asking_reclaim: bool,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for AntigravityForm {}

impl AntigravityForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |placeholder: &str, masked: bool, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder.to_string()));
        Self {
            gemini_key: input("AIza...", true, cx),
            google_key: input("AIza...", true, cx),
            project: input("my-gcp-project", false, cx),
            location: input("global", false, cx),
            pasted: input("http://localhost:...", false, cx),
            core,
            catalog,
            env: Env::new(),
            method: METHODS[0],
            login: None,
            asking_sign_out: false,
            scan: None,
            chosen: BTreeSet::new(),
            asking_reclaim: false,
            busy: false,
            said: None,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    fn t(&self, key: &str) -> SharedString {
        self.catalog.t(&format!("AcpAgentSettings.{key}")).into()
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn method(&self) -> &'static str {
        self.method
    }

    pub fn login(&self) -> Option<&Login> {
        self.login.as_ref()
    }

    pub fn scan(&self) -> Option<&Result<LeakedTempScan, String>> {
        self.scan.as_ref()
    }

    /// Show Antigravity's environment.
    pub fn set(&mut self, env: &Env, window: &mut Window, cx: &mut Context<Self>) {
        self.env = env.clone();
        self.method = method_of(env);
        let value = |name: &str| env.get(name).cloned().unwrap_or_default();
        for (input, value) in [(&self.gemini_key, value(GEMINI_KEY)), (&self.google_key, value(GOOGLE_KEY)), (&self.project, value(PROJECT)), (&self.location, value(LOCATION))] {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.notify();
    }

    pub fn set_method(&mut self, method: &'static str, cx: &mut Context<Self>) {
        self.method = method;
        cx.notify();
    }

    pub fn values(&self, cx: &App) -> Values {
        let typed = |input: &Entity<InputState>| input.read(cx).value().to_string();
        Values { method: self.method, gemini_key: typed(&self.gemini_key), google_key: typed(&self.google_key), project: typed(&self.project), location: typed(&self.location) }
    }

    /// Store the method and its credentials, and write the method into Antigravity's file.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let env = env_of(&self.env, &self.values(cx));
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_antigravity(env).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(report) => this.reported(&report),
                    Err(error) => (format!("{}: {error}", this.t("toasts.saveAntigravityConfigFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What writing Antigravity's file came to.
    fn reported(&self, report: &AntigravitySyncReport) -> (SharedString, bool) {
        match report.status {
            AntigravitySyncStatus::Skipped => (format!("{} {} ({})", self.t("antigravity.syncSkipped"), report.path, report.reason.clone().unwrap_or_default()).into(), true),
            _ => (self.t("toasts.antigravitySaved"), false),
        }
    }

    /// Begin a sign-in whose link can be opened anywhere.
    pub fn start_login(&mut self, cx: &mut Context<Self>) {
        self.login = Some(Login::Asking);
        let (core, method) = (self.core.clone(), method_of(&self.env).to_string());
        let started = self.core.spawn(async move { core.antigravity_login_start(method).await });
        cx.spawn(async move |this, cx| {
            let started = started.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.login = Some(match started {
                    Ok(start) if start.already_signed_in => Login::Done { already: true, credential: None },
                    Ok(start) => Login::Waiting { handle: start.handle.unwrap_or_default(), link: start.auth_url.unwrap_or_default(), redirect: start.redirect_uri.unwrap_or_default(), failed: None },
                    Err(error) => Login::Failed(error),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Deliver the address that was pasted.
    pub fn finish_login(&mut self, cx: &mut Context<Self>) {
        let Some(Login::Waiting { handle, .. }) = self.login.clone() else { return };
        let pasted = self.pasted.read(cx).value().trim().to_string();
        let core = self.core.clone();
        let finished = self.core.spawn(async move { core.antigravity_login_finish(handle, pasted).await });
        cx.spawn(async move |this, cx| {
            let finished = finished.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                let failed = this.t("antigravity.headless.failed").to_string();
                this.login = match (finished, this.login.take()) {
                    (Ok(outcome), _) if outcome.signed_in => Some(Login::Done { already: false, credential: outcome.credential_path }),
                    // A paste that was not delivered: the same link still holds.
                    (Ok(outcome), Some(Login::Waiting { handle, link, redirect, .. })) if outcome.retryable => {
                        Some(Login::Waiting { handle, link, redirect, failed: Some(outcome.message.unwrap_or(failed)) })
                    }
                    (Ok(outcome), _) => Some(Login::Failed(outcome.message.unwrap_or(failed))),
                    (Err(error), _) => Some(Login::Failed(error)),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_login(&mut self, cx: &mut Context<Self>) {
        if let Some(Login::Waiting { handle, .. }) = self.login.take() {
            let core = self.core.clone();
            drop(self.core.spawn(async move { core.antigravity_login_cancel(handle).await }));
        }
        self.login = None;
        cx.notify();
    }

    pub fn copy_link(&mut self, cx: &mut Context<Self>) {
        if let Some(Login::Waiting { link, .. }) = &self.login {
            cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
        }
    }

    pub fn open_link(&mut self, cx: &mut Context<Self>) {
        if let Some(Login::Waiting { link, .. }) = &self.login {
            cx.open_url(link);
        }
    }

    pub fn ask_sign_out(&mut self, ask: bool, cx: &mut Context<Self>) {
        self.asking_sign_out = ask;
        cx.notify();
    }

    /// Take the saved credential away.
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.asking_sign_out = false;
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let done = self.core.spawn(async move { core.antigravity_sign_out().await });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.login = None;
                this.said = Some(match done {
                    Ok(_) => (this.t("antigravity.signOut.done"), false),
                    Err(error) => (format!("{}: {error}", this.t("antigravity.signOut.failed")).into(), true),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Look in the system's temporary directory for what older versions left.
    pub fn scan_temp(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.asking_reclaim = false;
        let core = self.core.clone();
        let scanned = self.core.spawn(async move { core.leaked_temp().await });
        cx.spawn(async move |this, cx| {
            let scanned = scanned.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.chosen = scanned.as_ref().map(|scan| scan.entries.iter().map(|entry| entry.path.clone()).collect()).unwrap_or_default();
                this.scan = Some(scanned);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_chosen(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.chosen.remove(path) {
            self.chosen.insert(path.to_string());
        }
        cx.notify();
    }

    pub fn choose_all(&mut self, cx: &mut Context<Self>) {
        if let Some(Ok(scan)) = &self.scan {
            self.chosen = scan.entries.iter().map(|entry| entry.path.clone()).collect();
        }
        cx.notify();
    }

    pub fn ask_reclaim(&mut self, ask: bool, cx: &mut Context<Self>) {
        self.asking_reclaim = ask && !self.chosen.is_empty();
        cx.notify();
    }

    /// Delete what was chosen; each is looked at again first by the core.
    pub fn reclaim(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.chosen.is_empty() {
            return;
        }
        self.busy = true;
        self.asking_reclaim = false;
        let (core, paths) = (self.core.clone(), self.chosen.iter().cloned().collect::<Vec<_>>());
        let done = self.core.spawn(async move { core.reclaim_temp(paths).await });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match done {
                    Ok(done) => (this.catalog.tf("AcpAgentSettings.antigravity.tempReclaimed", &[("count", done.removed.into()), ("size", size(done.freed_bytes).into())]).into(), !done.failed.is_empty()),
                    Err(error) => (error.into(), true),
                });
                this.scan = None;
                this.chosen.clear();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for AntigravityForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let values = self.values(cx);
        let t = |key: &str| self.t(&format!("antigravity.{key}"));
        let theme = cx.theme();
        let (muted, danger, success, warning, mono, border) = (theme.muted_foreground, theme.danger, theme.success, theme.warning, theme.mono_font_family.clone(), theme.border);
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let field = |id: &'static str, name: &str, input: &Entity<InputState>| v_flex().gap_1().child(label(t(name))).child(div().id(id).test_support().child(Input::new(input).small()));
        let chip = |id: SharedString, on: bool, text: SharedString| Button::new(id).xsmall().selected(on).when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(text).disabled(self.busy);
        let methods = METHODS.into_iter().enumerate().map(|(index, method)| {
            div().id(("agy-method", index)).test_support().child(chip(format!("agy-method-button-{index}").into(), self.method == method, t(&format!("methods.{method}"))).on_click(cx.listener(move |this, _, _, cx| this.set_method(method, cx))))
        });
        let saved_method = method_of(&self.env);
        let login = match &self.login {
            None => h_flex()
                .child(div().id("agy-login-start").test_support().child(Button::new("agy-login-start-button").outline().xsmall().label(t("headless.start")).on_click(cx.listener(|this, _, _, cx| this.start_login(cx)))))
                .into_any_element(),
            Some(Login::Asking) => label(self.catalog.t("Native.agentConfig.asking").into()).into_any_element(),
            Some(Login::Waiting { link, redirect, failed, .. }) => v_flex()
                .gap_1()
                .text_xs()
                .child(t("headless.step1"))
                .child(div().font_family(mono.clone()).child(SharedString::from(link.clone())))
                .child(
                    h_flex()
                        .gap_2()
                        .child(Button::new("agy-login-copy-button").ghost().xsmall().label(t("headless.copyLink")).on_click(cx.listener(|this, _, _, cx| this.copy_link(cx))))
                        .child(Button::new("agy-login-open-button").ghost().xsmall().label(t("headless.openLink")).on_click(cx.listener(|this, _, _, cx| this.open_link(cx)))),
                )
                .child(self.catalog.tf("AcpAgentSettings.antigravity.headless.step2", &[("redirectUri", redirect.as_str().into())]))
                .child(div().id("agy-login-pasted").test_support().child(Input::new(&self.pasted).small()))
                .children(failed.clone().map(|failed| div().text_color(danger).child(SharedString::from(failed))))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().id("agy-login-finish").test_support().child(Button::new("agy-login-finish-button").primary().xsmall().label(t("headless.complete")).on_click(cx.listener(|this, _, _, cx| this.finish_login(cx)))))
                        .child(Button::new("agy-login-cancel-button").ghost().xsmall().label(t("headless.cancel")).on_click(cx.listener(|this, _, _, cx| this.cancel_login(cx)))),
                )
                .into_any_element(),
            Some(Login::Done { already, credential }) => v_flex()
                .gap_1()
                .child(div().id("agy-login-done").test_support().text_xs().text_color(success).child(t(if *already { "headless.alreadySignedIn" } else { "headless.signedIn" })))
                .children(credential.clone().map(|path| v_flex().child(label(t("headless.credentialHint"))).child(div().text_xs().font_family(mono.clone()).child(SharedString::from(path)))))
                .into_any_element(),
            Some(Login::Failed(why)) => h_flex()
                .gap_2()
                .child(div().id("agy-login-failed").test_support().text_xs().text_color(danger).child(SharedString::from(format!("{}: {why}", t("headless.startFailed")))))
                .child(Button::new("agy-login-again-button").ghost().xsmall().label(t("headless.start")).on_click(cx.listener(|this, _, _, cx| this.start_login(cx))))
                .into_any_element(),
        };
        let found = match &self.scan {
            None => Vec::new(),
            Some(Err(why)) => vec![div().id("agy-temp-failed").test_support().text_xs().text_color(danger).child(SharedString::from(why.clone())).into_any_element()],
            Some(Ok(scan)) if scan.entries.is_empty() => {
                let mut said = vec![label(t("tempReclaimNone")).into_any_element()];
                if scan.skipped > 0 {
                    said.push(label(self.catalog.tf("AcpAgentSettings.antigravity.tempReclaimSkipped", &[("count", scan.skipped.into())]).into()).into_any_element());
                }
                said
            }
            Some(Ok(scan)) => {
                let chosen_bytes: u64 = scan.entries.iter().filter(|entry| self.chosen.contains(&entry.path)).map(|entry| entry.bytes).sum();
                let mut rows = vec![label(self.catalog.tf("AcpAgentSettings.antigravity.tempReclaimFound", &[("count", scan.entries.len().into()), ("size", size(scan.total_bytes).into())]).into()).into_any_element()];
                rows.extend(scan.entries.iter().enumerate().map(|(index, entry)| {
                    let (on, path) = (self.chosen.contains(&entry.path), entry.path.clone());
                    h_flex()
                        .id(("agy-temp-entry", index))
                        .test_support()
                        .gap_2()
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_chosen(&path, cx)))
                        .child(div().flex_none().child(if on { "☑" } else { "☐" }))
                        .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).child(SharedString::from(entry.path.clone())))
                        .child(div().flex_none().text_color(muted).child(SharedString::from(size(entry.bytes))))
                        .child(div().flex_none().text_color(muted).child(self.catalog.tf("AcpAgentSettings.antigravity.tempReclaimAgeHours", &[("hours", (entry.age_hours as usize).into())])))
                        .into_any_element()
                }));
                rows.push(match self.asking_reclaim {
                    false => h_flex()
                        .gap_2()
                        .child(Button::new("agy-temp-all-button").ghost().xsmall().label(t("tempReclaimSelectAll")).on_click(cx.listener(|this, _, _, cx| this.choose_all(cx))))
                        .child(div().id("agy-temp-delete").test_support().child(
                            Button::new("agy-temp-delete-button").outline().xsmall().label(t("tempReclaimDelete")).disabled(self.busy || self.chosen.is_empty()).on_click(cx.listener(|this, _, _, cx| this.ask_reclaim(true, cx))),
                        ))
                        .into_any_element(),
                    true => v_flex()
                        .gap_1()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.catalog.tf("AcpAgentSettings.antigravity.tempReclaimConfirmTitle", &[("count", self.chosen.len().into())])))
                        .child(div().text_xs().text_color(warning).child(self.catalog.tf("AcpAgentSettings.antigravity.tempReclaimConfirmBody", &[("size", size(chosen_bytes).into())])))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().id("agy-temp-delete-confirm").test_support().child(Button::new("agy-temp-delete-confirm-button").danger().xsmall().label(t("tempReclaimConfirmAction")).on_click(cx.listener(|this, _, _, cx| this.reclaim(cx)))))
                                .child(Button::new("agy-temp-keep-button").ghost().xsmall().label(t("tempReclaimCancel")).on_click(cx.listener(|this, _, _, cx| this.ask_reclaim(false, cx)))),
                        )
                        .into_any_element(),
                });
                rows
            }
        };
        v_flex()
            .gap_2()
            .child(label(t("configDescription")))
            .child(label(t("methodLabel")))
            .child(h_flex().gap_1().flex_wrap().children(methods))
            .child(label(t(&format!("methodHints.{}", self.method))))
            .when(self.method == "gemini-api-key", |form| form.child(field("agy-gemini-key", "geminiApiKeyLabel", &self.gemini_key)))
            .when(self.method == "agent-platform", |form| form.child(field("agy-google-key", "googleApiKeyLabel", &self.google_key)).child(label(t("googleApiKeyHint"))))
            .when(matches!(self.method, "agent-platform" | "oauth-business"), |form| form.child(field("agy-project", "gcpProjectLabel", &self.project)).child(field("agy-location", "gcpLocationLabel", &self.location)))
            .children(incomplete(&values).map(|why| div().id("agy-incomplete").test_support().text_xs().text_color(warning).child(t(why))))
            .child(label(t("settingsFileHint")))
            .child(h_flex().child(div().id("agy-save").test_support().child(
                Button::new("agy-save-button").primary().small().label(t("save")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().id("agy-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
            .when(browser_sign_in(self.method), |form| {
                form.child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("headless.title")))
                    .child(label(t("headless.description")))
                    .when(self.method != saved_method, |form| form.child(div().text_xs().text_color(warning).child(t("headless.saveFirst"))))
                    .child(login)
                    .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("signOut.title")))
                    .child(label(t("signOut.description")))
                    .child(match self.asking_sign_out {
                        false => h_flex().child(div().id("agy-sign-out").test_support().child(
                            Button::new("agy-sign-out-button").ghost().xsmall().label(t("signOut.action")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.ask_sign_out(true, cx))),
                        )),
                        true => h_flex()
                            .gap_2()
                            .child(div().id("agy-sign-out-confirm").test_support().child(Button::new("agy-sign-out-confirm-button").danger().xsmall().label(t("signOut.action")).on_click(cx.listener(|this, _, _, cx| this.sign_out(cx)))))
                            .child(Button::new("agy-sign-out-keep-button").ghost().xsmall().label(t("tempReclaimCancel")).on_click(cx.listener(|this, _, _, cx| this.ask_sign_out(false, cx)))),
                    })
            })
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("tempReclaimTitle")))
            .child(label(t("tempReclaimHint")))
            .child(h_flex().child(div().id("agy-temp-scan").test_support().child(
                Button::new("agy-temp-scan-button").outline().xsmall().label(t("tempReclaimScan")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.scan_temp(cx))),
            )))
            .children(found)
    }
}

#[cfg(test)]
mod tests {
    use super::{browser_sign_in, env_of, incomplete, method_of, size, Values, METHODS};
    use crate::agent_env::Env;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[test]
    fn only_the_credentials_of_the_method_chosen_are_kept() {
        assert_eq!(method_of(&env(&[])), "oauth-personal");
        assert_eq!(method_of(&env(&[("AGY_AUTH_METHOD", " agent-platform ")])), "agent-platform");
        assert_eq!(method_of(&env(&[("AGY_AUTH_METHOD", "vertex-ai")])), "oauth-personal");
        let before = env(&[("GEMINI_API_KEY", "old"), ("GOOGLE_CLOUD_PROJECT", "p0"), ("OTHER", "kept")]);
        let values = |method, gemini: &str, google: &str, project: &str, location: &str| Values { method, gemini_key: gemini.into(), google_key: google.into(), project: project.into(), location: location.into() };
        // The account: nothing but the method; what another method used is gone.
        assert_eq!(env_of(&before, &values("oauth-personal", "x", "y", "p", "l")), env(&[("AGY_AUTH_METHOD", "oauth-personal"), ("OTHER", "kept")]));
        assert_eq!(env_of(&before, &values("gemini-api-key", " k ", "", "", "")), env(&[("AGY_AUTH_METHOD", "gemini-api-key"), ("GEMINI_API_KEY", "k"), ("OTHER", "kept")]));
        // The agent platform with its own key: no project nor location, which it would ignore.
        assert_eq!(env_of(&before, &values("agent-platform", "", "g", "p", "l")), env(&[("AGY_AUTH_METHOD", "agent-platform"), ("GOOGLE_API_KEY", "g"), ("OTHER", "kept")]));
        assert_eq!(
            env_of(&before, &values("agent-platform", "", "", "p", "l")),
            env(&[("AGY_AUTH_METHOD", "agent-platform"), ("GOOGLE_CLOUD_LOCATION", "l"), ("GOOGLE_CLOUD_PROJECT", "p"), ("OTHER", "kept")])
        );
        assert_eq!(
            env_of(&before, &values("oauth-business", "", "g", "p", "l")),
            env(&[("AGY_AUTH_METHOD", "oauth-business"), ("GOOGLE_CLOUD_LOCATION", "l"), ("GOOGLE_CLOUD_PROJECT", "p"), ("OTHER", "kept")])
        );
        // What would keep a session from starting.
        assert_eq!(incomplete(&values("gemini-api-key", " ", "", "", "")), Some("missingGeminiApiKey"));
        assert_eq!(incomplete(&values("agent-platform", "", "", "p", "")), Some("missingAgentPlatformConfig"));
        assert_eq!(incomplete(&values("agent-platform", "", "g", "", "")), None);
        assert_eq!(incomplete(&values("oauth-business", "", "", "p", "")), Some("missingEnterpriseConfig"));
        assert_eq!(incomplete(&values("oauth-personal", "", "", "", "")), None);
        assert_eq!(METHODS.iter().filter(|method| browser_sign_in(method)).count(), 2);
        assert_eq!((size(512), size(176_128), size(5 * 1_048_576), size(3 * 1_073_741_824)), ("512 B".into(), "172.0 KB".into(), "5.0 MB".into(), "3.0 GB".into()));
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for method in METHODS {
            for group in ["methods", "methodHints"] {
                assert!(catalog.has(&format!("AcpAgentSettings.antigravity.{group}.{method}")), "{group}.{method}");
            }
        }
        for key in [
            "configDescription", "methodLabel", "geminiApiKeyLabel", "googleApiKeyLabel", "googleApiKeyHint", "gcpProjectLabel", "gcpLocationLabel", "missingGeminiApiKey", "missingAgentPlatformConfig",
            "missingEnterpriseConfig", "settingsFileHint", "syncSkipped", "save", "headless.title", "headless.description", "headless.start", "headless.saveFirst", "headless.step1", "headless.step2", "headless.copyLink",
            "headless.openLink", "headless.complete", "headless.cancel", "headless.signedIn", "headless.alreadySignedIn", "headless.failed", "headless.startFailed", "headless.credentialHint", "signOut.title",
            "signOut.description", "signOut.action", "signOut.done", "signOut.failed", "tempReclaimTitle", "tempReclaimHint", "tempReclaimScan", "tempReclaimDelete", "tempReclaimNone", "tempReclaimFound",
            "tempReclaimSkipped", "tempReclaimed", "tempReclaimSelectAll", "tempReclaimAgeHours", "tempReclaimConfirmTitle", "tempReclaimConfirmBody", "tempReclaimConfirmAction", "tempReclaimCancel",
        ] {
            assert!(catalog.has(&format!("AcpAgentSettings.antigravity.{key}")), "{key}");
        }
        for key in ["antigravitySaved", "saveAntigravityConfigFailed"] {
            assert!(catalog.has(&format!("AcpAgentSettings.toasts.{key}")), "{key}");
        }
        assert!(catalog.has("Native.agentConfig.asking"));
    }
}
