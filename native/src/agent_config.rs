//! An agent's own config file, read and changed on the settings page.
//!
//! Each agent keeps its settings in a file of its own, in a form of its
//! own: JSON for Claude Code, Gemini, Cursor and Qoder, TOML for Codex and
//! Grok. This shows the file as text, and writes back what it is changed
//! to through the core, which checks that the text is what the file has to
//! be before it writes anything. How it is written is the core's as well:
//!
//! - Claude Code's and Gemini's are **merged** into the file. A key that is
//!   not in what was typed any more would be left in the file by that, so
//!   what is sent is the text with a null for every key that was taken out
//!   (`patch_between`): the core's merge takes a null to mean "remove".
//! - The others are written **whole**, as typed.
//!
//! For Codex, the two settings that are asked about most are also there
//! as switches: when it asks before it runs a command, and how far its
//! sandbox lets it reach. The core merges those into the file as it is on
//! disk at that moment, so nothing typed in the box is needed for them.
//!
//! A config file can hold a key or a token. What is shown is the user's
//! own file, at the user's asking; none of it is logged.
//!
//! Nothing is read until an agent is chosen.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// The form a config file is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Toml,
}

/// How what is typed gets into the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writing {
    /// Merged into what the file holds.
    Merged,
    /// In place of what the file holds.
    Whole,
}

/// Whether this page changes an agent's config file, and if so, the form
/// the file is in and how the core writes it.
pub fn edited(agent: AgentType) -> Option<(Format, Writing)> {
    match agent {
        AgentType::ClaudeCode | AgentType::Gemini => Some((Format::Json, Writing::Merged)),
        AgentType::Cursor | AgentType::Qoder => Some((Format::Json, Writing::Whole)),
        AgentType::Codex | AgentType::Grok => Some((Format::Toml, Writing::Whole)),
        _ => None,
    }
}

/// Codex's two settings that have switches of their own, as its file has them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sandbox {
    /// When it asks before running a command: one of [`APPROVALS`], or not set.
    pub approval: Option<String>,
    /// How far its sandbox lets it reach: one of [`MODES`], or not set.
    pub mode: Option<String>,
    /// With a workspace it may write in: whether it may use the network there.
    pub network: bool,
}

/// An agent's config as the page shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentConfig {
    /// Where the file is, where the core says.
    pub path: Option<String>,
    /// The file's text. Empty when there is no file yet.
    pub text: String,
    pub sandbox: Option<Sandbox>,
}

/// Codex's choices of when it asks, by the names its file has them under.
pub const APPROVALS: [&str; 3] = ["on-request", "untrusted", "never"];
/// Codex's choices of how far its sandbox reaches.
pub const MODES: [&str; 3] = ["read-only", "workspace-write", "danger-full-access"];

/// What is sent to be merged, so that the file ends up as `after`: `after`
/// itself, with a null (the merge's word for "remove") for every key
/// `before` has that `after` has not, at every depth.
pub fn patch_between(before: &serde_json::Value, after: &serde_json::Value) -> serde_json::Value {
    match (before, after) {
        (serde_json::Value::Object(before), serde_json::Value::Object(after)) => {
            let mut patch = serde_json::Map::new();
            for (key, value) in after {
                patch.insert(key.clone(), before.get(key).map_or_else(|| value.clone(), |was| patch_between(was, value)));
            }
            for key in before.keys().filter(|key| !after.contains_key(*key)) {
                patch.insert(key.clone(), serde_json::Value::Null);
            }
            serde_json::Value::Object(patch)
        }
        _ => after.clone(),
    }
}

/// Why text is not what a config file of this form has to be, in the
/// words of whatever read it; `None` when it is.
pub fn fault(format: Format, text: &str) -> Option<String> {
    match format {
        Format::Json => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(value) if value.is_object() => None,
            Ok(_) => Some("the file has to be a JSON object".to_string()),
            Err(error) => Some(error.to_string()),
        },
        // What TOML is, the core says when it is handed the text.
        Format::Toml => None,
    }
}

pub struct AgentConfigView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The agents whose config can be changed here, with the names they are shown under.
    agents: Vec<(AgentType, SharedString)>,
    agent: Option<AgentType>,
    config: Option<AgentConfig>,
    failure: Option<SharedString>,
    editor: Entity<TextareaState>,
    busy: bool,
    said: Option<(SharedString, bool)>,
    window: AnyWindowHandle,
    /// Each reading, so that an older one that ends later does not write over a newer.
    loads: usize,
}

impl AgentConfigView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, agents: Vec<(AgentType, SharedString)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| TextareaState::new(window, cx).auto_grow(10, 28));
        Self { core, catalog, agents: agents.into_iter().filter(|(agent, _)| edited(*agent).is_some()).collect(), agent: None, config: None, failure: None, editor, busy: false, said: None, window: window.window_handle(), loads: 0 }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    /// The agents there are to choose from have changed.
    pub fn set_agents(&mut self, agents: Vec<(AgentType, SharedString)>, cx: &mut Context<Self>) {
        self.agents = agents.into_iter().filter(|(agent, _)| edited(*agent).is_some()).collect();
        cx.notify();
    }

    pub fn agents(&self) -> Vec<AgentType> {
        self.agents.iter().map(|(agent, _)| *agent).collect()
    }

    pub fn agent(&self) -> Option<AgentType> {
        self.agent
    }

    pub fn config(&self) -> Option<&AgentConfig> {
        self.config.as_ref()
    }

    pub fn is_settled(&self) -> bool {
        !self.busy && (self.agent.is_none() || self.config.is_some() || self.failure.is_some())
    }

    pub fn failure(&self) -> Option<String> {
        self.failure.as_ref().map(|why| why.to_string())
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    /// What is in the box.
    pub fn typed(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// Show an agent's config, or with the agent that is shown, put it away.
    pub fn choose(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        if self.agent == Some(agent) {
            (self.agent, self.config, self.failure, self.said) = (None, None, None, None);
            cx.notify();
            return;
        }
        self.agent = Some(agent);
        self.said = None;
        self.reload(cx);
    }

    /// Read the chosen agent's config again, as the file has it now.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = self.agent else { return };
        self.loads += 1;
        let load = self.loads;
        (self.config, self.failure) = (None, None);
        let (core, window) = (self.core.clone(), self.window);
        let read = self.core.spawn(async move { core.agent_config(agent).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.loads != load {
                        return;
                    }
                    match read {
                        Ok(config) => {
                            this.editor.update(cx, |state, cx| state.set_value(config.text.clone(), window, cx));
                            this.config = Some(config);
                        }
                        Err(error) => this.failure = Some(error.into()),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Write what is in the box into the agent's file.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(agent), Some(config), false) = (self.agent, self.config.as_ref(), self.busy) else { return };
        let Some((format, _)) = edited(agent) else { return };
        let (typed, before) = (self.typed(cx), config.text.clone());
        if let Some(fault) = fault(format, &typed) {
            self.said = Some((format!("{}: {fault}", self.catalog.t("AcpAgentSettings.toasts.saveConfigManagementFailed")).into(), true));
            cx.notify();
            return;
        }
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.save_agent_config(agent, typed, before).await });
        self.after(written, cx);
    }

    /// When Codex asks before it runs a command: one of [`APPROVALS`], or with `None` whatever Codex does by itself.
    pub fn set_approval(&mut self, approval: Option<&'static str>, cx: &mut Context<Self>) {
        if self.agent != Some(AgentType::Codex) || self.busy {
            return;
        }
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_codex_sandbox(Some(approval.map(str::to_string)), None, None).await });
        self.after(written, cx);
    }

    /// How far Codex's sandbox lets it reach: one of [`MODES`], or with `None` whatever Codex does by itself.
    pub fn set_mode(&mut self, mode: Option<&'static str>, cx: &mut Context<Self>) {
        if self.agent != Some(AgentType::Codex) || self.busy {
            return;
        }
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_codex_sandbox(None, Some(mode.map(str::to_string)), None).await });
        self.after(written, cx);
    }

    /// Whether Codex may use the network in a workspace it may write in.
    pub fn toggle_network(&mut self, cx: &mut Context<Self>) {
        let Some(network) = self.config.as_ref().and_then(|config| config.sandbox.as_ref()).map(|sandbox| sandbox.network).filter(|_| !self.busy) else { return };
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_codex_sandbox(None, None, Some(!network)).await });
        self.after(written, cx);
    }

    /// What was written is said, with how many sessions still run on what
    /// they were started with, and the file is read again: what it holds
    /// now is what is shown.
    fn after(&mut self, written: tokio::task::JoinHandle<Result<usize, String>>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match written {
                    Ok(stale) => {
                        let saved = this.catalog.t("AcpAgentSettings.toasts.configSaved");
                        let hint = this.catalog.t("AcpAgentSettings.toasts.configSavedHint");
                        this.reload(cx);
                        this.said = Some((if stale > 0 { format!("{saved} · {hint}").into() } else { saved.into() }, false));
                    }
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t("AcpAgentSettings.toasts.saveConfigManagementFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_sandbox(&self, sandbox: &Sandbox, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("AcpAgentSettings.codex.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let chip = |id: SharedString, on: bool, name: SharedString| Button::new(id).xsmall().selected(on).when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(name).disabled(self.busy);
        // The catalog says each choice with what it means after a dash: the chip takes the name.
        let short = |words: SharedString| -> SharedString { words.split(" — ").next().unwrap_or_default().split('（').next().unwrap_or_default().trim().to_string().into() };
        let approvals = std::iter::once(None).chain(APPROVALS.into_iter().map(Some)).enumerate().map(|(index, choice)| {
            let on = sandbox.approval.as_deref() == choice;
            let name = short(choice.map_or_else(|| t("approvalPolicyUnset"), |choice| t(&format!("approvalPolicy_{choice}"))));
            div().id(("codex-approval", index)).test_support().child(chip(SharedString::from(format!("codex-approval-button-{index}")), on, name).on_click(cx.listener(move |this, _, _, cx| this.set_approval(choice, cx))))
        });
        let modes = std::iter::once(None).chain(MODES.into_iter().map(Some)).enumerate().map(|(index, choice)| {
            let on = sandbox.mode.as_deref() == choice;
            let name = short(choice.map_or_else(|| t("sandboxModeUnset"), |choice| t(&format!("sandboxMode_{choice}"))));
            div().id(("codex-mode", index)).test_support().child(chip(SharedString::from(format!("codex-mode-button-{index}")), on, name).on_click(cx.listener(move |this, _, _, cx| this.set_mode(choice, cx))))
        });
        // What the choice that is made means, in the catalog's own line for it.
        let meaning: SharedString = sandbox.approval.as_deref().filter(|approval| APPROVALS.contains(approval)).map_or_else(|| t("approvalPolicyUnset"), |approval| t(&format!("approvalPolicy_{approval}")));
        v_flex()
            .gap_1()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("sandboxGroupTitle")))
            .child(div().text_xs().text_color(muted).child(t("approvalPolicyLabel")))
            .child(h_flex().gap_1().flex_wrap().children(approvals))
            .child(div().text_xs().text_color(muted).child(meaning))
            .child(div().text_xs().text_color(muted).child(t("sandboxModeLabel")))
            .child(h_flex().gap_1().flex_wrap().children(modes))
            .when(sandbox.mode.as_deref() == Some("workspace-write"), |group| {
                group.child(
                    h_flex()
                        .id("codex-network")
                        .test_support()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_network(cx)))
                        .child(div().flex_none().child(if sandbox.network { "☑" } else { "☐" }))
                        .child(SharedString::from(self.catalog.t("Native.agentConfig.network"))),
                )
            })
    }
}

impl Render for AgentConfigView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Codex's switches first: drawing them takes the context whole.
        let sandbox = self.config.as_ref().and_then(|config| config.sandbox.clone()).map(|sandbox| self.render_sandbox(&sandbox, cx).into_any_element());
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("AcpAgentSettings.{key}")).into() };
        let own = |key: &str| -> SharedString { self.catalog.t(&format!("Native.agentConfig.{key}")).into() };
        let theme = cx.theme();
        let (muted, danger, success, mono) = (theme.muted_foreground, theme.danger, theme.success, theme.mono_font_family.clone());
        let agents = self.agents.iter().enumerate().map(|(index, (agent, name))| {
            let (agent, on) = (*agent, self.agent == Some(*agent));
            div().id(("agent-config", index)).test_support().child(
                Button::new(("agent-config-button", index))
                    .xsmall()
                    .selected(on)
                    .when(on, |button| button.outline())
                    .when(!on, |button| button.ghost())
                    .label(name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(agent, cx))),
            )
        });
        let shown = self.agent.zip(self.config.as_ref()).and_then(|(agent, config)| Some((agent, config, edited(agent)?)));
        let file = shown.map(|(agent, config, (format, writing))| {
            let label = match (agent, format) {
                (AgentType::Codex, _) => t("codex.configTomlNative"),
                (AgentType::Grok, _) => t("grok.configTomlNative"),
                _ => t("nativeJsonConfig"),
            };
            v_flex()
                .gap_1()
                .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(label))
                .children(config.path.clone().map(|path| div().text_xs().text_color(muted).font_family(mono.clone()).child(SharedString::from(path))))
                .child(div().id("agent-config-text").test_support().font_family(mono.clone()).child(Textarea::new(&self.editor)))
                .child(div().text_xs().text_color(muted).child(own(if writing == Writing::Merged { "merged" } else { "whole" })))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().id("agent-config-save").test_support().child(
                            Button::new("agent-config-save-button").primary().small().label(t("actions.saveConfigManagement")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                        ))
                        .child(div().id("agent-config-reload").test_support().child(
                            Button::new("agent-config-reload-button").ghost().small().label(own("reload")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                        )),
                )
        });
        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(t("configManagement")))
            .child(div().text_xs().text_color(muted).child(own("description")))
            .child(h_flex().gap_1().flex_wrap().children(agents))
            .when(self.agent.is_some() && self.config.is_none() && self.failure.is_none(), |page| page.child(div().text_xs().text_color(muted).child(own("reading"))))
            .children(self.failure.clone().map(|why| div().id("agent-config-failure").test_support().text_xs().text_color(danger).child(why)))
            .children(sandbox)
            .children(file)
            .children(self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { danger } else { success }).child(said)))
    }
}

#[cfg(test)]
mod tests {
    use codeg_lib::models::AgentType;
    use serde_json::json;

    use super::{edited, fault, patch_between, Format, Writing, APPROVALS, MODES};

    #[test]
    fn what_was_taken_out_of_the_text_is_taken_out_of_the_file() {
        let before = json!({ "model": "opus", "env": { "A": "1", "B": "2" }, "hooks": { "x": [1, 2] }, "theme": "dark" });
        let after = json!({ "model": "sonnet", "env": { "A": "1", "C": "3" }, "hooks": { "x": [2] }, "new": { "k": true } });
        let patch = patch_between(&before, &after);
        assert_eq!(patch, json!({ "model": "sonnet", "env": { "A": "1", "B": null, "C": "3" }, "hooks": { "x": [2] }, "new": { "k": true }, "theme": null }));
        // Nothing changed: nothing is removed. A file that was not there: the text as it is.
        assert_eq!(patch_between(&before, &before), before);
        assert_eq!(patch_between(&json!({}), &after), after);
        assert_eq!(patch_between(&json!(null), &after), after);
        // An object that became something else is that something else.
        assert_eq!(patch_between(&json!({ "a": { "b": 1 } }), &json!({ "a": "text" })), json!({ "a": "text" }));
    }

    #[test]
    fn text_that_is_not_what_the_file_has_to_be_is_said_before_anything_is_written() {
        assert_eq!(fault(Format::Json, r#"{"a":1}"#), None);
        assert!(fault(Format::Json, "[1]").is_some_and(|why| why.contains("object")));
        assert!(fault(Format::Json, "{").is_some());
        // TOML is the core's to judge.
        assert_eq!(fault(Format::Toml, "model = "), None);
    }

    #[test]
    fn the_agents_whose_config_is_changed_here_and_the_words_for_it() {
        assert_eq!(edited(AgentType::ClaudeCode), Some((Format::Json, Writing::Merged)));
        assert_eq!(edited(AgentType::Codex), Some((Format::Toml, Writing::Whole)));
        assert_eq!(edited(AgentType::Qoder), Some((Format::Json, Writing::Whole)));
        assert_eq!(edited(AgentType::OpenCode), None);
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for approval in APPROVALS {
            assert!(catalog.has(&format!("AcpAgentSettings.codex.approvalPolicy_{approval}")), "{approval}");
        }
        for mode in MODES {
            assert!(catalog.has(&format!("AcpAgentSettings.codex.sandboxMode_{mode}")), "{mode}");
        }
        for key in ["description", "merged", "whole", "reload", "reading", "network"] {
            assert!(catalog.has(&format!("Native.agentConfig.{key}")), "{key}");
        }
    }
}
