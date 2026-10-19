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
//! So are four keys of its file that are on or off (WebSocket, skills,
//! asking outside Plan mode, the faster tier): each is set in the file as
//! it is on disk, and nothing else of the file is touched.
//!
//! Codex is signed in to a ChatGPT account here as well, by a code the user
//! types at OpenAI's address: the core asks for the code, asks every few
//! seconds whether it was typed, and once it was, writes what came of it
//! into Codex's `auth.json` itself. The tokens are never handed to the page.
//! Only the program asks OpenAI for a code; a test cannot.
//!
//! A config file can hold a key or a token. What is shown is the user's
//! own file, at the user's asking; none of it is logged.
//!
//! CodeBuddy and DeepSeek have no file of theirs here: they are set up
//! through the environment they are started with, and their part of the
//! page is a form over the names of it they read (`agent_env.rs`).
//!
//! Nothing is read until an agent is chosen.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agent_forms::{CursorForm, GrokForm, RunInTerminal, Saved};
use crate::cline::ClineForm;
use crate::deepseek_models::{DeepSeekModels, LAUNCH_MODEL_ENV};
use crate::hermes::HermesForm;
use crate::kimi::KimiForm;
use crate::openclaw::OpenClawForm;
use crate::antigravity::AntigravityForm;
use crate::pi::PiForm;
use crate::agent_env::{codebuddy_address_ok, codebuddy_env, deepseek_address_ok, deepseek_env, env_form, region_of, Env, Region, CODEBUDDY_ADDRESS, CODEBUDDY_KEY, DEEPSEEK_ADDRESS, DEEPSEEK_DEFAULT_ADDRESS, DEEPSEEK_KEY};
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

/// Whether an agent has a part of this page: a config file, or a form over its environment.
pub fn shown(agent: AgentType) -> bool {
    edited(agent).is_some() || env_form(agent) || matches!(agent, AgentType::KimiCode | AgentType::Pi | AgentType::Antigravity | AgentType::Hermes | AgentType::Cline | AgentType::OpenClaw)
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
#[derive(Clone, Debug, Default)]
pub struct AgentConfig {
    /// Where the file is, where the core says.
    pub path: Option<String>,
    /// The file's text. Empty when there is no file yet.
    pub text: String,
    pub sandbox: Option<Sandbox>,
    /// For Codex: how it signs in.
    pub sign_in: Option<SignIn>,
    /// For Codex: its switches, as its file has them.
    pub switches: Option<Switches>,
    /// For an agent set up through its environment, and Grok: that environment, as the application keeps it.
    pub env: Option<Env>,
    /// For Grok: what its form shows of its file.
    pub grok: Option<codeg_lib::acp::types::GrokSettings>,
    /// For Cursor: what its form shows of its file.
    pub cursor: Option<codeg_lib::acp::types::CursorSettings>,
    /// For Kimi Code: what the core makes of its file.
    pub kimi: Option<crate::kimi::Managed>,
    /// For Pi: what its files say.
    pub pi: Option<codeg_lib::commands::acp::PiConfigProjection>,
    /// For Hermes: what the core makes of its files, and its `config.yaml` as text.
    pub hermes: Option<(crate::hermes::Projection, String)>,
    /// For Cline: what its store has, for the provider it uses and the others.
    pub cline: Option<crate::cline::Stored>,
    /// For DeepSeek: its list of models, as the core reads it.
    pub deepseek: Option<codeg_lib::commands::deepseek_settings::DeepSeekModelCatalog>,
}

/// How Codex signs in, as its files and the settings say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignIn {
    /// Bound to the model provider of this name (on the model providers page).
    Provider(String),
    /// With a ChatGPT account.
    ChatGpt,
    /// With a key of its own in `auth.json`.
    ApiKey,
    /// Not at all.
    Nobody,
}

/// How Codex signs in: by the provider it is bound to, where it is bound
/// to one; else by what its `auth.json` holds.
pub fn sign_in_of(auth: &str, provider: Option<String>) -> SignIn {
    if let Some(provider) = provider {
        return SignIn::Provider(provider);
    }
    let auth: serde_json::Value = serde_json::from_str(auth).unwrap_or_default();
    let given = |value: Option<&serde_json::Value>| value.and_then(|value| value.as_str()).is_some_and(|value| !value.trim().is_empty());
    match () {
        _ if given(auth.pointer("/tokens/access_token")) => SignIn::ChatGpt,
        _ if ["OPENAI_API_KEY", "OPENAI_API_TOKEN", "API_KEY"].into_iter().any(|key| given(auth.get(key))) => SignIn::ApiKey,
        _ => SignIn::Nobody,
    }
}

/// What a ChatGPT sign-in hands over. Not `Debug`: none of it is to be printed.
pub struct Tokens {
    pub id: String,
    pub access: String,
    pub refresh: String,
    pub account: Option<String>,
}

/// Codex's `auth.json` after a ChatGPT sign-in, as the web front end writes
/// it: the tokens, and no key of its own. `now` is when, in RFC 3339.
pub fn signed_in_auth(tokens: &Tokens, now: &str) -> String {
    let auth = serde_json::json!({
        "auth_mode": "chatgpt",
        "OPENAI_API_KEY": null,
        "tokens": {
            "id_token": tokens.id,
            "access_token": tokens.access,
            "refresh_token": tokens.refresh,
            "account_id": tokens.account.clone().unwrap_or_default(),
        },
        "last_refresh": now,
    });
    serde_json::to_string_pretty(&auth).unwrap_or_default()
}

/// What asking whether the sign-in was done came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Polled {
    /// Not yet.
    Waiting,
    /// Done, and kept.
    Done,
    /// OpenAI refused it, in its words.
    Refused(String),
}

/// Signing Codex in with a ChatGPT account, as far as it has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Login {
    /// A code has been asked for.
    Asking,
    /// The code to type, and the address to type it at.
    Waiting { code: String, address: String },
    Done,
    Failed(String),
}

/// How long a code is waited on before the sign-in is given up.
const LOGIN_FOR: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// Codex's switches that are keys of its `config.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// Its model provider is spoken to over WebSocket.
    Websockets,
    Skills,
    /// It may ask the user a question outside Plan mode too.
    Ask,
    /// The faster service tier.
    Fast,
}

impl Switch {
    pub const ALL: [Switch; 4] = [Switch::Websockets, Switch::Skills, Switch::Ask, Switch::Fast];

    /// The catalog's name for it, under `AcpAgentSettings.codex`.
    pub fn label(self) -> &'static str {
        match self {
            Switch::Websockets => "enableWebsocket",
            Switch::Skills => "enableSkills",
            Switch::Ask => "enableDefaultModeRequestUserInput",
            Switch::Fast => "enableFast",
        }
    }
}

/// How Codex's switches are, as its file has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switches {
    pub websockets: bool,
    pub skills: bool,
    pub ask: bool,
    pub fast: bool,
}

impl Switches {
    pub fn get(&self, switch: Switch) -> bool {
        match switch {
            Switch::Websockets => self.websockets,
            Switch::Skills => self.skills,
            Switch::Ask => self.ask,
            Switch::Fast => self.fast,
        }
    }
}

/// The model provider Codex uses when its file names none: the one the
/// application writes for it.
const DEFAULT_PROVIDER: &str = "codeg";

/// The `[features]` keys of the switches that are features.
fn feature_key(switch: Switch) -> Option<&'static str> {
    match switch {
        Switch::Websockets => Some("responses_websockets_v2"),
        Switch::Skills => Some("skills"),
        Switch::Ask => Some("default_mode_request_user_input"),
        Switch::Fast => None,
    }
}

/// The provider Codex uses: the one its file names, or the application's.
fn active_provider(document: &toml_edit::Document) -> String {
    document.get("model_provider").and_then(|name| name.as_str()).map(str::trim).filter(|name| !name.is_empty()).unwrap_or(DEFAULT_PROVIDER).to_string()
}

/// Codex's switches as its `config.toml` has them. A file that cannot be
/// read has them all off.
pub fn switches_of(toml: &str) -> Switches {
    let Ok(document) = toml.parse::<toml_edit::Document>() else { return Switches::default() };
    let feature = |switch: Switch| feature_key(switch).and_then(|key| document.get("features")?.get(key)?.as_bool()).unwrap_or(false);
    let provider = active_provider(&document);
    // Said of the provider where its table says it; else the feature is what counts.
    let declared = document.get("model_providers").and_then(|providers| providers.get(&provider)?.get("supports_websockets")?.as_bool());
    Switches {
        websockets: declared.unwrap_or_else(|| feature(Switch::Websockets)),
        skills: feature(Switch::Skills),
        ask: feature(Switch::Ask),
        fast: document.get("service_tier").and_then(|tier| tier.as_str()).is_some_and(|tier| tier.trim().eq_ignore_ascii_case("fast")),
    }
}

/// Codex's `config.toml` with one switch set, and nothing else of it
/// changed. A feature that is switched off is taken out rather than written
/// as `false` (off is what Codex does without it), as the web front end
/// does; so is the faster tier. WebSocket is said of the provider in use
/// where the file has a table for it, and is the feature besides.
pub fn switched(toml: &str, switch: Switch, on: bool) -> Result<String, String> {
    let mut document = toml.parse::<toml_edit::Document>().map_err(|error| error.to_string())?;
    if switch == Switch::Websockets {
        let provider = active_provider(&document);
        if let Some(table) = document.get_mut("model_providers").and_then(|providers| providers.get_mut(&provider)).and_then(|table| table.as_table_like_mut()) {
            table.insert("supports_websockets", toml_edit::value(on));
        }
    }
    match (feature_key(switch), on) {
        (Some(key), true) => document["features"][key] = toml_edit::value(true),
        (Some(key), false) => {
            let emptied = document.get_mut("features").and_then(|features| features.as_table_like_mut()).is_some_and(|features| {
                features.remove(key);
                features.is_empty()
            });
            if emptied {
                document.remove("features");
            }
        }
        (None, true) => document["service_tier"] = toml_edit::value("fast"),
        (None, false) => drop(document.remove("service_tier")),
    }
    Ok(document.to_string())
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
    /// The key typed for an agent set up through its environment.
    key: Entity<InputState>,
    /// And the address it is sent to.
    address: Entity<InputState>,
    /// CodeBuddy's build.
    region: Region,
    grok: Entity<GrokForm>,
    cursor: Entity<CursorForm>,
    kimi: Entity<KimiForm>,
    pi: Entity<PiForm>,
    antigravity: Entity<AntigravityForm>,
    hermes: Entity<HermesForm>,
    cline: Entity<ClineForm>,
    openclaw: Entity<OpenClawForm>,
    deepseek: Entity<DeepSeekModels>,
    /// Codex being signed in to a ChatGPT account.
    login: Option<Login>,
    /// Each sign-in begun, so that one given up asks no more.
    logins: usize,
}

impl AgentConfigView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, agents: Vec<(AgentType, SharedString)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| TextareaState::new(window, cx).auto_grow(10, 28));
        let key = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("sk-..."));
        let address = cx.new(|cx| InputState::new(window, cx));
        let grok = cx.new(|cx| GrokForm::new(core.clone(), catalog.clone(), window, cx));
        let cursor = cx.new(|cx| CursorForm::new(core.clone(), catalog.clone(), window, cx));
        // What a form wrote is read again, as the file has it now.
        cx.subscribe(&grok, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        cx.subscribe(&cursor, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        let kimi = cx.new(|cx| KimiForm::new(core.clone(), catalog.clone(), window, cx));
        cx.subscribe(&kimi, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        let pi = cx.new(|cx| PiForm::new(core.clone(), catalog.clone(), window, cx));
        cx.subscribe(&pi, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        let antigravity = cx.new(|cx| AntigravityForm::new(core.clone(), catalog.clone(), window, cx));
        cx.subscribe(&antigravity, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        let hermes = cx.new(|cx| HermesForm::new(core.clone(), catalog.clone(), window, cx));
        cx.subscribe(&hermes, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        // Its setup wants a terminal: the shell opens one.
        cx.subscribe(&hermes, |_, _, RunInTerminal(command): &RunInTerminal, cx| cx.emit(RunInTerminal(command.clone()))).detach();
        let cline = cx.new(|cx| ClineForm::new(core.clone(), catalog.clone(), window, cx));
        cx.subscribe(&cline, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        // So does its sign-in.
        cx.subscribe(&cline, |_, _, RunInTerminal(command): &RunInTerminal, cx| cx.emit(RunInTerminal(command.clone()))).detach();
        let openclaw = cx.new(|cx| OpenClawForm::new(core.clone(), catalog.clone(), window, cx));
        cx.subscribe(&openclaw, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        let deepseek = cx.new(|_| DeepSeekModels::new(core.clone(), catalog.clone()));
        cx.subscribe(&deepseek, |this, _, _: &Saved, cx| this.reload(cx)).detach();
        Self { core, catalog, agents: agents.into_iter().filter(|(agent, _)| shown(*agent)).collect(), agent: None, config: None, failure: None, editor, busy: false, said: None, window: window.window_handle(), loads: 0, key, address, region: Region::Overseas, grok, cursor, kimi, pi, antigravity, hermes, cline, openclaw, deepseek, login: None, logins: 0 }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.grok.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.cursor.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.kimi.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.pi.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.antigravity.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.hermes.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.cline.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.openclaw.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.deepseek.update(cx, |form, cx| form.set_catalog(catalog.clone(), cx));
        self.catalog = catalog;
        cx.notify();
    }

    /// Grok's form.
    pub fn grok_form(&self) -> Entity<GrokForm> {
        self.grok.clone()
    }

    /// Cursor's form.
    pub fn cursor_form(&self) -> Entity<CursorForm> {
        self.cursor.clone()
    }

    /// Kimi Code's form.
    pub fn kimi_form(&self) -> Entity<KimiForm> {
        self.kimi.clone()
    }

    /// Pi's form.
    pub fn pi_form(&self) -> Entity<PiForm> {
        self.pi.clone()
    }

    /// Antigravity's form.
    pub fn antigravity_form(&self) -> Entity<AntigravityForm> {
        self.antigravity.clone()
    }

    /// Hermes's form.
    pub fn hermes_form(&self) -> Entity<HermesForm> {
        self.hermes.clone()
    }

    /// Cline's form.
    pub fn cline_form(&self) -> Entity<ClineForm> {
        self.cline.clone()
    }

    /// OpenClaw's form.
    pub fn openclaw_form(&self) -> Entity<OpenClawForm> {
        self.openclaw.clone()
    }

    /// DeepSeek's list of models.
    pub fn deepseek_models(&self) -> Entity<DeepSeekModels> {
        self.deepseek.clone()
    }

    /// The agents there are to choose from have changed.
    pub fn set_agents(&mut self, agents: Vec<(AgentType, SharedString)>, cx: &mut Context<Self>) {
        self.agents = agents.into_iter().filter(|(agent, _)| shown(*agent)).collect();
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

    /// Codex's sign-in, as far as it has come.
    pub fn login(&self) -> Option<&Login> {
        self.login.as_ref()
    }

    /// What is in the box.
    pub fn typed(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// Show an agent's config, or with the agent that is shown, put it away.
    pub fn choose(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        // A sign-in is Codex's: it goes when the page moves on.
        self.logins += 1;
        self.login = None;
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
                            if let (Some(settings), Some(env)) = (&config.grok, &config.env) {
                                this.grok.update(cx, |form, cx| form.set(settings, env, window, cx));
                            }
                            if let Some(settings) = &config.cursor {
                                this.cursor.update(cx, |form, cx| form.set(settings, window, cx));
                            }
                            if let (Some(managed), Some(env)) = (&config.kimi, &config.env) {
                                this.kimi.update(cx, |form, cx| form.set(managed, env, window, cx));
                            }
                            if let (Some(projection), Some(env)) = (&config.pi, &config.env) {
                                this.pi.update(cx, |form, cx| form.set(projection, env, window, cx));
                            }
                            if let (AgentType::Antigravity, Some(env)) = (agent, &config.env) {
                                this.antigravity.update(cx, |form, cx| form.set(env, window, cx));
                            }
                            if let Some((projection, raw)) = &config.hermes {
                                this.hermes.update(cx, |form, cx| form.set(projection, raw, window, cx));
                            }
                            if let Some(stored) = &config.cline {
                                this.cline.update(cx, |form, cx| form.set(stored, window, cx));
                            }
                            if let Some(read) = &config.deepseek {
                                let launch = config.env.as_ref().and_then(|env| env.get(LAUNCH_MODEL_ENV)).map(String::as_str);
                                this.deepseek.update(cx, |form, cx| form.set(read, launch, window, cx));
                            }
                            if let (AgentType::OpenClaw, Some(env)) = (agent, &config.env) {
                                this.openclaw.update(cx, |form, cx| form.set(env, &config.text, window, cx));
                            }
                            if let (Some(env), true) = (&config.env, env_form(agent)) {
                                let (key, address) = match agent {
                                    AgentType::CodeBuddy => (CODEBUDDY_KEY, CODEBUDDY_ADDRESS),
                                    _ => (DEEPSEEK_KEY, DEEPSEEK_ADDRESS),
                                };
                                let value = |name: &str| env.get(name).cloned().unwrap_or_default();
                                this.key.update(cx, |state, cx| state.set_value(value(key), window, cx));
                                this.address.update(cx, |state, cx| state.set_value(value(address), window, cx));
                                let hint: SharedString = match agent {
                                    AgentType::CodeBuddy => this.catalog.t("AcpAgentSettings.codebuddy.baseUrlPlaceholder").into(),
                                    _ => DEEPSEEK_DEFAULT_ADDRESS.into(),
                                };
                                this.address.update(cx, |state, cx| state.set_placeholder(hint, window, cx));
                                this.region = region_of(env);
                            }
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

    /// Which of CodeBuddy's builds it is.
    pub fn set_region(&mut self, region: Region, cx: &mut Context<Self>) {
        self.region = region;
        cx.notify();
    }

    pub fn region(&self) -> Region {
        self.region
    }

    /// Write what the form of an agent set up through its environment holds
    /// into that environment.
    pub fn save_env(&mut self, cx: &mut Context<Self>) {
        let (Some(agent), Some(before), false) = (self.agent, self.config.as_ref().and_then(|config| config.env.clone()), self.busy) else { return };
        let (key, address) = (self.key.read(cx).value().to_string(), self.address.read(cx).value().to_string());
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("AcpAgentSettings.{key}")).into() };
        let (env, refused, done, failed) = match agent {
            AgentType::CodeBuddy => (
                codebuddy_env(&before, &key, self.region, &address),
                (self.region == Region::OwnServer && !codebuddy_address_ok(&address)).then(|| t("codebuddy.baseUrlInvalid")),
                t("toasts.codeBuddySaved"),
                t("toasts.saveCodeBuddyFailed"),
            ),
            _ => (deepseek_env(&before, &key, &address), (!deepseek_address_ok(&address)).then(|| t("deepseek.baseUrlInvalid")), t("toasts.configSaved"), t("toasts.saveDeepSeekFailed")),
        };
        if let Some(refused) = refused {
            self.said = Some((refused, true));
            cx.notify();
            return;
        }
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_agent_env(agent, env).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(()) => (done, false),
                    Err(error) => (format!("{failed}: {error}").into(), true),
                });
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Set one of Codex's switches to what it is not now.
    pub fn toggle_switch(&mut self, switch: Switch, cx: &mut Context<Self>) {
        let Some(on) = self.config.as_ref().and_then(|config| config.switches).map(|switches| switches.get(switch)).filter(|_| !self.busy) else { return };
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_codex_switch(switch, !on).await });
        self.after(written, cx);
    }

    /// Sign Codex in to a ChatGPT account: ask for a code, show it with the
    /// address to type it at, and ask every few seconds whether it was.
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.agent != Some(AgentType::Codex) {
            return;
        }
        self.logins += 1;
        let login = self.logins;
        self.login = Some(Login::Asking);
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let asked = core.spawn({
                let core = core.clone();
                async move { core.codex_device_code().await }
            });
            let (code, address, device, every) = match asked.await.unwrap_or_else(|error| Err(error.to_string())) {
                Ok(asked) => asked,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.login_is(login, Login::Failed(error), cx));
                    return;
                }
            };
            if !matches!(this.update(cx, |this, cx| this.login_is(login, Login::Waiting { code: code.clone(), address }, cx)), Ok(true)) {
                return;
            }
            let every = std::time::Duration::from_secs(every.max(1));
            let mut waited = std::time::Duration::ZERO;
            while waited < LOGIN_FOR {
                cx.background_executor().timer(every).await;
                waited += every;
                // Given up meanwhile, or begun again: this one asks no more.
                if !matches!(this.update(cx, |this, _| this.logins == login), Ok(true)) {
                    return;
                }
                let polled = core.spawn({
                    let (core, device, code) = (core.clone(), device.clone(), code.clone());
                    async move { core.codex_device_poll(device, code).await }
                });
                match polled.await.unwrap_or_else(|error| Err(error.to_string())) {
                    Ok(Polled::Done) => {
                        let _ = this.update(cx, |this, cx| {
                            if this.login_is(login, Login::Done, cx) {
                                this.reload(cx);
                            }
                        });
                        return;
                    }
                    Ok(Polled::Refused(why)) => {
                        let _ = this.update(cx, |this, cx| this.login_is(login, Login::Failed(why), cx));
                        return;
                    }
                    // Not yet, or the line did not get through: asked again.
                    Ok(Polled::Waiting) | Err(_) => {}
                }
            }
            let _ = this.update(cx, |this, cx| {
                let timeout = this.catalog.t("AcpAgentSettings.codex.loginTimeout");
                this.login_is(login, Login::Failed(timeout), cx)
            });
        })
        .detach();
        cx.notify();
    }

    /// The sign-in of this number has come this far. `false` when it was given up.
    fn login_is(&mut self, login: usize, now: Login, cx: &mut Context<Self>) -> bool {
        if self.logins != login || self.login.is_none() {
            return false;
        }
        self.login = Some(now);
        cx.notify();
        true
    }

    /// Give the sign-in up.
    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        self.logins += 1;
        self.login = None;
        cx.notify();
    }

    /// Put the code to type on the clipboard.
    pub fn copy_code(&mut self, cx: &mut Context<Self>) {
        if let Some(Login::Waiting { code, .. }) = &self.login {
            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
            self.said = Some((self.catalog.t("AcpAgentSettings.codex.loginCodeCopied").into(), false));
            cx.notify();
        }
    }

    /// Open the address the code is typed at, in the desktop's browser.
    pub fn open_address(&mut self, cx: &mut Context<Self>) {
        if let Some(Login::Waiting { address, .. }) = &self.login {
            cx.open_url(address);
        }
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

    /// How Codex signs in, the sign-in to a ChatGPT account, and its switches.
    fn render_codex(&self, sign_in: &SignIn, switches: Switches, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("AcpAgentSettings.codex.{key}")).into() };
        let own = |key: &str| -> SharedString { self.catalog.t(&format!("Native.agentConfig.{key}")).into() };
        let theme = cx.theme();
        let (muted, danger, success, mono) = (theme.muted_foreground, theme.danger, theme.success, theme.mono_font_family.clone());
        let how: SharedString = match sign_in {
            SignIn::Provider(name) => format!("{}「{name}」", self.catalog.t("AcpAgentSettings.authModeModelProvider")).into(),
            SignIn::ChatGpt => format!("{} · {}", self.catalog.t("AcpAgentSettings.authModeOfficialSubscription"), t("loggedIn")).into(),
            SignIn::ApiKey => own("apiKeySignIn"),
            SignIn::Nobody => own("notSignedIn"),
        };
        let signing = self.login.clone();
        let login = match (&signing, sign_in) {
            // The provider decides; the account is not offered over it.
            (None, SignIn::Provider(_)) => Some(div().text_xs().text_color(muted).child(own("providerFirst")).into_any_element()),
            (None | Some(Login::Done), _) => Some(
                h_flex()
                    .child(div().id("codex-login").test_support().child(
                        Button::new("codex-login-button")
                            .outline()
                            .xsmall()
                            .label(if *sign_in == SignIn::ChatGpt { t("loginRelogin") } else { t("loginButton") })
                            .on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))),
                    ))
                    .into_any_element(),
            ),
            (Some(Login::Asking), _) => Some(div().text_xs().text_color(muted).child(t("loginRequesting")).into_any_element()),
            (Some(Login::Waiting { code, address }), _) => Some(
                v_flex()
                    .gap_1()
                    .text_xs()
                    .child(t("loginStep1"))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().font_family(mono.clone()).child(SharedString::from(address.clone())))
                            .child(div().id("codex-login-open").test_support().child(
                                Button::new("codex-login-open-button").ghost().xsmall().label(own("open")).on_click(cx.listener(|this, _, _, cx| this.open_address(cx))),
                            )),
                    )
                    .child(t("loginStep2"))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().id("codex-login-code").test_support().text_base().font_weight(FontWeight::BOLD).font_family(mono.clone()).child(SharedString::from(code.clone())))
                            .child(div().id("codex-login-copy").test_support().child(
                                Button::new("codex-login-copy-button").ghost().xsmall().label(own("copy")).on_click(cx.listener(|this, _, _, cx| this.copy_code(cx))),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_color(muted).child(t("loginPolling")))
                            .child(div().id("codex-login-cancel").test_support().child(
                                Button::new("codex-login-cancel-button").ghost().xsmall().label(t("loginCancel")).on_click(cx.listener(|this, _, _, cx| this.cancel_sign_in(cx))),
                            )),
                    )
                    .into_any_element(),
            ),
            (Some(Login::Failed(why)), _) => Some(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("codex-login-failed").test_support().text_xs().text_color(danger).child(self.catalog.tf("AcpAgentSettings.codex.loginFailed", &[("message", why.as_str().into())])))
                    .child(div().id("codex-login-retry").test_support().child(
                        Button::new("codex-login-retry-button").outline().xsmall().label(t("loginRetry")).on_click(cx.listener(|this, _, _, cx| this.sign_in(cx))),
                    ))
                    .into_any_element(),
            ),
        };
        let rows = Switch::ALL.into_iter().enumerate().map(|(index, switch)| {
            let on = switches.get(switch);
            v_flex()
                .child(
                    h_flex()
                        .id(("codex-switch", index))
                        .test_support()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_switch(switch, cx)))
                        .child(div().flex_none().child(if on { "☑" } else { "☐" }))
                        .child(t(switch.label())),
                )
                .when(switch == Switch::Ask, |row| row.child(div().pl_5().text_xs().text_color(muted).child(t("enableDefaultModeRequestUserInputHint"))))
        });
        v_flex()
            .gap_1()
            .child(h_flex().gap_2().text_xs().child(div().text_color(muted).child(t("authMode"))).child(div().id("codex-sign-in").test_support().child(how)))
            .when(matches!(signing, Some(Login::Done)), |group| group.child(div().text_xs().text_color(success).child(t("loginSuccess"))))
            .children(login)
            .child(div().pt_1().flex().flex_col().gap_1().children(rows))
    }

    /// The form of an agent set up through its environment.
    fn render_env(&self, agent: AgentType, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("AcpAgentSettings.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let codebuddy = agent == AgentType::CodeBuddy;
        let own = codebuddy && self.region == Region::OwnServer;
        let ns = if codebuddy { "codebuddy" } else { "deepseek" };
        let label = |key: &str| div().text_xs().text_color(muted).child(t(&format!("{ns}.{key}")));
        let regions = Region::ALL.into_iter().enumerate().map(|(index, region)| {
            let on = self.region == region;
            div().id(("codebuddy-region", index)).test_support().child(
                Button::new(("codebuddy-region-button", index))
                    .xsmall()
                    .selected(on)
                    .when(on, |button| button.outline())
                    .when(!on, |button| button.ghost())
                    .label(t(&format!("codebuddy.{}", region.label())))
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_region(region, cx))),
            )
        });
        let key = v_flex().gap_1().child(label("apiKeyLabel")).child(div().id("agent-form-key").test_support().child(Input::new(&self.key).small())).child(label(if own { "apiKeyHintSelfHosted" } else { "apiKeyHint" }));
        let address = || v_flex().gap_1().child(label("baseUrlLabel")).child(div().id("agent-form-address").test_support().child(Input::new(&self.address).small())).child(label("baseUrlHint"));
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t(&format!("{ns}.configManagement"))))
            .child(label("configDescription"))
            // DeepSeek's endpoint comes first, as on the web front end; CodeBuddy's key.
            .when(!codebuddy, |form| form.child(address()))
            .child(key)
            .when(codebuddy, |form| {
                form.child(label("environmentLabel"))
                    .child(h_flex().gap_1().flex_wrap().children(regions))
                    .when(!own, |form| form.child(label("environmentHint")))
                    .when(own, |form| form.child(address()))
                    .child(label("loginHint"))
            })
            .child(h_flex().child(div().id("agent-form-save").test_support().child(
                Button::new("agent-form-save-button").primary().small().label(t("actions.saveConfigManagement")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save_env(cx))),
            )))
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

impl EventEmitter<RunInTerminal> for AgentConfigView {}

impl Render for AgentConfigView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Codex's parts first: drawing them takes the context whole.
        let codex = self.config.as_ref().and_then(|config| Some((config.sign_in.clone()?, config.switches?))).map(|(sign_in, switches)| self.render_codex(&sign_in, switches, cx).into_any_element());
        let sandbox = self.config.as_ref().and_then(|config| config.sandbox.clone()).map(|sandbox| self.render_sandbox(&sandbox, cx).into_any_element());
        let env = self.agent.filter(|agent| env_form(*agent) && self.config.as_ref().is_some_and(|config| config.env.is_some())).map(|agent| self.render_env(agent, cx).into_any_element());
        // Grok's and Cursor's forms, over what the file shows below them.
        let form = match (self.agent, self.config.as_ref()) {
            (Some(AgentType::Grok), Some(config)) if config.grok.is_some() => Some(self.grok.clone().into_any_element()),
            (Some(AgentType::Cursor), Some(config)) if config.cursor.is_some() => Some(self.cursor.clone().into_any_element()),
            (Some(AgentType::KimiCode), Some(config)) if config.kimi.is_some() => Some(self.kimi.clone().into_any_element()),
            (Some(AgentType::Pi), Some(config)) if config.pi.is_some() => Some(self.pi.clone().into_any_element()),
            (Some(AgentType::Antigravity), Some(config)) if config.env.is_some() => Some(self.antigravity.clone().into_any_element()),
            (Some(AgentType::Hermes), Some(config)) if config.hermes.is_some() => Some(self.hermes.clone().into_any_element()),
            (Some(AgentType::Cline), Some(config)) if config.cline.is_some() => Some(self.cline.clone().into_any_element()),
            (Some(AgentType::OpenClaw), Some(config)) if config.env.is_some() => Some(self.openclaw.clone().into_any_element()),
            // DeepSeek's list of models, under its form.
            (Some(AgentType::DeepSeek), Some(config)) if config.deepseek.is_some() => Some(self.deepseek.clone().into_any_element()),
            _ => None,
        };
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
            .children(env)
            .children(form)
            .children(codex)
            .children(sandbox)
            .children(file)
            .children(self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { danger } else { success }).child(said)))
    }
}

#[cfg(test)]
mod tests {
    use codeg_lib::models::AgentType;
    use serde_json::json;

    use super::{edited, fault, patch_between, sign_in_of, signed_in_auth, switched, switches_of, Format, SignIn, Switch, Switches, Tokens, Writing, APPROVALS, MODES};

    #[test]
    fn how_codex_signs_in_is_read_from_its_files_and_the_settings() {
        let signed = r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"id_token":"i","access_token":"a"}}"#;
        assert_eq!(sign_in_of(signed, None), SignIn::ChatGpt);
        // A provider it is bound to is what it uses, whatever auth.json holds.
        assert_eq!(sign_in_of(signed, Some("网关".into())), SignIn::Provider("网关".into()));
        assert_eq!(sign_in_of(r#"{"OPENAI_API_KEY":"sk-1"}"#, None), SignIn::ApiKey);
        // An id token alone, an empty key, nothing, or no JSON at all: not signed in.
        for nobody in [r#"{"tokens":{"id_token":"i"}}"#, r#"{"OPENAI_API_KEY":" "}"#, r#"{"tokens":{"access_token":""}}"#, "", "not json"] {
            assert_eq!(sign_in_of(nobody, None), SignIn::Nobody, "{nobody}");
        }
        // What a sign-in leaves: the web front end's shape, read back as signed in.
        let tokens = Tokens { id: "i".into(), access: "a".into(), refresh: "r".into(), account: None };
        let auth = signed_in_auth(&tokens, "2026-10-19T10:00:00+00:00");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&auth).unwrap(),
            serde_json::json!({
                "auth_mode": "chatgpt",
                "OPENAI_API_KEY": null,
                "tokens": { "id_token": "i", "access_token": "a", "refresh_token": "r", "account_id": "" },
                "last_refresh": "2026-10-19T10:00:00+00:00"
            })
        );
        assert_eq!(sign_in_of(&auth, None), SignIn::ChatGpt);
    }

    #[test]
    fn codex_switches_are_read_as_the_web_front_end_reads_them() {
        assert_eq!(switches_of(""), Switches::default());
        assert_eq!(switches_of("not = [toml"), Switches::default());
        let all = "service_tier = \"FAST\"\n[features]\nskills = true\ndefault_mode_request_user_input = true\nresponses_websockets_v2 = true\n";
        assert_eq!(switches_of(all), Switches { websockets: true, skills: true, ask: true, fast: true });
        // WebSocket is said of the provider in use where its table says it, over the feature.
        let declared = "model_provider = \"gw\"\n[model_providers.gw]\nsupports_websockets = false\n[features]\nresponses_websockets_v2 = true\n";
        assert!(!switches_of(declared).websockets);
        assert!(switches_of("[model_providers.codeg]\nsupports_websockets = true\n").websockets);
        assert!(switches_of("model_providers = { codeg = { supports_websockets = true } }\n").websockets);
        // False is off, as is a word that is not true.
        assert!(!switches_of("[features]\nskills = false\n").skills);
        assert!(!switches_of("service_tier = \"flex\"\n").fast);
    }

    #[test]
    fn a_switch_changes_its_own_keys_and_nothing_else_of_the_file() {
        let file = "# Codex, by hand\nmodel = \"gpt-6\" # the newest\n\n[projects.\"/work/app\"]\ntrust_level = \"trusted\"\n";
        // On and off again: the text is what it was, comments and all.
        for switch in Switch::ALL {
            let on = switched(file, switch, true).unwrap();
            assert!(switches_of(&on).get(switch), "{switch:?}");
            assert!(on.contains("# the newest") && on.contains("# Codex, by hand"), "{switch:?}: {on}");
            let off = switched(&on, switch, false).unwrap();
            assert_eq!(off, file, "{switch:?}");
        }
        // Off where it was never on: nothing changes.
        assert_eq!(switched(file, Switch::Skills, false).unwrap(), file);
        // A feature next to others is taken out alone.
        let features = "[features]\nskills = true\nother = 1\n";
        assert_eq!(switched(features, Switch::Skills, false).unwrap(), "[features]\nother = 1\n");
        // WebSocket: on the provider in use where it has a table, and the feature besides.
        let provider = "model_provider = \"gw\"\n\n[model_providers.gw]\nbase_url = \"https://gw.example\"\n";
        let on = switched(provider, Switch::Websockets, true).unwrap();
        let table: toml::Table = on.parse().unwrap();
        assert_eq!(table["model_providers"]["gw"]["supports_websockets"].as_bool(), Some(true));
        assert_eq!(table["features"]["responses_websockets_v2"].as_bool(), Some(true));
        let off = switched(&on, Switch::Websockets, false).unwrap();
        let table: toml::Table = off.parse().unwrap();
        assert_eq!((table["model_providers"]["gw"]["supports_websockets"].as_bool(), table.get("features")), (Some(false), None));
        assert!(!switches_of(&off).websockets);
        // A provider without a table of its own gets none made for it.
        let builtin = switched("model_provider = \"openai\"\n", Switch::Websockets, true).unwrap();
        assert!(!builtin.contains("model_providers") && switches_of(&builtin).websockets);
        // What is no TOML is said to be none.
        assert!(switched("model = ", Switch::Fast, true).is_err());
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for switch in Switch::ALL {
            assert!(catalog.has(&format!("AcpAgentSettings.codex.{}", switch.label())), "{switch:?}");
        }
        for key in ["apiKeySignIn", "notSignedIn", "providerFirst", "open", "copy"] {
            assert!(catalog.has(&format!("Native.agentConfig.{key}")), "{key}");
        }
    }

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
