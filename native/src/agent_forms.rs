//! The forms of the config page for Grok and Cursor: settings the core
//! knows how to merge into their own files, as their panels on the web
//! front end send them.
//!
//! - **Grok** (`~/.grok/config.toml`): when it asks before it acts, how hard
//!   it reasons, when it compacts a conversation, and how it signs in. A
//!   `grok login` account or a key of its own (`XAI_API_KEY`, kept in the
//!   environment the application starts it with) need nothing in the file;
//!   an endpoint of one's own is a `[model.<id>]` block the core writes and
//!   makes the default, with its address, key, API and context. Every
//!   setting is sent each time, as the web front end sends them: one that is
//!   not set takes its key out of the file. The core merges them into the
//!   file as it is on disk, its comments kept. How it signs in is recorded
//!   in the environment too (`GROK_AUTH_MODE`); signing in through the
//!   account takes the key out of it, which would otherwise win.
//! - **Cursor** (`~/.cursor/cli-config.json`, shared with the CLI's own
//!   `/config`): whether its sandbox is on, and the rules of what it may
//!   and may not do without asking, a rule a line. Only those keys change.
//!
//! The keys typed here are the user's own, shown masked, and not logged.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::acp::types::{CursorSettings, CursorStructuredConfig, GrokSettings, GrokStructuredConfig};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agent_env::Env;
use crate::core::Core;
use crate::i18n::Catalog;

/// Something was written: the page reads the agent's config again.
pub struct Saved;

/// A command of an agent's own (an interactive setup) to be run in one of
/// the application's terminals.
pub struct RunInTerminal(pub String);

/// Grok's ways of asking before it acts, and the catalog's names for them.
pub const PERMISSIONS: [(&str, &str); 4] = [("default", "permissionDefault"), ("acceptEdits", "permissionAcceptEdits"), ("auto", "permissionAuto"), ("bypassPermissions", "permissionAlwaysApprove")];
/// How hard Grok reasons.
pub const EFFORTS: [(&str, &str); 4] = [("low", "effortLow"), ("medium", "effortMedium"), ("high", "effortHigh"), ("xhigh", "effortXhigh")];
/// The APIs an endpoint of one's own speaks.
pub const BACKENDS: [(&str, &str); 3] = [("responses", "backendResponses"), ("chat_completions", "backendChatCompletions"), ("messages", "backendMessages")];

const GROK_KEY: &str = "XAI_API_KEY";
const GROK_AUTH: &str = "GROK_AUTH_MODE";
/// What signs in to a Grok account, shown to be typed in a terminal.
pub const GROK_LOGIN: &str = "grok login";

/// How Grok signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrokAuth {
    /// An account, through `grok login`.
    Account,
    /// A key of its own.
    ApiKey,
    /// An endpoint of one's own.
    Endpoint,
}

impl GrokAuth {
    pub const ALL: [GrokAuth; 3] = [GrokAuth::Account, GrokAuth::ApiKey, GrokAuth::Endpoint];

    fn wire(self) -> &'static str {
        match self {
            GrokAuth::Account => "subscription",
            GrokAuth::ApiKey => "api_key",
            GrokAuth::Endpoint => "custom",
        }
    }

    /// The catalog's name for it, under `AcpAgentSettings`.
    pub fn label(self) -> &'static str {
        match self {
            GrokAuth::Account => "authModeOfficialSubscription",
            GrokAuth::ApiKey => "grok.authModeApiKey",
            GrokAuth::Endpoint => "grok.authModeCustom",
        }
    }
}

/// How Grok signs in, as the web front end works it out: what the
/// environment records, else an endpoint of one's own where the file has
/// one, else a key where one is set, else the account.
pub fn grok_auth_of(env: &Env, endpoint: bool) -> GrokAuth {
    match env.get(GROK_AUTH).map(|mode| mode.trim()) {
        Some("subscription") => GrokAuth::Account,
        Some("api_key") => GrokAuth::ApiKey,
        Some("custom") => GrokAuth::Endpoint,
        _ if endpoint => GrokAuth::Endpoint,
        _ if env.get(GROK_KEY).is_some_and(|key| !key.trim().is_empty()) => GrokAuth::ApiKey,
        _ => GrokAuth::Account,
    }
}

/// Grok's environment after the form: how it signs in recorded, and its key
/// written for a key of its own, taken out for the account (where it would
/// win over it), and left as it is for an endpoint of one's own.
pub fn grok_env(before: &Env, auth: GrokAuth, key: &str) -> Env {
    let mut env = before.clone();
    env.insert(GROK_AUTH.to_string(), auth.wire().to_string());
    match (auth, key.trim()) {
        (GrokAuth::Account, _) | (GrokAuth::ApiKey, "") => drop(env.remove(GROK_KEY)),
        (GrokAuth::ApiKey, key) => drop(env.insert(GROK_KEY.to_string(), key.to_string())),
        (GrokAuth::Endpoint, _) => {}
    }
    env
}

/// What Grok's form holds, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrokChoices {
    pub permission: Option<String>,
    pub effort: Option<String>,
    /// Only for an endpoint of one's own.
    pub model: String,
    pub address: String,
    pub key: String,
    pub backend: Option<String>,
    pub context: String,
    pub compact: String,
}

/// The settings sent for Grok's file, as the web front end builds them:
/// every one of them, a `None` taking its key out. The endpoint's block is
/// there only for an endpoint of one's own with a model named; a context
/// that is not a positive number is none, and the threshold is held to 0–100.
pub fn grok_structured(auth: GrokAuth, choices: &GrokChoices) -> GrokStructuredConfig {
    let model = Some(choices.model.trim()).filter(|model| auth == GrokAuth::Endpoint && !model.is_empty()).map(str::to_string);
    let given = |text: &str| Some(text.trim()).filter(|text| model.is_some() && !text.is_empty()).map(str::to_string);
    GrokStructuredConfig {
        permission_mode: choices.permission.clone(),
        default_reasoning_effort: choices.effort.clone(),
        custom_base_url: given(&choices.address),
        custom_api_key: given(&choices.key),
        custom_api_backend: model.as_ref().map(|_| choices.backend.clone().unwrap_or_else(|| BACKENDS[0].0.to_string())),
        custom_context_window: model.as_ref().and_then(|_| choices.context.trim().parse::<i64>().ok()).filter(|context| *context > 0),
        auto_compact_threshold_percent: choices.compact.trim().parse::<i64>().ok().map(|percent| percent.clamp(0, 100)),
        custom_model_id: model,
    }
}

/// Rules as Cursor's file lists them, from text with one a line.
pub fn rules_of(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|rule| !rule.is_empty()).map(str::to_string).collect()
}

pub struct GrokForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The environment as it was read, which what is saved is made from.
    env: Env,
    auth: GrokAuth,
    permission: Option<String>,
    effort: Option<String>,
    backend: Option<String>,
    key: Entity<InputState>,
    model: Entity<InputState>,
    address: Entity<InputState>,
    model_key: Entity<InputState>,
    context: Entity<InputState>,
    compact: Entity<InputState>,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for GrokForm {}

impl GrokForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = |key: &str| catalog.t(&format!("AcpAgentSettings.grok.{key}"));
        let mut input = |placeholder: String, masked: bool, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder));
        Self {
            key: input("xai-...".into(), true, cx),
            model: input(t("customModelIdPlaceholder"), false, cx),
            address: input(t("customBaseUrlPlaceholder"), false, cx),
            model_key: input(String::new(), true, cx),
            context: input("131072".into(), false, cx),
            compact: input("85".into(), false, cx),
            core,
            catalog,
            env: Env::new(),
            auth: GrokAuth::Account,
            permission: None,
            effort: None,
            backend: None,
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

    pub fn auth(&self) -> GrokAuth {
        self.auth
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Show Grok's settings as its file has them, and its environment.
    pub fn set(&mut self, settings: &GrokSettings, env: &Env, window: &mut Window, cx: &mut Context<Self>) {
        self.env = env.clone();
        self.auth = grok_auth_of(env, settings.custom_model_id.is_some());
        self.permission = settings.permission_mode.clone();
        self.effort = settings.default_reasoning_effort.clone();
        self.backend = settings.custom_api_backend.clone();
        let number = |number: Option<i64>| number.map(|number| number.to_string()).unwrap_or_default();
        for (input, value) in [
            (&self.key, env.get(GROK_KEY).cloned().unwrap_or_default()),
            (&self.model, settings.custom_model_id.clone().unwrap_or_default()),
            (&self.address, settings.custom_base_url.clone().unwrap_or_default()),
            (&self.model_key, settings.custom_api_key.clone().unwrap_or_default()),
            (&self.context, number(settings.custom_context_window)),
            (&self.compact, number(settings.auto_compact_threshold_percent)),
        ] {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.notify();
    }

    pub fn set_auth(&mut self, auth: GrokAuth, cx: &mut Context<Self>) {
        self.auth = auth;
        cx.notify();
    }

    pub fn set_permission(&mut self, permission: Option<&'static str>, cx: &mut Context<Self>) {
        self.permission = permission.map(str::to_string);
        cx.notify();
    }

    pub fn set_effort(&mut self, effort: Option<&'static str>, cx: &mut Context<Self>) {
        self.effort = effort.map(str::to_string);
        cx.notify();
    }

    pub fn set_backend(&mut self, backend: &'static str, cx: &mut Context<Self>) {
        self.backend = Some(backend.to_string());
        cx.notify();
    }

    /// What the form holds.
    pub fn choices(&self, cx: &App) -> GrokChoices {
        let typed = |input: &Entity<InputState>| input.read(cx).value().to_string();
        GrokChoices {
            permission: self.permission.clone(),
            effort: self.effort.clone(),
            model: typed(&self.model),
            address: typed(&self.address),
            key: typed(&self.model_key),
            backend: self.backend.clone(),
            context: typed(&self.context),
            compact: typed(&self.compact),
        }
    }

    /// Write what the form holds: Grok's file first, so that what it will
    /// not take fails before the key is touched, then its environment.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let structured = grok_structured(self.auth, &self.choices(cx));
        let env = grok_env(&self.env, self.auth, self.key.read(cx).value().as_ref());
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_grok(structured, env).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(()) => (this.t("toasts.grokSaved"), false),
                    Err(error) => (format!("{}: {error}", this.t("toasts.saveGrokNativeFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// A row of choices, one of them on; the first stands for none.
fn chips<T: Copy + 'static>(
    id: &'static str,
    choices: Vec<(T, SharedString)>,
    on: impl Fn(T) -> bool,
    disabled: bool,
    pick: impl Fn(&mut Window, &mut App, T) + Clone + 'static,
) -> impl IntoElement {
    h_flex().gap_1().flex_wrap().children(choices.into_iter().enumerate().map(move |(index, (choice, label))| {
        let chosen = on(choice);
        let pick = pick.clone();
        div().id((id, index)).test_support().child(
            Button::new((SharedString::from(format!("{id}-button")), index))
                .xsmall()
                .selected(chosen)
                .when(chosen, |button| button.outline())
                .when(!chosen, |button| button.ghost())
                .label(label)
                .disabled(disabled)
                .on_click(move |_, window, cx| pick(window, cx, choice)),
        )
    }))
}

impl Render for GrokForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger, success, mono) = (theme.muted_foreground, theme.danger, theme.success, theme.mono_font_family.clone());
        let view = cx.entity().downgrade();
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let field = |id: &'static str, name: &str, input: &Entity<InputState>| v_flex().gap_1().child(label(self.t(name))).child(div().id(id).test_support().child(Input::new(input).small()));
        let unset = self.t("grok.optionDefault");
        let permissions = std::iter::once((None, unset.clone())).chain(PERMISSIONS.into_iter().map(|(wire, name)| (Some(wire), self.t(&format!("grok.{name}"))))).collect();
        let efforts = std::iter::once((None, unset)).chain(EFFORTS.into_iter().map(|(wire, name)| (Some(wire), self.t(&format!("grok.{name}"))))).collect();
        let (permission, effort) = (self.permission.clone(), self.effort.clone());
        let pick_permission = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App, choice: Option<&'static str>| drop(view.update(cx, |this, cx| this.set_permission(choice, cx)))
        };
        let pick_effort = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App, choice: Option<&'static str>| drop(view.update(cx, |this, cx| this.set_effort(choice, cx)))
        };
        let pick_auth = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App, choice: GrokAuth| drop(view.update(cx, |this, cx| this.set_auth(choice, cx)))
        };
        let pick_backend = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App, choice: &'static str| drop(view.update(cx, |this, cx| this.set_backend(choice, cx)))
        };
        let auths = GrokAuth::ALL.into_iter().map(|auth| (auth, self.t(auth.label()))).collect();
        let backend = self.backend.clone().unwrap_or_else(|| BACKENDS[0].0.to_string());
        let backends = BACKENDS.into_iter().map(|(wire, name)| (wire, self.t(&format!("grok.{name}")))).collect();
        let has_key = self.env.get(GROK_KEY).is_some_and(|key| !key.trim().is_empty());
        let auth_part = match self.auth {
            GrokAuth::Account => v_flex()
                .gap_1()
                .child(label(self.t("grok.subscriptionHint")))
                .child(label(self.t("grok.loginHint")))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().font_family(mono.clone()).child(GROK_LOGIN))
                        .child(div().id("grok-login-copy").test_support().child(Button::new("grok-login-copy-button").ghost().xsmall().label(self.t("grok.copyCommand")).on_click(cx.listener(|this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(GROK_LOGIN.to_string()));
                            this.said = Some((this.t("grok.commandCopied"), false));
                            cx.notify();
                        })))),
                ),
            GrokAuth::ApiKey => v_flex()
                .gap_1()
                .child(field("grok-key", "grok.authModeApiKey", &self.key))
                .child(label(self.t("grok.authModeApiKeyHint")))
                .child(div().text_xs().text_color(if has_key { success } else { muted }).child(self.t(if has_key { "grok.authKeyConfigured" } else { "grok.authKeyMissing" }))),
            GrokAuth::Endpoint => v_flex()
                .gap_1()
                .child(label(self.t("grok.authModeCustomHint")))
                .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("grok.customModelTitle")))
                .child(label(self.t("grok.customModelHint")))
                .child(field("grok-model", "grok.customModelIdLabel", &self.model))
                .child(label(self.t("grok.customModelIdHint")))
                .child(field("grok-address", "grok.customBaseUrlLabel", &self.address))
                .child(label(self.t("grok.customApiBackendLabel")))
                .child(chips("grok-backend", backends, move |choice| choice == backend, self.busy, pick_backend))
                .child(field("grok-model-key", "grok.customApiKeyLabel", &self.model_key))
                .child(label(self.t("grok.customApiKeyHint")))
                .child(field("grok-context", "grok.customContextWindowLabel", &self.context))
                .child(label(self.t("grok.customContextWindowHint"))),
        };
        let auth = self.auth;
        v_flex()
            .gap_2()
            .child(label(self.t("grok.configDescription")))
            .child(label(self.t("grok.permissionModeLabel")))
            .child(chips("grok-permission", permissions, move |choice: Option<&str>| choice == permission.as_deref(), self.busy, pick_permission))
            .child(label(self.t("grok.reasoningEffortLabel")))
            .child(chips("grok-effort", efforts, move |choice: Option<&str>| choice == effort.as_deref(), self.busy, pick_effort))
            .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("grok.authTitle")))
            .child(chips("grok-auth", auths, move |choice| choice == auth, self.busy, pick_auth))
            .child(auth_part)
            .child(field("grok-compact", "grok.autoCompactLabel", &self.compact))
            .child(label(self.t("grok.autoCompactHint")))
            .child(h_flex().child(div().id("grok-save").test_support().child(
                Button::new("grok-save-button").primary().small().label(self.t("actions.saveConfigManagement")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { danger } else { success }).child(said)))
    }
}

/// Cursor's sandbox: as the CLI decides, on, or off.
pub const SANDBOX: [(Option<&str>, &str); 3] = [(None, "optionDefault"), (Some("enabled"), "sandboxEnabled"), (Some("disabled"), "sandboxDisabled")];

pub struct CursorForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    sandbox: Option<String>,
    allow: Entity<TextareaState>,
    deny: Entity<TextareaState>,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for CursorForm {}

impl CursorForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut rules = |cx: &mut Context<Self>| cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10).placeholder("Shell(ls)"));
        Self { allow: rules(cx), deny: rules(cx), core, catalog, sandbox: None, busy: false, said: None }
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

    /// Show Cursor's settings as its file has them.
    pub fn set(&mut self, settings: &CursorSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.sandbox = settings.sandbox_mode.clone();
        self.allow.update(cx, |state, cx| state.set_value(settings.permissions_allow.join("\n"), window, cx));
        self.deny.update(cx, |state, cx| state.set_value(settings.permissions_deny.join("\n"), window, cx));
        cx.notify();
    }

    pub fn set_sandbox(&mut self, sandbox: Option<&'static str>, cx: &mut Context<Self>) {
        self.sandbox = sandbox.map(str::to_string);
        cx.notify();
    }

    /// Write the sandbox and the rules into Cursor's file. The sandbox as the
    /// CLI decides is the key taken out.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let structured = CursorStructuredConfig {
            sandbox_mode: Some(self.sandbox.clone().unwrap_or_default()),
            permissions_allow: Some(rules_of(self.allow.read(cx).value().as_ref())),
            permissions_deny: Some(rules_of(self.deny.read(cx).value().as_ref())),
        };
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_cursor(structured).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(_) => (this.t("toasts.cursorSaved"), false),
                    Err(error) => (format!("{}: {error}", this.t("toasts.saveCursorConfigFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for CursorForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger, success) = (theme.muted_foreground, theme.danger, theme.success);
        let view = cx.entity().downgrade();
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let sandbox = self.sandbox.clone();
        let choices = SANDBOX.into_iter().map(|(wire, name)| (wire, self.t(&format!("cursor.{name}")))).collect();
        let pick = move |_: &mut Window, cx: &mut App, choice: Option<&'static str>| drop(view.update(cx, |this, cx| this.set_sandbox(choice, cx)));
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("cursor.permissionsTitle")))
            .child(label(self.t("cursor.permissionsDescription")))
            .child(label(self.t("cursor.sandboxLabel")))
            .child(chips("cursor-sandbox", choices, move |choice: Option<&str>| choice == sandbox.as_deref(), self.busy, pick))
            .child(label(self.t("cursor.allowRulesLabel")))
            .child(div().id("cursor-allow").test_support().child(Textarea::new(&self.allow)))
            .child(label(self.t("cursor.denyRulesLabel")))
            .child(div().id("cursor-deny").test_support().child(Textarea::new(&self.deny)))
            .child(label(self.t("cursor.rulesSyntaxHint")))
            .child(h_flex().child(div().id("cursor-save").test_support().child(
                Button::new("cursor-save-button").primary().small().label(self.t("cursor.saveConfig")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { danger } else { success }).child(said)))
    }
}

#[cfg(test)]
mod tests {
    use super::{grok_auth_of, grok_env, grok_structured, rules_of, GrokAuth, GrokChoices, BACKENDS, EFFORTS, PERMISSIONS, SANDBOX};
    use crate::agent_env::Env;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[test]
    fn how_grok_signs_in_is_read_and_written_as_the_web_front_end_does() {
        assert_eq!(grok_auth_of(&env(&[]), false), GrokAuth::Account);
        assert_eq!(grok_auth_of(&env(&[("XAI_API_KEY", "xai-1")]), false), GrokAuth::ApiKey);
        assert_eq!(grok_auth_of(&env(&[("XAI_API_KEY", "xai-1")]), true), GrokAuth::Endpoint);
        // What the environment records wins.
        assert_eq!(grok_auth_of(&env(&[("GROK_AUTH_MODE", "subscription"), ("XAI_API_KEY", "xai-1")]), true), GrokAuth::Account);
        assert_eq!(grok_auth_of(&env(&[("GROK_AUTH_MODE", "custom")]), false), GrokAuth::Endpoint);

        let before = env(&[("XAI_API_KEY", "old"), ("OTHER", "kept")]);
        assert_eq!(grok_env(&before, GrokAuth::Account, "ignored"), env(&[("GROK_AUTH_MODE", "subscription"), ("OTHER", "kept")]));
        assert_eq!(grok_env(&before, GrokAuth::ApiKey, " new "), env(&[("GROK_AUTH_MODE", "api_key"), ("OTHER", "kept"), ("XAI_API_KEY", "new")]));
        assert_eq!(grok_env(&before, GrokAuth::ApiKey, ""), env(&[("GROK_AUTH_MODE", "api_key"), ("OTHER", "kept")]));
        assert_eq!(grok_env(&before, GrokAuth::Endpoint, ""), env(&[("GROK_AUTH_MODE", "custom"), ("OTHER", "kept"), ("XAI_API_KEY", "old")]));
    }

    #[test]
    fn groks_settings_are_all_sent_and_the_endpoint_only_with_a_model() {
        let choices = GrokChoices {
            permission: Some("acceptEdits".into()),
            effort: None,
            model: " my-grok ".into(),
            address: " https://gw.example/v1 ".into(),
            key: "".into(),
            backend: None,
            context: "-5".into(),
            compact: "150".into(),
        };
        let sent = grok_structured(GrokAuth::Endpoint, &choices);
        assert_eq!((sent.permission_mode.as_deref(), sent.default_reasoning_effort.as_deref()), (Some("acceptEdits"), None));
        assert_eq!((sent.custom_model_id.as_deref(), sent.custom_base_url.as_deref(), sent.custom_api_key.as_deref()), (Some("my-grok"), Some("https://gw.example/v1"), None));
        // The API defaults to Responses; a context that is not positive is none; the threshold is held to 100.
        assert_eq!((sent.custom_api_backend.as_deref(), sent.custom_context_window, sent.auto_compact_threshold_percent), (Some("responses"), None, Some(100)));
        // Not signing in through an endpoint: none of its block is sent, which takes it out.
        let account = grok_structured(GrokAuth::ApiKey, &choices);
        assert_eq!((account.custom_model_id, account.custom_base_url, account.custom_api_backend), (None, None, None));
        assert_eq!(account.permission_mode.as_deref(), Some("acceptEdits"));
        // No model named: no block either.
        let unnamed = grok_structured(GrokAuth::Endpoint, &GrokChoices { model: " ".into(), ..choices.clone() });
        assert_eq!((unnamed.custom_model_id, unnamed.custom_api_backend), (None, None));
        assert_eq!(grok_structured(GrokAuth::Account, &GrokChoices { compact: "".into(), ..choices }).auto_compact_threshold_percent, None);
        assert_eq!(rules_of("Shell(ls)\n\n  Read(src/**)  \n"), ["Shell(ls)", "Read(src/**)"]);
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        let grok = PERMISSIONS.iter().chain(&EFFORTS).chain(&BACKENDS).map(|(_, name)| *name);
        for name in grok.chain([
            "configDescription", "permissionModeLabel", "reasoningEffortLabel", "optionDefault", "authTitle", "authModeApiKey", "authModeApiKeyHint", "authModeCustom", "authModeCustomHint", "subscriptionHint", "loginHint",
            "copyCommand", "commandCopied", "authKeyConfigured", "authKeyMissing", "customModelTitle", "customModelHint", "customModelIdLabel", "customModelIdHint", "customBaseUrlLabel", "customApiBackendLabel",
            "customApiKeyLabel", "customApiKeyHint", "customContextWindowLabel", "customContextWindowHint", "autoCompactLabel", "autoCompactHint",
        ]) {
            assert!(catalog.has(&format!("AcpAgentSettings.grok.{name}")), "{name}");
        }
        for name in SANDBOX.iter().map(|(_, name)| *name).chain(["permissionsTitle", "permissionsDescription", "sandboxLabel", "allowRulesLabel", "denyRulesLabel", "rulesSyntaxHint", "saveConfig"]) {
            assert!(catalog.has(&format!("AcpAgentSettings.cursor.{name}")), "{name}");
        }
        for key in ["authModeOfficialSubscription", "toasts.grokSaved", "toasts.saveGrokNativeFailed", "toasts.cursorSaved", "toasts.saveCursorConfigFailed"] {
            assert!(catalog.has(&format!("AcpAgentSettings.{key}")), "{key}");
        }
    }
}
