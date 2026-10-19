//! OpenClaw's part of the config page: the gateway it talks to.
//!
//! OpenClaw reaches its gateway at `OPENCLAW_GATEWAY_URL`, signs in to it
//! with `OPENCLAW_GATEWAY_TOKEN`, and may be pinned to a session with
//! `OPENCLAW_SESSION_KEY`; with none, it uses what its own config has
//! (`gateway.remote.url`) and a session of its own. Those three are kept in
//! the environment the application starts it with; a field left empty takes
//! its name out of it, and every other name is left as it was.
//!
//! The application's own config file for OpenClaw can name them too, in its
//! `env`, and what it names wins when OpenClaw is started. The form shows
//! that value then, as the web front end does, and says that it comes from
//! the file.
//!
//! The token is the user's own, shown masked, and not logged.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agent_env::{set_or_remove, Env};
use crate::agent_forms::Saved;
use crate::core::Core;
use crate::i18n::Catalog;

pub const URL: &str = "OPENCLAW_GATEWAY_URL";
pub const TOKEN: &str = "OPENCLAW_GATEWAY_TOKEN";
pub const SESSION: &str = "OPENCLAW_SESSION_KEY";
/// The three, in the order the form has them.
pub const NAMES: [&str; 3] = [URL, TOKEN, SESSION];

/// What the config file's `env` names, trimmed, without what is empty.
pub fn file_env(config: &str) -> Env {
    let Ok(config) = serde_json::from_str::<serde_json::Value>(config) else {
        return Env::new();
    };
    let Some(env) = config.get("env").and_then(|env| env.as_object()) else {
        return Env::new();
    };
    env.iter()
        .filter_map(|(name, value)| Some((name.trim().to_string(), value.as_str()?.trim().to_string())))
        .filter(|(name, value)| !name.is_empty() && !value.is_empty())
        .collect()
}

/// What OpenClaw is started with for each of the three, and whether the
/// config file is where it comes from.
pub fn values_of(env: &Env, config: &str) -> [(String, bool); 3] {
    let file = file_env(config);
    NAMES.map(|name| match file.get(name) {
        Some(value) => (value.clone(), true),
        None => (env.get(name).cloned().unwrap_or_default(), false),
    })
}

/// The environment after the form: each of the three as typed, or taken
/// out when empty. Every other name is left as it was.
pub fn env_of(before: &Env, values: [&str; 3]) -> Env {
    let mut env = before.clone();
    for (name, value) in NAMES.into_iter().zip(values) {
        set_or_remove(&mut env, name, value);
    }
    env
}

pub struct OpenClawForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The environment as it was read, which what is saved is made from.
    env: Env,
    inputs: [Entity<InputState>; 3],
    /// For each of the three, whether the config file names it.
    in_file: [bool; 3],
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for OpenClawForm {}

impl OpenClawForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let token = catalog.t("AcpAgentSettings.openClaw.gatewayTokenPlaceholder");
        let mut input = |placeholder: String, masked: bool, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder));
        Self {
            inputs: [input("wss://gateway-host:18789".into(), false, cx), input(token, true, cx), input("agent:main:main".into(), false, cx)],
            core,
            catalog,
            env: Env::new(),
            in_file: [false; 3],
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

    pub fn in_file(&self) -> [bool; 3] {
        self.in_file
    }

    /// Show what OpenClaw is started with: its environment, under what the config file names.
    pub fn set(&mut self, env: &Env, config: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.env = env.clone();
        let values = values_of(env, config);
        self.in_file = values.clone().map(|(_, in_file)| in_file);
        for (input, (value, _)) in self.inputs.iter().zip(values) {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.notify();
    }

    /// Write the three into the environment.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = self.inputs.clone().map(|input| input.read(cx).value().to_string());
        let env = env_of(&self.env, [&typed[0], &typed[1], &typed[2]]);
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_agent_env(AgentType::OpenClaw, env).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(()) => (this.t("toasts.openClawSaved"), false),
                    Err(error) => (format!("{}: {error}", this.t("toasts.saveOpenClawFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for OpenClawForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| self.t(&format!("openClaw.{key}"));
        let theme = cx.theme();
        let (muted, danger, success) = (theme.muted_foreground, theme.danger, theme.success);
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let from_file: SharedString = self.catalog.t("Native.agentConfig.setInConfigFile").into();
        let fields = [("openclaw-url", "Gateway URL", t("gatewayUrlHint")), ("openclaw-token", "Gateway Token", t("gatewayTokenHint")), ("openclaw-session", "Session Key", t("sessionKeyHint"))]
            .into_iter()
            .zip(self.inputs.iter().zip(self.in_file))
            .map(|((id, name, hint), (input, in_file))| {
                v_flex()
                    .gap_1()
                    .child(label(name.into()))
                    .child(div().id(id).test_support().child(Input::new(input).small()))
                    .child(label(hint))
                    .when(in_file, |field| field.child(label(from_file.clone())))
            });
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("gatewayConfig")))
            .child(label(t("gatewayDescription")))
            .children(fields)
            .child(h_flex().child(div().id("openclaw-save").test_support().child(
                Button::new("openclaw-save-button").primary().small().label(self.t("actions.saveOpenClawConfig")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().id("openclaw-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
    }
}

#[cfg(test)]
mod tests {
    use super::{env_of, file_env, values_of, SESSION, TOKEN, URL};
    use crate::agent_env::Env;

    #[test]
    fn the_file_wins_and_empty_takes_the_name_out() {
        let env: Env = [(URL, "wss://stored:1"), (TOKEN, "tok"), ("OTHER", "kept")].into_iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let config = r#"{"env":{"OPENCLAW_GATEWAY_URL":" wss://file:2 ","OPENCLAW_SESSION_KEY":"","N":3}}"#;
        assert_eq!(file_env(config).len(), 1);
        assert!(file_env("nonsense").is_empty() && file_env(r#"{"env":[]}"#).is_empty());
        let [url, token, session] = values_of(&env, config);
        assert_eq!((url, token, session), (("wss://file:2".into(), true), ("tok".into(), false), (String::new(), false)));
        let after = env_of(&env, [" wss://typed:3 ", "", "agent:main:main"]);
        assert_eq!((after.get(URL).map(String::as_str), after.get(TOKEN), after.get(SESSION).map(String::as_str), after.get("OTHER").map(String::as_str)), (Some("wss://typed:3"), None, Some("agent:main:main"), Some("kept")));
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for key in ["gatewayConfig", "gatewayDescription", "gatewayUrlHint", "gatewayTokenPlaceholder", "gatewayTokenHint", "sessionKeyHint"] {
            assert!(catalog.has(&format!("AcpAgentSettings.openClaw.{key}")), "{key}");
        }
        for key in ["toasts.openClawSaved", "toasts.saveOpenClawFailed", "actions.saveOpenClawConfig"] {
            assert!(catalog.has(&format!("AcpAgentSettings.{key}")), "{key}");
        }
        assert!(catalog.has("Native.agentConfig.setInConfigFile"));
    }
}
