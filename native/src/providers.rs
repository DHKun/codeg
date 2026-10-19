//! Model providers, on the settings page: somewhere other than the agent's
//! own maker to send its requests to, with the key that is used there and
//! the models that are asked for.
//!
//! A provider is made for one agent (Claude Code, Codex or Gemini) and
//! stays that agent's: what it stores of models is in that agent's form.
//! The agent uses it once it is bound to it. Binding is the core's: the
//! provider's address and key become part of what the agent is started
//! with, and for Claude Code they are also written, with the models, into
//! the `env` of `~/.claude/settings.json`, so that the agent run outside
//! this application uses the provider too. Taking the agent off the
//! provider takes all of that out again. A provider that an agent is bound
//! to is not removed; changing it changes what the bound agent has.
//!
//! For Codex the provider goes into `~/.codex/config.toml` (a
//! `model_provider` named `codeg`, with its table) and its key into
//! `auth.json`; the core rewrites the first of them whole, which loses its
//! comments, and that is said on the row before it is switched on. What a
//! provider for Codex offers of models is a list (`codex_models.rs`): Codex's
//! own, less those taken out, and models of the user's making.
//!
//! A key is typed into a masked box and handed to the core. It never comes
//! back: what is listed carries its masked form, and nothing here logs it.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::codex_models::CodexModelsEditor;
use crate::core::Core;
use crate::i18n::Catalog;

/// The agents a provider can be made for.
pub const AGENTS: [AgentType; 3] = [AgentType::ClaudeCode, AgentType::Codex, AgentType::Gemini];

/// The models Claude Code asks for by name: what each is called in what a
/// provider stores, and the catalog's name for its label.
pub const CLAUDE_MODELS: [(&str, &str); 9] = [
    ("main", "claudeMainModel"),
    ("reasoning", "claudeReasoningModel"),
    ("haiku", "claudeHaikuDefaultModel"),
    ("sonnet", "claudeSonnetDefaultModel"),
    ("opus", "claudeOpusDefaultModel"),
    ("fable", "claudeFableDefaultModel"),
    ("customOption", "claudeCustomModelOption"),
    ("customOptionName", "claudeCustomModelOptionName"),
    ("customOptionDescription", "claudeCustomModelOptionDescription"),
];

/// The models a provider is asked for, in the form of the agent it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Models {
    /// Claude Code: a model for each of the names it asks by, where one is
    /// given. In the order of [`CLAUDE_MODELS`].
    Claude(Vec<(String, String)>),
    /// One model, by its name. Empty when none is given.
    Plain(String),
    /// Codex's: how many models of the user's making, how many of Codex's
    /// own are taken out, and the default where one is chosen. (The whole
    /// list is in the provider's stored text, for the editor.)
    Codex { customs: usize, removed: usize, default: Option<String> },
}

/// A provider as it is listed. The key is not here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: i32,
    pub name: String,
    pub address: String,
    pub key_masked: String,
    pub agent: AgentType,
    pub models: Models,
    /// What the provider stores of models, as it stores it.
    pub stored: Option<String>,
    /// The agent it is for is bound to it.
    pub bound: bool,
}

/// Why a provider was not removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InUse {
    /// Agents are bound to it: their names.
    By(String),
    Failed(String),
}

/// What a provider stores of models, read in the form of its agent.
pub fn models_of(agent: AgentType, stored: Option<&str>) -> Models {
    let stored = stored.map(str::trim).unwrap_or_default();
    let object = serde_json::from_str::<serde_json::Value>(stored).ok().filter(serde_json::Value::is_object);
    match agent {
        AgentType::ClaudeCode => {
            let given = |key: &str| object.as_ref()?.get(key)?.as_str().map(str::trim).filter(|model| !model.is_empty()).map(str::to_string);
            Models::Claude(CLAUDE_MODELS.iter().filter_map(|(key, _)| Some((key.to_string(), given(key)?))).collect())
        }
        // Read as the core reads it: a bare name, as an older form stored it, is one model of the user's.
        AgentType::Codex => {
            let config = codeg_lib::acp::codex_model_catalog::parse_model_config(Some(stored));
            Models::Codex { customs: config.customs.len(), removed: config.excluded_officials.len(), default: config.default }
        }
        _ => Models::Plain(stored.to_string()),
    }
}

/// The models typed for Claude Code, as a provider stores them: an object
/// of those that are given, or nothing at all when none is.
pub fn claude_models(typed: &[(&str, String)]) -> String {
    let given: serde_json::Map<String, serde_json::Value> =
        typed.iter().map(|(key, model)| (key, model.trim())).filter(|(_, model)| !model.is_empty()).map(|(key, model)| (key.to_string(), model.into())).collect();
    match given.is_empty() {
        true => String::new(),
        false => serde_json::Value::Object(given).to_string(),
    }
}

/// The models, in a line.
pub fn summary(models: &Models) -> Option<String> {
    match models {
        Models::Claude(given) if given.is_empty() => None,
        Models::Claude(given) => Some(given.iter().map(|(key, model)| format!("{key}: {model}")).collect::<Vec<_>>().join(" · ")),
        Models::Plain(model) if model.is_empty() => None,
        Models::Plain(model) => Some(model.clone()),
        Models::Codex { .. } => None,
    }
}

/// What the form is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A new provider, for this agent.
    New(AgentType),
    /// The stored provider of this id.
    Edit(i32),
}

pub struct ProvidersView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    providers: Vec<Provider>,
    loaded: bool,
    failure: Option<SharedString>,
    /// Only the providers for this agent are listed.
    filter: Option<AgentType>,
    form: Option<Form>,
    name: Entity<InputState>,
    address: Entity<InputState>,
    key: Entity<InputState>,
    /// The one model of an agent that asks for one.
    model: Entity<InputState>,
    /// Claude Code's, one for each of [`CLAUDE_MODELS`].
    claude: Vec<Entity<InputState>>,
    /// Codex's list of models.
    codex: Entity<CodexModelsEditor>,
    /// The provider that asks whether it is really to be removed.
    removing: Option<i32>,
    busy: bool,
    said: Option<(SharedString, bool)>,
    /// Each reading of the list, so that an older one that ends later does
    /// not write over a newer.
    loads: usize,
}

impl ProvidersView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = |key: &str| catalog.t(&format!("ModelProviderSettings.{key}"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t("providerNamePlaceholder")));
        let address = cx.new(|cx| InputState::new(window, cx).placeholder(t("apiUrlPlaceholder")));
        let key = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(t("apiKeyPlaceholder")));
        let model = cx.new(|cx| InputState::new(window, cx));
        let claude = CLAUDE_MODELS.iter().map(|_| cx.new(|cx| InputState::new(window, cx))).collect();
        let codex = cx.new(|_| CodexModelsEditor::new(core.clone(), catalog.clone()));
        Self {
            core,
            catalog,
            providers: Vec::new(),
            loaded: false,
            failure: None,
            filter: None,
            form: None,
            name,
            address,
            key,
            model,
            claude,
            codex,
            removing: None,
            busy: false,
            said: None,
            loads: 0,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.codex.update(cx, |editor, cx| editor.set_catalog(catalog.clone(), cx));
        self.catalog = catalog;
        cx.notify();
    }

    /// The editor of Codex's models, in the form.
    pub fn codex_editor(&self) -> Entity<CodexModelsEditor> {
        self.codex.clone()
    }

    pub fn is_settled(&self) -> bool {
        self.loaded && !self.busy
    }

    pub fn failure(&self) -> Option<String> {
        self.failure.as_ref().map(|why| why.to_string())
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn form(&self) -> Option<Form> {
        self.form
    }

    pub fn asks_to_remove(&self) -> Option<i32> {
        self.removing
    }

    pub fn providers(&self) -> &[Provider] {
        &self.providers
    }

    /// The providers that are listed: all of them, or those for one agent.
    pub fn listed(&self) -> Vec<&Provider> {
        self.providers.iter().filter(|provider| self.filter.is_none_or(|agent| provider.agent == agent)).collect()
    }

    /// This part of the page has come up: read the providers.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.loads += 1;
        let load = self.loads;
        self.failure = None;
        let core = self.core.clone();
        let read = self.core.spawn(async move { core.model_providers().await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.loads != load {
                    return;
                }
                this.loaded = true;
                match read {
                    Ok(providers) => {
                        tracing::info!("[native] model providers={} bound={}", providers.len(), providers.iter().filter(|provider| provider.bound).count());
                        this.providers = providers;
                    }
                    Err(error) => {
                        this.providers.clear();
                        this.failure = Some(format!("{} {error}", this.catalog.t("ModelProviderSettings.loadFailed")).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// List the providers for one agent only, or with `None` all of them.
    pub fn set_filter(&mut self, agent: Option<AgentType>, cx: &mut Context<Self>) {
        self.filter = agent;
        cx.notify();
    }

    fn fill(&mut self, name: &str, address: &str, models: &Models, stored: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.codex.update(cx, |editor, cx| editor.set(stored, window, cx));
        let mut set = |input: &Entity<InputState>, value: String| input.update(cx, |state, cx| state.set_value(value, window, cx));
        set(&self.name, name.to_string());
        set(&self.address, address.to_string());
        set(&self.key, String::new());
        set(&self.model, if let Models::Plain(model) = models { model.clone() } else { String::new() });
        for ((key, _), input) in CLAUDE_MODELS.iter().zip(&self.claude) {
            let given = match models {
                Models::Claude(given) => given.iter().find(|(name, _)| name == key).map(|(_, model)| model.clone()),
                _ => None,
            };
            set(input, given.unwrap_or_default());
        }
    }

    /// Start a new provider: for the agent the list is narrowed to, or the first.
    pub fn draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let agent = self.filter.unwrap_or(AGENTS[0]);
        self.fill("", "", &Models::Plain(String::new()), None, window, cx);
        self.form = Some(Form::New(agent));
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    /// Which agent the new provider is for. One that is stored stays its agent's.
    pub fn choose_agent(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        if let Some(Form::New(_)) = self.form {
            self.form = Some(Form::New(agent));
            cx.notify();
        }
    }

    /// Change a stored provider.
    pub fn edit(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(provider) = self.providers.iter().find(|provider| provider.id == id).cloned() else { return };
        self.fill(&provider.name, &provider.address, &provider.models, provider.stored.as_deref(), window, cx);
        self.form = Some(Form::Edit(id));
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.said = None;
        cx.notify();
    }

    /// The agent the form's provider is for.
    fn form_agent(&self) -> Option<AgentType> {
        match self.form? {
            Form::New(agent) => Some(agent),
            Form::Edit(id) => self.providers.iter().find(|provider| provider.id == id).map(|provider| provider.agent),
        }
    }

    /// Store what the form holds.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(form), Some(agent), false) = (self.form, self.form_agent(), self.busy) else { return };
        let t = |key: &str| self.catalog.t(&format!("ModelProviderSettings.{key}"));
        let typed = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let (name, address, key) = (typed(&self.name), typed(&self.address), typed(&self.key));
        let missing = match () {
            _ if name.is_empty() => Some("nameRequired"),
            _ if address.is_empty() => Some("apiUrlRequired"),
            _ if key.is_empty() && matches!(form, Form::New(_)) => Some("apiKeyRequired"),
            _ => None,
        };
        if let Some(missing) = missing {
            self.said = Some((t(missing).into(), true));
            cx.notify();
            return;
        }
        let models = match agent {
            AgentType::ClaudeCode => Some(claude_models(&CLAUDE_MODELS.iter().zip(&self.claude).map(|((key, _), input)| (*key, typed(input))).collect::<Vec<_>>())),
            // Nothing that differs from Codex's own catalog is nothing stored.
            AgentType::Codex => Some(self.codex.read(cx).stored(cx).unwrap_or_default()),
            _ => Some(typed(&self.model)),
        };
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let stored = self.core.spawn(async move {
            match form {
                Form::New(agent) => core.add_model_provider(agent, name, address, key, models.filter(|models| !models.is_empty())).await.map(|_| 0),
                Form::Edit(id) => core.change_model_provider(id, name, address, Some(key).filter(|key| !key.is_empty()), models).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let stored = stored.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match stored {
                    Ok(stale) => {
                        this.form = None;
                        let done = this.catalog.t(if matches!(form, Form::New(_)) { "ModelProviderSettings.createSuccess" } else { "ModelProviderSettings.editSuccess" });
                        this.said = Some((this.with_stale(done, stale).into(), false));
                        this.reload(cx);
                    }
                    Err(error) => this.said = Some((format!("{} {error}", this.catalog.t("ModelProviderSettings.saveFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What was done, and with sessions left on what they were started
    /// with, how many of them have to be connected again.
    fn with_stale(&self, done: String, stale: usize) -> String {
        match stale {
            0 => done,
            stale => format!("{done} {}", self.catalog.tf("ModelProviderSettings.affectedRunningSessions", &[("count", stale.into())])),
        }
    }

    /// Bind the provider's agent to it, or take the agent off it: whichever it is not now.
    pub fn toggle_bound(&mut self, id: i32, cx: &mut Context<Self>) {
        let Some(provider) = self.providers.iter().find(|provider| provider.id == id).filter(|_| !self.busy).cloned() else { return };
        self.busy = true;
        self.said = None;
        self.removing = None;
        let (core, agent, bind) = (self.core.clone(), provider.agent, !provider.bound);
        let done = self.core.spawn(async move {
            match bind {
                true => core.bind_model_provider(agent, id).await,
                false => core.unbind_model_provider(agent).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match done {
                    Ok(stale) => {
                        let (agent, name) = (agent.to_string(), provider.name.clone());
                        let said = match bind {
                            true => this.catalog.tf("Native.providers.bound", &[("agent", agent.into()), ("name", name.into())]),
                            false => this.catalog.tf("Native.providers.unbound", &[("agent", agent.into())]),
                        };
                        this.said = Some((this.with_stale(said, stale).into(), false));
                        this.reload(cx);
                    }
                    Err(error) => this.said = Some((format!("{} {error}", this.catalog.t("ModelProviderSettings.saveFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask whether a provider is really to be removed.
    pub fn ask_to_remove(&mut self, id: i32, cx: &mut Context<Self>) {
        self.removing = Some(id);
        self.said = None;
        cx.notify();
    }

    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.removing = None;
        cx.notify();
    }

    /// Remove the provider that was asked about.
    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let (Some(id), false) = (self.removing.take(), self.busy) else { return };
        self.busy = true;
        let core = self.core.clone();
        let removed = self.core.spawn(async move { core.remove_model_provider(id).await });
        cx.spawn(async move |this, cx| {
            let removed = removed.await.unwrap_or_else(|error| Err(InUse::Failed(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match removed {
                    Ok(()) => (this.catalog.t("ModelProviderSettings.deleteSuccess").into(), false),
                    Err(InUse::By(agents)) => (this.catalog.tf("ModelProviderSettings.deleteBlockedByAgent", &[("agents", agents.into())]).into(), true),
                    Err(InUse::Failed(error)) => (format!("{} {error}", this.catalog.t("ModelProviderSettings.saveFailed")).into(), true),
                });
                if this.form == Some(Form::Edit(id)) {
                    this.form = None;
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn render_form(&self, form: Form, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("ModelProviderSettings.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let agent = self.form_agent().unwrap_or(AGENTS[0]);
        let label = |text: SharedString| div().flex_none().w_40().text_xs().text_color(muted).child(text);
        let row = |id: &'static str, text: SharedString, input: &Entity<InputState>| {
            h_flex().gap_2().items_center().child(label(text)).child(div().id(id).test_support().flex_1().child(Input::new(input).small()))
        };
        let new = matches!(form, Form::New(_));
        // Which agent it is for: chosen for a new one, said of a stored one.
        let agents = AGENTS.into_iter().enumerate().map(|(index, choice)| {
            let chosen = choice == agent;
            div().id(("provider-agent", index)).test_support().child(
                Button::new(("provider-agent-button", index))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.primary())
                    .when(!chosen, |button| button.outline())
                    .label(SharedString::from(choice.to_string()))
                    .disabled(!new && !chosen)
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_agent(choice, cx))),
            )
        });
        let models = match agent {
            AgentType::Codex => v_flex().gap_1().child(label(t("model"))).child(div().id("provider-codex-models").test_support().child(self.codex.clone())),
            AgentType::ClaudeCode => v_flex()
                .gap_2()
                .children(CLAUDE_MODELS.iter().zip(&self.claude).enumerate().map(|(index, ((_, name), input))| {
                    h_flex().gap_2().items_center().child(label(t(name))).child(div().id(("provider-claude", index)).test_support().flex_1().child(Input::new(input).small()))
                }))
                .child(div().text_xs().text_color(muted).child(t("claudeCustomModelOptionHint"))),
            _ => v_flex().child(row("provider-model", t("model"), &self.model)),
        };
        v_flex()
            .w_full()
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(t(if new { "addProvider" } else { "editProvider" })))
            .child(h_flex().gap_2().items_center().child(label(t("agentType"))).child(h_flex().gap_1().children(agents)))
            .when(!new, |form| form.child(div().text_xs().text_color(muted).child(t("agentTypeImmutableHint"))))
            .child(row("provider-name", t("providerName"), &self.name))
            .child(row("provider-address", t("apiUrl"), &self.address))
            .child(row("provider-key", t("apiKey"), &self.key))
            .when(!new, |form| form.child(div().text_xs().text_color(muted).child(t("apiKeyKeepCurrent"))))
            .child(models)
            .child(
                h_flex()
                    .gap_2()
                    .child(div().id("provider-save").test_support().child(
                        Button::new("provider-save-button").primary().small().label(t(if new { "create" } else { "save" })).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ))
                    .child(div().id("provider-cancel").test_support().child(
                        Button::new("provider-cancel-button").ghost().small().label(t("cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )),
            )
    }

    fn render_row(&self, index: usize, provider: &Provider, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("ModelProviderSettings.{key}")).into() };
        let own = |key: &str| -> SharedString { self.catalog.t(&format!("Native.providers.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let id = provider.id;
        let models: Option<SharedString> = match &provider.models {
            Models::Codex { customs, removed, default } => {
                let counts = self.catalog.tf("Native.providers.codexModels", &[("customs", (*customs).into()), ("removed", (*removed).into())]);
                Some(default.as_ref().map_or(counts.clone(), |default| format!("{default} · {counts}")).into())
            }
            models => summary(models).map(SharedString::from),
        };
        let binds = codeg_lib::native_api::binds_model_providers(provider.agent);
        let asked = self.removing == Some(id);
        v_flex()
            .w_full()
            .p_2()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(if provider.bound { theme.primary } else { theme.border })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_none().text_sm().font_weight(FontWeight::BOLD).child(SharedString::from(provider.name.clone())))
                    .child(div().flex_none().px_1().rounded_sm().bg(theme.muted).text_xs().text_color(muted).child(SharedString::from(provider.agent.to_string())))
                    .child(div().flex_1())
                    .when(binds && !asked, |row| {
                        row.child(div().id(("provider-bind", index)).test_support().child(
                            Button::new(("provider-bind-button", index))
                                .xsmall()
                                .selected(provider.bound)
                                .when(provider.bound, |button| button.primary())
                                .when(!provider.bound, |button| button.outline())
                                .label(own(if provider.bound { "inUse" } else { "use" }))
                                .tooltip(own(if provider.bound { "stopUsing" } else { "useHint" }))
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_bound(id, cx))),
                        ))
                    })
                    .when(!asked, |row| {
                        row.child(div().id(("provider-edit", index)).test_support().child(
                            Button::new(("provider-edit-button", index)).ghost().xsmall().label(t("editProvider")).disabled(self.busy).on_click(cx.listener(move |this, _, window, cx| this.edit(id, window, cx))),
                        ))
                        .child(div().id(("provider-remove", index)).test_support().child(
                            Button::new(("provider-remove-button", index)).ghost().xsmall().label(t("delete")).disabled(self.busy).on_click(cx.listener(move |this, _, _, cx| this.ask_to_remove(id, cx))),
                        ))
                    })
                    .when(asked, |row| {
                        row.child(div().flex_none().text_xs().text_color(theme.danger).child(self.catalog.tf("ModelProviderSettings.deleteConfirmMessage", &[("name", provider.name.as_str().into())])))
                            .child(div().id("provider-remove-confirm").test_support().child(
                                Button::new("provider-remove-confirm-button").danger().xsmall().label(t("delete")).on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
                            ))
                            .child(Button::new("provider-keep-button").ghost().xsmall().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| this.keep(cx))))
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .text_color(muted)
                    .font_family(mono)
                    .child(div().min_w_0().truncate().child(SharedString::from(provider.address.clone())))
                    .child(div().flex_none().child(SharedString::from(provider.key_masked.clone()))),
            )
            .children(models.map(|models| div().w_full().truncate().text_xs().text_color(muted).child(models)))
            // Codex's own config is rewritten whole by the core when a provider is switched on: said before it is.
            .when(provider.agent == AgentType::Codex && !provider.bound, |row| row.child(div().text_xs().text_color(muted).child(own("codexLater"))))
    }
}

impl Render for ProvidersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("ModelProviderSettings.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let filters = std::iter::once(None).chain(AGENTS.into_iter().map(Some)).enumerate().map(|(index, agent)| {
            let chosen = self.filter == agent;
            div().id(("providers-filter", index)).test_support().child(
                Button::new(("providers-filter-button", index))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.outline())
                    .when(!chosen, |button| button.ghost())
                    .label(agent.map_or_else(|| t("filterAll"), |agent| agent.to_string().into()))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_filter(agent, cx))),
            )
        });
        let tools = h_flex().gap_1().children(filters).child(div().flex_1()).child(div().id("providers-new").test_support().child(
            Button::new("providers-new-button").outline().xsmall().label(t("addProvider")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.draft(window, cx))),
        ));
        let form = self.form.map(|form| self.render_form(form, cx).into_any_element());
        let rows: Vec<AnyElement> = self.listed().into_iter().enumerate().map(|(index, provider)| self.render_row(index, provider, cx).into_any_element()).collect();
        let theme = cx.theme();
        let said = self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { theme.danger } else { theme.success }).child(said));
        let nothing = rows.is_empty() && self.loaded && self.failure.is_none();
        v_flex()
            .w_full()
            .gap_3()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(t("sectionTitle")))
            .child(div().text_xs().text_color(muted).child(t("sectionDescription")))
            .child(div().text_xs().text_color(muted).child(SharedString::from(self.catalog.t("Native.providers.note"))))
            .child(tools)
            .children(self.failure.clone().map(|why| div().text_xs().text_color(theme.danger).child(why)))
            .children(said)
            .children(form)
            .when(nothing, |page| page.child(div().text_xs().text_color(muted).child(t("noProviders"))))
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use codeg_lib::models::AgentType;

    use super::{claude_models, models_of, summary, Models, AGENTS, CLAUDE_MODELS};

    #[test]
    fn what_a_provider_stores_of_models_is_read_in_its_agents_form() {
        // Claude Code: an object, of which the names it knows are taken, in its own order.
        let stored = r#"{"opus":"gw/opus-5","main":" gw/sonnet-5 ","haiku":"","other":"x","customOption":"gw/extra"}"#;
        let pairs = |given: &[(&str, &str)]| Models::Claude(given.iter().map(|(key, model)| (key.to_string(), model.to_string())).collect());
        assert_eq!(models_of(AgentType::ClaudeCode, Some(stored)), pairs(&[("main", "gw/sonnet-5"), ("opus", "gw/opus-5"), ("customOption", "gw/extra")]));
        for nothing in [None, Some(""), Some("not json"), Some("[1]")] {
            assert_eq!(models_of(AgentType::ClaudeCode, nothing), Models::Claude(Vec::new()), "{nothing:?}");
        }
        // The others: a name. Codex may hold a list made by the other front end's editor.
        assert_eq!(models_of(AgentType::Gemini, Some(" gemini-3-pro ")), Models::Plain("gemini-3-pro".into()));
        // Codex's is a list, read as the core reads it: a bare name is one model of the user's, and the default.
        let codex = |customs, removed, default: Option<&str>| Models::Codex { customs, removed, default: default.map(str::to_string) };
        assert_eq!(models_of(AgentType::Codex, Some("gpt-6-luna")), codex(1, 0, Some("gpt-6-luna")));
        assert_eq!(models_of(AgentType::Codex, None), codex(0, 0, None));
        assert_eq!(models_of(AgentType::Codex, Some(r#"{"customs":[{"slug":"a","base":"b"},{"slug":"c","base":"b"}],"excludedOfficials":["x"]}"#)), codex(2, 1, None));
        assert_eq!(models_of(AgentType::Codex, Some(r#"{"models":[{"slug":"a","base":"b"}]}"#)), codex(1, 0, None));
        assert_eq!(models_of(AgentType::Codex, Some("{}")), codex(0, 0, None));
    }

    #[test]
    fn claudes_models_are_stored_as_an_object_of_those_given() {
        let typed = [("main", " gw/sonnet-5 ".to_string()), ("reasoning", String::new()), ("opus", "gw/opus-5".to_string()), ("fable", "  ".to_string())];
        let stored = claude_models(&typed);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&stored).unwrap(), serde_json::json!({ "main": "gw/sonnet-5", "opus": "gw/opus-5" }));
        // What is stored is read back as what was typed.
        assert_eq!(summary(&models_of(AgentType::ClaudeCode, Some(&stored))).as_deref(), Some("main: gw/sonnet-5 · opus: gw/opus-5"));
        // None given: nothing is stored, which clears what was.
        assert_eq!(claude_models(&[("main", String::new())]), "");
        assert_eq!(summary(&Models::Claude(Vec::new())), None);
        assert_eq!(summary(&Models::Plain(String::new())), None);
        assert_eq!(summary(&Models::Plain("gemini-3-pro".into())).as_deref(), Some("gemini-3-pro"));
    }

    #[test]
    fn the_words_are_there_and_all_three_agents_are_bound() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for (_, label) in CLAUDE_MODELS {
            assert!(catalog.has(&format!("ModelProviderSettings.{label}")), "{label}");
        }
        for key in ["note", "use", "inUse", "useHint", "stopUsing", "bound", "unbound", "codexLater", "codexModels"] {
            assert!(catalog.has(&format!("Native.providers.{key}")), "{key}");
        }
        let bound: Vec<bool> = AGENTS.into_iter().map(codeg_lib::native_api::binds_model_providers).collect();
        assert_eq!(bound, [true, true, true]);
    }
}
