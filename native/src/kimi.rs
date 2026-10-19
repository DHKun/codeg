//! Kimi Code's part of the config page.
//!
//! `kimi acp` opens a session only when it finds a stored login token, and
//! takes no API key on its own. So for a key, the application writes a
//! provider and a model of its own into `~/.kimi-code/config.toml` and seeds
//! a token of its own that satisfies that check, while what is asked of a
//! model goes through the key; signing in through a Kimi account takes both
//! out again, so that a real `kimi login` decides. One or the other holds,
//! never both: the core keeps it so (`acp_update_kimi_code_config`), and
//! clears the `KIMI_MODEL_*` variables of the environment, which Kimi reads
//! before its file and which would otherwise win over it.
//!
//! The form is read back from what the core makes of the file (its
//! projection, which is what the agent's listing carries as Kimi's config).
//! Six kinds of provider can be written (Kimi's own, OpenAI's two APIs,
//! Anthropic, Gemini, Vertex AI), with the key inline or in the provider's
//! environment; whether it reasons, at which levels and which by default.
//! What the endpoint lets the key use can be asked of it ("test and list
//! models"): an endpoint the user typed. The file can also be written whole,
//! as typed, in place of all of that.
//!
//! The key is the user's own, shown masked, and not logged.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::native_api::KimiConfig;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;

use crate::agent_env::Env;
use crate::agent_forms::Saved;
use crate::core::Core;
use crate::i18n::Catalog;

/// What the core makes of Kimi's `config.toml`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Managed {
    pub interface_type: Option<String>,
    pub base_url: Option<String>,
    pub key: Option<String>,
    pub auth_type: Option<String>,
    pub model_id: Option<String>,
    pub max_context_size: Option<i64>,
    pub vertex_project: Option<String>,
    pub vertex_location: Option<String>,
    pub capabilities: Option<Vec<String>>,
    pub support_efforts: Option<Vec<String>>,
    pub default_effort: Option<String>,
    /// The file has the application's provider and model.
    pub has_managed_block: bool,
    /// A token `kimi acp` takes is there.
    pub credential_present: bool,
    /// And it is the application's, not a real login's.
    pub credential_synthetic: bool,
    pub raw_config_toml: Option<String>,
}

/// From the projection's text. What cannot be read is nothing set.
pub fn managed_of(json: &str) -> Managed {
    serde_json::from_str(json).unwrap_or_default()
}

/// A kind of provider Kimi can be pointed at.
pub struct Interface {
    /// What Kimi's file calls it.
    pub wire: &'static str,
    /// Its name (a product's, not translated).
    pub label: &'static str,
    /// The address put in when it is chosen; empty for the SDK's own.
    pub address: &'static str,
    /// Signs in with a key (Vertex AI does with Google's own credentials).
    pub key: bool,
    /// Has no address of its own to fall back to.
    pub needs_address: bool,
}

pub const INTERNATIONAL: &str = "https://api.moonshot.ai/v1";
pub const CHINA: &str = "https://api.moonshot.cn/v1";

pub const INTERFACES: [Interface; 6] = [
    Interface { wire: "kimi", label: "Kimi / Moonshot", address: INTERNATIONAL, key: true, needs_address: false },
    Interface { wire: "openai", label: "OpenAI (Chat Completions)", address: "https://api.openai.com/v1", key: true, needs_address: true },
    Interface { wire: "openai_responses", label: "OpenAI (Responses)", address: "https://api.openai.com/v1", key: true, needs_address: true },
    Interface { wire: "anthropic", label: "Anthropic", address: "", key: true, needs_address: false },
    Interface { wire: "google-genai", label: "Google Gemini", address: "", key: true, needs_address: false },
    Interface { wire: "vertexai", label: "Google Vertex AI", address: "", key: false, needs_address: false },
];

/// What Kimi's schema requires of a model's context, when none is given.
pub const DEFAULT_CONTEXT: i64 = 262_144;

/// The reasoning levels offered at a click; others can be typed.
pub const EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The environment's names Kimi reads before its file.
const OVERRIDING: [&str; 3] = ["KIMI_MODEL_BASE_URL", "KIMI_MODEL_API_KEY", "KIMI_MODEL_NAME"];

/// How Kimi signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    ApiKey,
    Login,
}

/// Where Kimi's own provider is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    International,
    China,
    /// Any endpoint that speaks OpenAI's API.
    Custom,
}

impl Region {
    pub const ALL: [Region; 3] = [Region::International, Region::China, Region::Custom];

    fn label(self) -> &'static str {
        match self {
            Region::International => "regionInternational",
            Region::China => "regionChina",
            Region::Custom => "endpointCustom",
        }
    }
}

/// Which of Kimi's endpoints an address is.
pub fn region_of(address: &str) -> Region {
    let address = address.trim().to_lowercase();
    match () {
        _ if address.is_empty() || address.contains("moonshot.ai") => Region::International,
        _ if address.contains("moonshot.cn") => Region::China,
        _ => Region::Custom,
    }
}

/// The interface of this name, or Kimi's own.
pub fn interface(wire: &str) -> &'static Interface {
    INTERFACES.iter().find(|interface| interface.wire == wire).unwrap_or(&INTERFACES[0])
}

/// Everything the form holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub mode: Mode,
    pub interface: &'static str,
    pub region: Region,
    /// The address, where it is typed (a custom one for Kimi's own, any for the others).
    pub address: String,
    /// The key in the provider's environment rather than inline.
    pub key_in_env: bool,
    pub key: String,
    pub model: String,
    pub context: String,
    pub vertex_project: String,
    pub vertex_location: String,
    pub reasoning: bool,
    pub always: bool,
    pub efforts: Vec<String>,
    pub default_effort: String,
}

/// The form as the file has it. The application's block decides the mode;
/// without one, a real login is the login, and otherwise the key form.
pub fn draft_of(managed: &Managed) -> Draft {
    let interface = interface(managed.interface_type.as_deref().unwrap_or("kimi"));
    let capabilities = managed.capabilities.clone().unwrap_or_default();
    let always = capabilities.iter().any(|capability| capability == "always_thinking");
    Draft {
        mode: if !managed.has_managed_block && managed.credential_present && !managed.credential_synthetic { Mode::Login } else { Mode::ApiKey },
        interface: interface.wire,
        region: region_of(managed.base_url.as_deref().unwrap_or_default()),
        address: managed.base_url.clone().unwrap_or_else(|| interface.address.to_string()),
        key_in_env: managed.auth_type.as_deref() == Some("env"),
        key: managed.key.clone().unwrap_or_default(),
        model: managed.model_id.clone().unwrap_or_default(),
        context: managed.max_context_size.unwrap_or(DEFAULT_CONTEXT).to_string(),
        vertex_project: managed.vertex_project.clone().unwrap_or_default(),
        vertex_location: managed.vertex_location.clone().unwrap_or_default(),
        reasoning: always || capabilities.iter().any(|capability| capability == "thinking"),
        always,
        efforts: managed.support_efforts.clone().unwrap_or_default(),
        default_effort: managed.default_effort.clone().unwrap_or_default(),
    }
}

/// The address that is written: Kimi's own by its region, the typed one otherwise.
pub fn address_of(draft: &Draft) -> String {
    match (draft.interface, draft.region) {
        ("kimi", Region::International) => INTERNATIONAL.to_string(),
        ("kimi", Region::China) => CHINA.to_string(),
        _ => draft.address.trim().to_string(),
    }
}

/// A field of the form that can be wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Address,
    Key,
    Model,
    Context,
    VertexProject,
    DefaultEffort,
}

/// What is wrong with the form, each with the catalog's name for why
/// (under `AcpAgentSettings.kimiCode`): what the core would refuse, and what
/// it would only paper over. The login has nothing to be wrong.
pub fn faults(draft: &Draft) -> Vec<(Field, &'static str)> {
    if draft.mode == Mode::Login {
        return Vec::new();
    }
    let mut faults = Vec::new();
    let kind = interface(draft.interface);
    let address = address_of(draft);
    let needs = if draft.interface == "kimi" { draft.region == Region::Custom } else { kind.needs_address };
    let web = |address: &str| {
        let lower = address.to_ascii_lowercase();
        ["http://", "https://"].iter().any(|scheme| lower.strip_prefix(scheme).is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace)))
    };
    if needs && address.is_empty() {
        faults.push((Field::Address, "errorBaseUrlRequired"));
    } else if !address.is_empty() && !web(&address) {
        faults.push((Field::Address, "errorBaseUrlInvalid"));
    }
    match (kind.key, draft.key.trim()) {
        (true, "") => faults.push((Field::Key, "errorApiKeyRequired")),
        (true, key) if key.contains(['\n', '\r']) => faults.push((Field::Key, "errorApiKeyInvalid")),
        (false, _) if draft.vertex_project.trim().is_empty() => faults.push((Field::VertexProject, "errorVertexProjectRequired")),
        _ => {}
    }
    if draft.model.trim().is_empty() {
        faults.push((Field::Model, "errorModelRequired"));
    }
    match draft.context.trim() {
        "" => faults.push((Field::Context, "errorMaxContextRequired")),
        context if !context.bytes().all(|byte| byte.is_ascii_digit()) || context.parse::<i64>().map_or(true, |context| context < 1) => faults.push((Field::Context, "errorMaxContextInvalid")),
        _ => {}
    }
    let default = draft.default_effort.trim();
    if draft.reasoning && !default.is_empty() && !draft.efforts.is_empty() && !draft.efforts.iter().any(|effort| effort == default) {
        faults.push((Field::DefaultEffort, "errorDefaultEffortUnlisted"));
    }
    faults
}

/// What is sent for the form, as the web front end sends it. Reasoning
/// switched off sends no levels, so that the file declares nothing.
pub fn config_of(draft: &Draft) -> KimiConfig {
    if draft.mode == Mode::Login {
        return KimiConfig { mode: "login".into(), ..Default::default() };
    }
    let kind = interface(draft.interface);
    let vertex = kind.wire == "vertexai";
    KimiConfig {
        mode: "apikey".into(),
        interface_type: Some(kind.wire.to_string()),
        auth_type: kind.key.then(|| if draft.key_in_env { "env" } else { "api_key" }.to_string()),
        base_url: Some(address_of(draft)),
        api_key: kind.key.then(|| draft.key.clone()),
        model: Some(draft.model.clone()),
        max_context_size: draft.context.trim().parse().ok(),
        vertex_project: vertex.then(|| draft.vertex_project.clone()),
        vertex_location: vertex.then(|| draft.vertex_location.clone()),
        raw_config_toml: None,
        reasoning_enabled: Some(draft.reasoning),
        always_thinking: Some(draft.reasoning && draft.always),
        support_efforts: Some(if draft.reasoning { draft.efforts.clone() } else { Vec::new() }),
        default_effort: Some(draft.default_effort.trim().to_string()).filter(|effort| draft.reasoning && !effort.is_empty()),
    }
}

/// The names of the environment that would win over the file, where set.
pub fn overriding(env: &Env) -> Vec<&'static str> {
    OVERRIDING.into_iter().filter(|name| env.get(*name).is_some_and(|value| !value.trim().is_empty())).collect()
}

/// What the file holds now, in a line: none without the application's block.
pub fn summary(managed: &Managed) -> Option<String> {
    managed.has_managed_block.then(|| {
        let mut parts = vec![interface(managed.interface_type.as_deref().unwrap_or("kimi")).label.to_string()];
        parts.extend(managed.base_url.clone());
        parts.extend(managed.model_id.clone());
        parts.push(format!("{} tokens", managed.max_context_size.unwrap_or(DEFAULT_CONTEXT)));
        parts.join(" · ")
    })
}

/// What asking the endpoint for its models came to, and what it was asked with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub address: String,
    pub key: String,
    pub models: Result<Vec<String>, String>,
}

pub struct KimiForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    managed: Managed,
    env: Env,
    mode: Mode,
    interface: &'static str,
    region: Region,
    key_in_env: bool,
    reasoning: bool,
    always: bool,
    efforts: Vec<String>,
    default_effort: String,
    address: Entity<InputState>,
    key: Entity<InputState>,
    model: Entity<InputState>,
    context: Entity<InputState>,
    vertex_project: Entity<InputState>,
    vertex_location: Entity<InputState>,
    effort: Entity<InputState>,
    raw: Entity<TextareaState>,
    /// Errors are said once a save was tried, not while the form is filled in.
    tried: bool,
    probe: Option<Probe>,
    probing: bool,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for KimiForm {}

impl KimiForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = |key: &str| catalog.t(&format!("AcpAgentSettings.kimiCode.{key}"));
        let mut input = |placeholder: String, masked: bool, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder));
        let fields = (
            input(String::new(), false, cx),
            input("sk-...".into(), true, cx),
            input("kimi-k2.7-code".into(), false, cx),
            input(DEFAULT_CONTEXT.to_string(), false, cx),
            input("my-gcp-project".into(), false, cx),
            input("us-central1".into(), false, cx),
            input(t("effortsCustomPlaceholder"), false, cx),
        );
        let raw = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 20).placeholder(t("rawEditorPlaceholder")));
        let (address, key, model, context, vertex_project, vertex_location, effort) = fields;
        Self {
            core,
            catalog,
            managed: Managed::default(),
            env: Env::new(),
            mode: Mode::ApiKey,
            interface: "kimi",
            region: Region::International,
            key_in_env: false,
            reasoning: false,
            always: false,
            efforts: Vec::new(),
            default_effort: String::new(),
            address,
            key,
            model,
            context,
            vertex_project,
            vertex_location,
            effort,
            raw,
            tried: false,
            probe: None,
            probing: false,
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
        self.busy || self.probing
    }

    pub fn probe(&self) -> Option<&Probe> {
        self.probe.as_ref()
    }

    /// Show what the core read of Kimi's file, and its environment.
    pub fn set(&mut self, managed: &Managed, env: &Env, window: &mut Window, cx: &mut Context<Self>) {
        let draft = draft_of(managed);
        self.managed = managed.clone();
        self.env = env.clone();
        self.mode = draft.mode;
        self.interface = draft.interface;
        self.region = draft.region;
        self.key_in_env = draft.key_in_env;
        self.reasoning = draft.reasoning;
        self.always = draft.always;
        self.efforts = draft.efforts;
        self.default_effort = draft.default_effort;
        self.tried = false;
        for (input, value) in [
            (&self.address, draft.address),
            (&self.key, draft.key),
            (&self.model, draft.model),
            (&self.context, draft.context),
            (&self.vertex_project, draft.vertex_project),
            (&self.vertex_location, draft.vertex_location),
        ] {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        let raw = managed.raw_config_toml.clone().unwrap_or_default();
        self.raw.update(cx, |state, cx| state.set_value(raw, window, cx));
        cx.notify();
    }

    /// What the form holds.
    pub fn draft(&self, cx: &App) -> Draft {
        let typed = |input: &Entity<InputState>| input.read(cx).value().to_string();
        Draft {
            mode: self.mode,
            interface: self.interface,
            region: self.region,
            address: typed(&self.address),
            key_in_env: self.key_in_env,
            key: typed(&self.key),
            model: typed(&self.model),
            context: typed(&self.context),
            vertex_project: typed(&self.vertex_project),
            vertex_location: typed(&self.vertex_location),
            reasoning: self.reasoning,
            always: self.always,
            efforts: self.efforts.clone(),
            default_effort: self.default_effort.clone(),
        }
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    /// The kind of provider, with its address put in.
    pub fn set_interface(&mut self, wire: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.interface = wire;
        let address = interface(wire).address.to_string();
        self.region = Region::International;
        self.address.update(cx, |state, cx| state.set_value(address, window, cx));
        cx.notify();
    }

    pub fn set_region(&mut self, region: Region, window: &mut Window, cx: &mut Context<Self>) {
        self.region = region;
        // A custom endpoint starts empty: Kimi's own address is not one.
        if region == Region::Custom && region_of(self.address.read(cx).value().as_ref()) != Region::Custom {
            self.address.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    pub fn toggle_key_in_env(&mut self, cx: &mut Context<Self>) {
        self.key_in_env = !self.key_in_env;
        cx.notify();
    }

    pub fn toggle_reasoning(&mut self, cx: &mut Context<Self>) {
        self.reasoning = !self.reasoning;
        cx.notify();
    }

    pub fn toggle_always(&mut self, cx: &mut Context<Self>) {
        self.always = !self.always;
        cx.notify();
    }

    /// Offer a level, or no longer. One no longer offered is no longer the default.
    pub fn toggle_effort(&mut self, effort: &str, cx: &mut Context<Self>) {
        match self.efforts.iter().position(|offered| offered == effort) {
            Some(at) => {
                self.efforts.remove(at);
                if self.default_effort == effort {
                    self.default_effort.clear();
                }
            }
            None => self.efforts.push(effort.to_string()),
        }
        cx.notify();
    }

    /// Offer the level typed.
    pub fn add_effort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let effort = self.effort.read(cx).value().trim().to_string();
        if !effort.is_empty() && !self.efforts.contains(&effort) {
            self.efforts.push(effort);
        }
        self.effort.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        cx.notify();
    }

    pub fn set_default_effort(&mut self, effort: String, cx: &mut Context<Self>) {
        self.default_effort = effort;
        cx.notify();
    }

    /// Use a model the endpoint listed.
    pub fn pick_model(&mut self, model: String, window: &mut Window, cx: &mut Context<Self>) {
        self.model.update(cx, |state, cx| state.set_value(model, window, cx));
        cx.notify();
    }

    /// Ask the endpoint which models the key may use: a test of the key as well.
    pub fn list_models(&mut self, cx: &mut Context<Self>) {
        if self.probing {
            return;
        }
        let draft = self.draft(cx);
        let (address, key) = (address_of(&draft), draft.key.trim().to_string());
        if address.is_empty() || key.is_empty() {
            self.probe = Some(Probe { address, key, models: Err(self.t("kimiCode.fetchModelsNeedsKey").to_string()) });
            cx.notify();
            return;
        }
        self.probing = true;
        let core = self.core.clone();
        let asked = (address.clone(), key.clone());
        let listed = self.core.spawn(async move { core.kimi_models(asked.0, asked.1).await });
        cx.spawn(async move |this, cx| {
            let models = listed.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.probing = false;
                tracing::info!("[native] kimi models listed={}", models.as_ref().map_or(0, Vec::len));
                this.probe = Some(Probe { address, key, models });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Store the form: what is wrong is said first, and nothing is written.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        self.tried = true;
        if !faults(&draft).is_empty() {
            self.said = Some((self.t("kimiCode.fixErrorsFirst"), true));
            cx.notify();
            return;
        }
        self.write(config_of(&draft), cx);
    }

    /// Write the file whole, as typed in the advanced box.
    pub fn save_raw(&mut self, cx: &mut Context<Self>) {
        let raw = self.raw.read(cx).value().to_string();
        self.write(KimiConfig { mode: "raw".into(), raw_config_toml: Some(raw), ..Default::default() }, cx);
    }

    fn write(&mut self, config: KimiConfig, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_kimi(config).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(_) => (this.t("toasts.kimiCodeSaved"), false),
                    Err(error) => (format!("{}: {error}", this.t("toasts.saveKimiCodeFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for KimiForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = self.draft(cx);
        let faults = if self.tried { faults(&draft) } else { Vec::new() };
        let theme = cx.theme();
        let (muted, danger, success, warning, mono) = (theme.muted_foreground, theme.danger, theme.success, theme.warning, theme.mono_font_family.clone());
        let t = |key: &str| self.t(&format!("kimiCode.{key}"));
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let fault = |field: Field| faults.iter().find(|(wrong, _)| *wrong == field).map(|(_, why)| div().text_xs().text_color(danger).child(t(why)));
        let field = |id: &'static str, name: &str, input: &Entity<InputState>, hint: Option<&str>, wrong: Field| {
            v_flex().gap_1().child(label(t(name))).child(div().id(id).test_support().child(Input::new(input).small())).children(hint.map(|hint| label(t(hint)))).children(fault(wrong))
        };
        let chip = |id: SharedString, on: bool, text: SharedString| Button::new(id).xsmall().selected(on).when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(text).disabled(self.busy);
        let tick = |id: &'static str, on: bool, text: SharedString| h_flex().id(id).test_support().gap_2().items_center().cursor_pointer().text_xs().child(div().flex_none().child(if on { "☑" } else { "☐" })).child(text);
        let kind = interface(self.interface);
        let modes = [(Mode::ApiKey, "authModeApiKey"), (Mode::Login, "authModeLogin")].into_iter().enumerate().map(|(index, (mode, name))| {
            div().id(("kimi-mode", index)).test_support().child(chip(format!("kimi-mode-button-{index}").into(), self.mode == mode, t(name)).on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx))))
        });
        let interfaces = INTERFACES.iter().enumerate().map(|(index, choice)| {
            let wire = choice.wire;
            div().id(("kimi-interface", index)).test_support().child(chip(format!("kimi-interface-button-{index}").into(), self.interface == wire, choice.label.into()).on_click(cx.listener(move |this, _, window, cx| this.set_interface(wire, window, cx))))
        });
        let regions = Region::ALL.into_iter().enumerate().map(|(index, region)| {
            div().id(("kimi-region", index)).test_support().child(chip(format!("kimi-region-button-{index}").into(), self.region == region, t(region.label())).on_click(cx.listener(move |this, _, window, cx| this.set_region(region, window, cx))))
        });
        let typed_address = self.interface != "kimi" || self.region == Region::Custom;
        // What the endpoint said, while it still answers for what is typed.
        let probe = self.probe.clone().filter(|probe| probe.address == address_of(&draft) && probe.key == draft.key.trim()).map(|probe| match probe.models {
            Ok(models) if models.is_empty() => v_flex().child(div().text_xs().text_color(success).child(t("fetchModelsEmpty"))),
            Ok(models) => {
                let listed = !draft.model.trim().is_empty() && !models.iter().any(|model| model == draft.model.trim());
                v_flex()
                    .gap_1()
                    .child(div().id("kimi-models-ok").test_support().text_xs().text_color(success).child(self.catalog.tf("AcpAgentSettings.kimiCode.fetchModelsOk", &[("count", models.len().into())])))
                    .child(h_flex().gap_1().flex_wrap().children(models.into_iter().enumerate().map(|(index, model)| {
                        let pick = model.clone();
                        div().id(("kimi-model-pick", index)).test_support().child(chip(format!("kimi-model-pick-button-{index}").into(), draft.model.trim() == model, model.into()).on_click(cx.listener(move |this, _, window, cx| this.pick_model(pick.clone(), window, cx))))
                    })))
                    .when(listed, |probe| probe.child(div().text_xs().text_color(warning).child(t("modelNotInList"))))
            }
            Err(why) => v_flex().child(div().id("kimi-models-failed").test_support().text_xs().text_color(danger).child(SharedString::from(format!("{}: {why}", t("fetchModelsFailed")))))
        });
        let efforts: Vec<String> = EFFORTS.iter().map(|effort| effort.to_string()).chain(self.efforts.iter().filter(|effort| !EFFORTS.contains(&effort.as_str())).cloned()).collect();
        let effort_chips = efforts.iter().enumerate().map(|(index, effort)| {
            let (on, effort) = (self.efforts.contains(effort), effort.clone());
            div().id(("kimi-effort", index)).test_support().child(chip(format!("kimi-effort-button-{index}").into(), on, effort.clone().into()).on_click(cx.listener(move |this, _, _, cx| this.toggle_effort(&effort, cx))))
        });
        let defaults = std::iter::once(String::new()).chain(self.efforts.iter().cloned()).enumerate().map(|(index, effort)| {
            let name: SharedString = if effort.is_empty() { t("defaultEffortAuto") } else { effort.clone().into() };
            div().id(("kimi-default-effort", index)).test_support().child(chip(format!("kimi-default-effort-button-{index}").into(), self.default_effort == effort, name).on_click(cx.listener(move |this, _, _, cx| this.set_default_effort(effort.clone(), cx))))
        });
        let gate = match (self.managed.has_managed_block && self.managed.credential_synthetic, self.managed.credential_present && !self.managed.credential_synthetic) {
            (true, _) => Some(t("gateReadyApiKey")),
            (_, true) => Some(t("gateReadyLogin")),
            _ => None,
        };
        let overriding = overriding(&self.env);
        let key_form = v_flex()
            .gap_2()
            .child(label(t("interfaceTypeLabel")))
            .child(h_flex().gap_1().flex_wrap().children(interfaces))
            .child(label(t("interfaceTypeHint")))
            .when(self.interface == "kimi", |form| form.child(label(t("endpointLabel"))).child(h_flex().gap_1().flex_wrap().children(regions)).child(label(t("endpointHint"))))
            .when(typed_address, |form| form.child(field("kimi-address", "baseUrlLabel", &self.address, Some("baseUrlHint"), Field::Address)))
            .when(!typed_address, |form| form.children(fault(Field::Address)))
            .when(kind.key, |form| form.child(field("kimi-key", "apiKeyLabel", &self.key, Some("apiKeyHint"), Field::Key)))
            .when(!kind.key, |form| {
                form.child(field("kimi-vertex-project", "vertexProjectLabel", &self.vertex_project, None, Field::VertexProject))
                    .child(v_flex().gap_1().child(label(t("vertexLocationLabel"))).child(div().id("kimi-vertex-location").test_support().child(Input::new(&self.vertex_location).small())))
                    .child(label(t("vertexHint")))
            })
            .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("modelTitle")))
            .child(field("kimi-model", "modelLabel", &self.model, Some("modelHint"), Field::Model))
            .when(kind.key, |form| {
                form.child(h_flex().child(div().id("kimi-list-models").test_support().child(
                    Button::new("kimi-list-models-button").outline().xsmall().label(t("fetchModels")).disabled(self.probing || self.busy).on_click(cx.listener(|this, _, _, cx| this.list_models(cx))),
                )))
                .children(probe)
            })
            .child(field("kimi-context", "maxContextLabel", &self.context, Some("maxContextHint"), Field::Context))
            .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("reasoningTitle")))
            .child(tick("kimi-reasoning", self.reasoning, t("reasoningEnableLabel")).on_click(cx.listener(|this, _, _, cx| this.toggle_reasoning(cx))))
            .child(label(t("reasoningDescription")))
            .when(self.reasoning, |form| {
                form.child(label(t("effortsLabel")))
                    .child(h_flex().gap_1().flex_wrap().children(effort_chips))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().id("kimi-effort-custom").test_support().w_48().child(Input::new(&self.effort).small()))
                            .child(Button::new("kimi-effort-add-button").ghost().xsmall().label(t("effortsAdd")).on_click(cx.listener(|this, _, window, cx| this.add_effort(window, cx)))),
                    )
                    .child(label(t(if self.efforts.is_empty() { "effortsEmptyHint" } else { "effortsHint" })))
                    .child(label(t("defaultEffortLabel")))
                    .child(h_flex().gap_1().flex_wrap().children(defaults))
                    .children(fault(Field::DefaultEffort))
                    .child(tick("kimi-always", self.always, t("alwaysThinkingLabel")).on_click(cx.listener(|this, _, _, cx| this.toggle_always(cx))))
            })
            .when(kind.key, |form| {
                form.child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("advancedTitle"))).child(label(t("authTypeLabel"))).child(
                    h_flex()
                        .gap_1()
                        .child(div().id("kimi-key-inline").test_support().child(chip("kimi-key-inline-button".into(), !self.key_in_env, t("authTypeApiKey")).on_click(cx.listener(|this, _, _, cx| {
                            if this.key_in_env {
                                this.toggle_key_in_env(cx)
                            }
                        }))))
                        .child(div().id("kimi-key-env").test_support().child(chip("kimi-key-env-button".into(), self.key_in_env, t("authTypeEnv")).on_click(cx.listener(|this, _, _, cx| {
                            if !this.key_in_env {
                                this.toggle_key_in_env(cx)
                            }
                        })))),
                )
                .child(label(t("authTypeHint")))
            });
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("configManagement")))
            .child(label(t("configDescription")))
            .child(div().id("kimi-summary").test_support().text_xs().font_family(mono.clone()).child(match summary(&self.managed) {
                Some(summary) => SharedString::from(format!("{}: {summary}", t("summaryLabel"))),
                None => t("statusUnconfigured"),
            }))
            .children(gate.map(|gate| div().text_xs().text_color(success).child(gate)))
            .when(!overriding.is_empty(), |form| form.child(div().text_xs().text_color(warning).child(self.catalog.tf("AcpAgentSettings.kimiCode.envOverrideWarning", &[("keys", overriding.join(", ").into())]))))
            .child(label(t("authModeLabel")))
            .child(h_flex().gap_1().children(modes))
            .when(self.mode == Mode::Login, |form| form.child(label(t("loginHint"))))
            .when(self.mode == Mode::ApiKey, |form| form.child(label(t("authModeApiKeyHint"))).child(key_form))
            .child(h_flex().child(div().id("kimi-save").test_support().child(
                Button::new("kimi-save-button").primary().small().label(self.t("actions.saveConfigManagement")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().id("kimi-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("rawEditorLabel")))
            .child(div().text_xs().text_color(warning).child(t("rawEditorWarning")))
            .child(div().id("kimi-raw").test_support().font_family(mono).child(Textarea::new(&self.raw)))
            .child(h_flex().child(div().id("kimi-raw-save").test_support().child(
                Button::new("kimi-raw-save-button").outline().small().label(SharedString::from(self.catalog.t("Native.agentConfig.overwrite"))).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save_raw(cx))),
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::{address_of, config_of, draft_of, faults, managed_of, overriding, region_of, summary, Field, Mode, Region, EFFORTS, INTERFACES};
    use crate::agent_env::Env;

    #[test]
    fn the_form_is_read_from_what_the_core_makes_of_the_file() {
        let managed = managed_of(
            r#"{"interfaceType":"openai","baseUrl":"https://gw.example/v1","key":"sk-1","authType":"env","modelId":"m1","maxContextSize":131072,
                "capabilities":["always_thinking"],"supportEfforts":["low","high"],"defaultEffort":"high","hasManagedBlock":true,"credentialPresent":true,"credentialSynthetic":true}"#,
        );
        let draft = draft_of(&managed);
        assert_eq!((draft.mode, draft.interface, draft.region, draft.address.as_str()), (Mode::ApiKey, "openai", Region::Custom, "https://gw.example/v1"));
        assert_eq!((draft.key_in_env, draft.key.as_str(), draft.model.as_str(), draft.context.as_str()), (true, "sk-1", "m1", "131072"));
        assert_eq!((draft.reasoning, draft.always, draft.efforts.clone(), draft.default_effort.as_str()), (true, true, vec!["low".to_string(), "high".into()], "high"));
        assert_eq!(summary(&managed).as_deref(), Some("OpenAI (Chat Completions) · https://gw.example/v1 · m1 · 131072 tokens"));
        // A real login and no block of the application's: the login.
        let login = managed_of(r#"{"hasManagedBlock":false,"credentialPresent":true,"credentialSynthetic":false}"#);
        assert_eq!((draft_of(&login).mode, summary(&login)), (Mode::Login, None));
        // Nothing at all: the key form, for Kimi's own, at its international endpoint, with the schema's context.
        let nothing = draft_of(&managed_of("not json"));
        assert_eq!((nothing.mode, nothing.interface, nothing.region, nothing.address.as_str(), nothing.context.as_str()), (Mode::ApiKey, "kimi", Region::International, "https://api.moonshot.ai/v1", "262144"));
        assert_eq!([region_of(""), region_of("https://api.moonshot.cn/v1"), region_of("https://api.moonshot.ai/v1"), region_of("http://127.0.0.1:9")], [Region::International, Region::China, Region::International, Region::Custom]);
    }

    #[test]
    fn what_is_wrong_is_said_and_what_is_right_is_sent_as_the_web_front_end_sends_it() {
        let mut draft = draft_of(&managed_of("{}"));
        let wrong = |draft: &super::Draft| faults(draft).into_iter().map(|(field, _)| field).collect::<Vec<_>>();
        assert_eq!(wrong(&draft), [Field::Key, Field::Model]);
        draft.key = "sk\n1".into();
        draft.model = "kimi-k2".into();
        draft.context = "0".into();
        assert_eq!(faults(&draft), [(Field::Key, "errorApiKeyInvalid"), (Field::Context, "errorMaxContextInvalid")]);
        draft.key = "sk-1".into();
        draft.context = "131072".into();
        // A custom endpoint for Kimi's own needs its address, and an address that is one.
        draft.region = Region::Custom;
        draft.address = "".into();
        assert_eq!(wrong(&draft), [Field::Address]);
        draft.address = "gw.example".into();
        assert_eq!(faults(&draft), [(Field::Address, "errorBaseUrlInvalid")]);
        draft.address = "http://127.0.0.1:9/v1".into();
        // A default level that is not offered.
        draft.reasoning = true;
        draft.efforts = vec!["low".into()];
        draft.default_effort = "high".into();
        assert_eq!(wrong(&draft), [Field::DefaultEffort]);
        draft.default_effort = "low".into();
        assert!(faults(&draft).is_empty());
        let sent = config_of(&draft);
        assert_eq!((sent.mode.as_str(), sent.interface_type.as_deref(), sent.auth_type.as_deref(), sent.base_url.as_deref()), ("apikey", Some("kimi"), Some("api_key"), Some("http://127.0.0.1:9/v1")));
        assert_eq!((sent.api_key.as_deref(), sent.model.as_deref(), sent.max_context_size), (Some("sk-1"), Some("kimi-k2"), Some(131072)));
        assert_eq!((sent.reasoning_enabled, sent.always_thinking, sent.support_efforts.clone(), sent.default_effort.as_deref()), (Some(true), Some(false), Some(vec!["low".to_string()]), Some("low")));
        // Reasoning off: no levels, no default. Kimi's own regions write their own addresses.
        draft.reasoning = false;
        draft.region = Region::China;
        let sent = config_of(&draft);
        assert_eq!((sent.support_efforts, sent.default_effort, sent.base_url.as_deref()), (Some(Vec::new()), None, Some("https://api.moonshot.cn/v1")));
        // Vertex AI: no key, a project.
        draft.interface = "vertexai";
        draft.vertex_project = "".into();
        assert_eq!(wrong(&draft), [Field::VertexProject]);
        draft.vertex_project = "p".into();
        let sent = config_of(&draft);
        assert_eq!((sent.api_key, sent.auth_type, sent.vertex_project.as_deref()), (None, None, Some("p")));
        assert_eq!(address_of(&draft), "http://127.0.0.1:9/v1".to_string());
        // The login has nothing to be wrong and sends nothing else.
        draft.mode = Mode::Login;
        draft.model.clear();
        assert!(faults(&draft).is_empty());
        let login = config_of(&draft);
        assert_eq!((login.mode.as_str(), login.model, login.api_key), ("login", None, None));
        let env: Env = [("KIMI_MODEL_NAME".to_string(), "x".to_string()), ("KIMI_MODEL_API_KEY".to_string(), " ".to_string())].into_iter().collect();
        assert_eq!(overriding(&env), ["KIMI_MODEL_NAME"]);
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for key in [
            "configManagement", "configDescription", "statusUnconfigured", "summaryLabel", "gateReadyApiKey", "gateReadyLogin", "envOverrideWarning", "authModeLabel", "authModeApiKey", "authModeLogin", "authModeApiKeyHint",
            "loginHint", "interfaceTypeLabel", "interfaceTypeHint", "endpointLabel", "endpointCustom", "endpointHint", "regionInternational", "regionChina", "baseUrlLabel", "baseUrlHint", "apiKeyLabel", "apiKeyHint",
            "vertexProjectLabel", "vertexLocationLabel", "vertexHint", "modelTitle", "modelLabel", "modelHint", "maxContextLabel", "maxContextHint", "fetchModels", "fetchModelsOk", "fetchModelsEmpty", "fetchModelsFailed",
            "fetchModelsNeedsKey", "modelNotInList", "reasoningTitle", "reasoningEnableLabel", "reasoningDescription", "effortsLabel", "effortsHint", "effortsEmptyHint", "effortsCustomPlaceholder", "effortsAdd",
            "defaultEffortLabel", "defaultEffortAuto", "alwaysThinkingLabel", "fixErrorsFirst", "errorModelRequired", "errorMaxContextRequired", "errorMaxContextInvalid", "errorApiKeyRequired", "errorApiKeyInvalid",
            "errorBaseUrlRequired", "errorBaseUrlInvalid", "errorVertexProjectRequired", "errorDefaultEffortUnlisted", "advancedTitle", "authTypeLabel", "authTypeApiKey", "authTypeEnv", "authTypeHint", "rawEditorLabel",
            "rawEditorWarning", "rawEditorPlaceholder",
        ] {
            assert!(catalog.has(&format!("AcpAgentSettings.kimiCode.{key}")), "{key}");
        }
        assert!(catalog.has("Native.agentConfig.overwrite"));
        assert_eq!((INTERFACES.len(), EFFORTS.len()), (6, 6));
    }
}
