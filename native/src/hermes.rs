//! Hermes's part of the config page.
//!
//! Hermes keeps its credentials in `~/.hermes/.env` and its settings in
//! `~/.hermes/config.yaml`. The core reads both into one projection (the
//! agent listing's config for Hermes) and writes them from the provider,
//! key, model and address chosen here (`acp_update_hermes_config_core`,
//! through the wrapper file): a provider's key goes into `.env` under the
//! name Hermes reads for it, a custom endpoint's into `config.yaml` inline.
//! A key left empty, or a provider that signs in otherwise, leaves the
//! stored key as it is, so that switching providers wipes nothing; and
//! choosing another provider empties the key shown, so that one
//! provider's key is never written as another's.
//!
//! Providers that sign in through OAuth, and AWS, are set up by Hermes's own
//! interactive setup, which needs a terminal: it is started in one of the
//! application's terminals, or its command copied. `config.yaml` can also be
//! written whole, as typed.
//!
//! The key is the user's own, shown masked, and not logged.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::native_api::HermesConfig;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;

use crate::agent_forms::{RunInTerminal, Saved};
use crate::core::Core;
use crate::i18n::Catalog;

/// How a provider signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    ApiKey,
    OAuth,
    Aws,
}

impl Kind {
    fn group(self) -> &'static str {
        match self {
            Kind::ApiKey => "groupApiKey",
            Kind::OAuth => "groupOauth",
            Kind::Aws => "groupAws",
        }
    }
}

/// The providers Hermes knows: its name for each, theirs, whether an
/// address must be given, and how it signs in.
pub const PROVIDERS: [(&str, &str, bool, Kind); 39] = [
    ("openrouter", "OpenRouter", false, Kind::ApiKey),
    ("openai-api", "OpenAI / Compatible", true, Kind::ApiKey),
    ("custom", "Custom (OpenAI-compatible)", true, Kind::ApiKey),
    ("anthropic", "Anthropic", false, Kind::ApiKey),
    ("gemini", "Google AI Studio", false, Kind::ApiKey),
    ("deepseek", "DeepSeek", false, Kind::ApiKey),
    ("xai", "xAI Grok", false, Kind::ApiKey),
    ("zai", "Z.AI / GLM", false, Kind::ApiKey),
    ("minimax", "MiniMax", false, Kind::ApiKey),
    ("minimax-cn", "MiniMax (China)", false, Kind::ApiKey),
    ("kimi-coding", "Kimi / Moonshot", false, Kind::ApiKey),
    ("kimi-coding-cn", "Kimi / Moonshot (China)", false, Kind::ApiKey),
    ("nvidia", "NVIDIA NIM", false, Kind::ApiKey),
    ("alibaba", "Qwen (DashScope)", false, Kind::ApiKey),
    ("alibaba-coding-plan", "Alibaba Coding Plan", false, Kind::ApiKey),
    ("copilot", "GitHub Copilot", false, Kind::ApiKey),
    ("lmstudio", "LM Studio", true, Kind::ApiKey),
    ("azure-foundry", "Azure Foundry", true, Kind::ApiKey),
    ("stepfun", "StepFun", false, Kind::ApiKey),
    ("arcee", "Arcee AI", false, Kind::ApiKey),
    ("gmi", "GMI Cloud", false, Kind::ApiKey),
    ("huggingface", "Hugging Face", false, Kind::ApiKey),
    ("kilocode", "Kilo Code", false, Kind::ApiKey),
    ("opencode-zen", "OpenCode Zen", false, Kind::ApiKey),
    ("opencode-go", "OpenCode Go", false, Kind::ApiKey),
    ("xiaomi", "Xiaomi MiMo", false, Kind::ApiKey),
    ("tencent-tokenhub", "Tencent TokenHub", false, Kind::ApiKey),
    ("ollama-cloud", "Ollama Cloud", false, Kind::ApiKey),
    ("novita", "Novita AI", false, Kind::ApiKey),
    ("ai-gateway", "Vercel AI Gateway", false, Kind::ApiKey),
    ("nous", "Nous Portal", false, Kind::OAuth),
    ("openai-codex", "OpenAI Codex", false, Kind::OAuth),
    ("minimax-oauth", "MiniMax", false, Kind::OAuth),
    ("xai-oauth", "xAI Grok", false, Kind::OAuth),
    ("qwen-oauth", "Qwen", false, Kind::OAuth),
    ("google-gemini-cli", "Gemini CLI", false, Kind::OAuth),
    ("copilot-acp", "GitHub Copilot ACP", false, Kind::OAuth),
    ("bedrock", "AWS Bedrock", false, Kind::Aws),
    ("vertex", "Google Vertex AI", false, Kind::OAuth),
];

/// A provider Hermes knows, by its name.
pub fn provider(id: &str) -> Option<&'static (&'static str, &'static str, bool, Kind)> {
    PROVIDERS.iter().find(|(known, ..)| *known == id)
}

/// What the core makes of Hermes's two files.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Projection {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub hermes_home: Option<String>,
    pub setup_command: Option<String>,
    pub model_command: Option<String>,
}

pub fn projection_of(json: &str) -> Projection {
    serde_json::from_str(json).unwrap_or_default()
}

/// What is sent for the form, as the web front end sends it: no key for a
/// provider that signs in otherwise or for an empty box (the stored one
/// stays), and an address only where the provider takes one.
pub fn config_of(provider: &str, key: &str, model: &str, address: &str) -> HermesConfig {
    let known = self::provider(provider);
    HermesConfig {
        provider: provider.to_string(),
        api_key: Some(key.to_string()).filter(|key| known.is_some_and(|(_, _, _, kind)| *kind == Kind::ApiKey) && !key.trim().is_empty()),
        model: Some(model.to_string()),
        base_url: known.is_some_and(|(_, _, needs, _)| *needs).then(|| address.to_string()),
        raw_config_yaml: None,
    }
}

pub struct HermesForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    projection: Projection,
    provider: String,
    key: Entity<InputState>,
    model: Entity<InputState>,
    address: Entity<InputState>,
    raw: Entity<TextareaState>,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for HermesForm {}
impl EventEmitter<RunInTerminal> for HermesForm {}

impl HermesForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |placeholder: &str, masked: bool, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder.to_string()));
        Self {
            key: input("sk-...", true, cx),
            model: input("anthropic/claude-sonnet-5", false, cx),
            address: input("https://api.example.com/v1", false, cx),
            raw: cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 20)),
            core,
            catalog,
            projection: Projection::default(),
            provider: PROVIDERS[0].0.to_string(),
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

    pub fn provider(&self) -> &str {
        &self.provider
    }

    /// Show what the core read of Hermes's files, and its `config.yaml` as text.
    pub fn set(&mut self, projection: &Projection, raw: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.projection = projection.clone();
        self.provider = projection.provider.clone().unwrap_or_else(|| PROVIDERS[0].0.to_string());
        for (input, value) in [(&self.key, projection.api_key.clone()), (&self.model, projection.model.clone()), (&self.address, projection.base_url.clone())] {
            input.update(cx, |state, cx| state.set_value(value.unwrap_or_default(), window, cx));
        }
        let raw = raw.to_string();
        self.raw.update(cx, |state, cx| state.set_value(raw, window, cx));
        cx.notify();
    }

    /// Choose a provider. The key and the address shown are the stored
    /// ones when the stored provider is chosen again, and empty otherwise:
    /// one provider's key is never carried into another's.
    pub fn set_provider(&mut self, provider: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.provider = provider.to_string();
        let same = self.projection.provider.as_deref() == Some(provider);
        for (input, value) in [(&self.key, &self.projection.api_key), (&self.address, &self.projection.base_url)] {
            let value = value.clone().filter(|_| same).unwrap_or_default();
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.notify();
    }

    /// The key typed.
    pub fn key(&self, cx: &App) -> String {
        self.key.read(cx).value().to_string()
    }

    /// Write the provider, the key, the model and the address.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let typed = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let config = config_of(&self.provider, &typed(&self.key), &typed(&self.model), &typed(&self.address));
        self.write(config, cx);
    }

    /// Write `config.yaml` whole, as typed.
    pub fn save_raw(&mut self, cx: &mut Context<Self>) {
        let raw = self.raw.read(cx).value().to_string();
        self.write(HermesConfig { provider: self.provider.clone(), raw_config_yaml: Some(raw), ..Default::default() }, cx);
    }

    fn write(&mut self, config: HermesConfig, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_hermes(config).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(()) => (this.t("toasts.configSaved"), false),
                    Err(error) => (format!("{}: {error}", this.t("toasts.saveConfigManagementFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Run one of Hermes's own commands in a terminal of the application's.
    pub fn run(&mut self, command: String, cx: &mut Context<Self>) {
        if !command.trim().is_empty() {
            cx.emit(RunInTerminal(command));
        }
    }

    pub fn copy(&mut self, command: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(command));
        self.said = Some((self.t("hermes.commandCopied"), false));
        cx.notify();
    }
}

impl Render for HermesForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| self.t(&format!("hermes.{key}"));
        let chosen = provider(&self.provider);
        let theme = cx.theme();
        let (muted, danger, success, mono) = (theme.muted_foreground, theme.danger, theme.success, theme.mono_font_family.clone());
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let field = |id: &'static str, name: SharedString, input: &Entity<InputState>| v_flex().gap_1().child(label(name)).child(div().id(id).test_support().child(Input::new(input).small()));
        let view = cx.entity().downgrade();
        let groups: Vec<(SharedString, Vec<(&'static str, &'static str)>)> = [Kind::ApiKey, Kind::OAuth, Kind::Aws]
            .into_iter()
            .map(|kind| (t(kind.group()), PROVIDERS.iter().filter(|(_, _, _, of)| *of == kind).map(|(id, name, _, _)| (*id, *name)).collect()))
            .collect();
        let now = self.provider.clone();
        let shown: SharedString = chosen.map_or_else(|| self.provider.clone(), |(_, name, _, _)| name.to_string()).into();
        let pick = Button::new("hermes-provider-button").outline().xsmall().label(shown).disabled(self.busy).dropdown_menu(move |mut menu, _, _| {
            for (index, (group, providers)) in groups.iter().enumerate() {
                if index > 0 {
                    menu = menu.separator();
                }
                menu = menu.item(PopupMenuItem::new(group.clone()).disabled(true));
                for (id, name) in providers {
                    let (view, id) = (view.clone(), *id);
                    menu = menu.item(PopupMenuItem::new(SharedString::from(*name)).checked(id == now).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.set_provider(id, window, cx));
                    }));
                }
            }
            menu
        });
        let kind = chosen.map(|(_, _, _, kind)| *kind);
        let needs_address = chosen.is_some_and(|(_, _, needs, _)| *needs);
        let setup = self.projection.setup_command.clone().unwrap_or_default();
        let model_setup = self.projection.model_command.clone().unwrap_or_default();
        let home = self.projection.hermes_home.clone().unwrap_or_default();
        let (run_setup, run_model, copy_setup) = (setup.clone(), model_setup.clone(), setup.clone());
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("configManagement")))
            .child(label(t("configDescription")))
            .child(h_flex().gap_2().items_center().child(label(t("providerLabel"))).child(div().id("hermes-provider").test_support().child(pick)))
            .child(label(t("providerHint")))
            .when(kind.is_none(), |form| form.child(div().text_xs().text_color(danger).child(t("unsupportedProvider"))))
            .when(kind == Some(Kind::ApiKey), |form| form.child(field("hermes-key", "API Key".into(), &self.key)).child(label(t("apiKeyHint"))))
            .when(needs_address, |form| form.child(field("hermes-address", "API URL".into(), &self.address)))
            .when(kind == Some(Kind::OAuth), |form| form.child(label(t("oauthHint"))))
            .when(kind == Some(Kind::Aws), |form| form.child(label(t("awsHint"))))
            .child(field("hermes-model", t("modelName"), &self.model))
            .child(h_flex().child(div().id("hermes-save").test_support().child(
                Button::new("hermes-save-button").primary().small().label(self.t("actions.saveConfigManagement")).disabled(self.busy || kind.is_none()).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().id("hermes-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("setupTitle")))
            .child(label(t("setupHint")))
            .when(!setup.is_empty(), |form| form.child(div().text_xs().font_family(mono.clone()).child(SharedString::from(setup.clone()))))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(div().id("hermes-run-setup").test_support().child(Button::new("hermes-run-setup-button").outline().xsmall().label(t("runSetup")).disabled(setup.is_empty()).on_click(cx.listener(move |this, _, _, cx| this.run(run_setup.clone(), cx)))))
                    .child(div().id("hermes-run-model").test_support().child(Button::new("hermes-run-model-button").ghost().xsmall().label(t("configureModel")).disabled(model_setup.is_empty()).on_click(cx.listener(move |this, _, _, cx| this.run(run_model.clone(), cx)))))
                    .child(Button::new("hermes-copy-button").ghost().xsmall().label(t("copyCommand")).disabled(setup.is_empty()).on_click(cx.listener(move |this, _, _, cx| this.copy(copy_setup.clone(), cx))))
                    .child(Button::new("hermes-open-home-button").ghost().xsmall().label(t("openConfigFolder")).disabled(home.is_empty()).on_click(move |_, _, cx| cx.reveal_path(std::path::Path::new(&home)))),
            )
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("advancedTitle")))
            .child(label(t("rawConfigHint")))
            .child(div().id("hermes-raw").test_support().font_family(mono).child(Textarea::new(&self.raw)))
            .child(h_flex().child(div().id("hermes-raw-save").test_support().child(
                Button::new("hermes-raw-save-button").outline().small().label(t("saveRawConfig")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save_raw(cx))),
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::{config_of, projection_of, provider, Kind, PROVIDERS};

    #[test]
    fn what_is_sent_leaves_a_stored_key_alone_where_none_is_typed() {
        let sent = config_of("openrouter", " sk-or-1 ", "anthropic/claude-sonnet-5", "https://ignored");
        assert_eq!((sent.api_key.as_deref(), sent.model.as_deref(), sent.base_url), (Some(" sk-or-1 "), Some("anthropic/claude-sonnet-5"), None));
        // No key typed: none sent, so the stored one stays. A provider that signs in otherwise sends none either.
        assert_eq!(config_of("openrouter", "  ", "m", "").api_key, None);
        assert_eq!(config_of("nous", "sk", "m", "").api_key, None);
        // An address only where the provider takes one.
        assert_eq!(config_of("custom", "k", "m", "http://127.0.0.1:1234/v1").base_url.as_deref(), Some("http://127.0.0.1:1234/v1"));
        assert_eq!(config_of("bedrock", "k", "m", "x").base_url, None);
        assert_eq!(provider("bedrock").map(|(_, _, _, kind)| *kind), Some(Kind::Aws));
        assert_eq!(PROVIDERS.iter().filter(|(_, _, needs, _)| *needs).count(), 4);
        let read = projection_of(r#"{"provider":"custom","model":"m","baseUrl":"http://x","apiKey":"k","hermesHome":"/h","setupCommand":"hermes setup","modelCommand":"hermes model"}"#);
        assert_eq!((read.provider.as_deref(), read.base_url.as_deref(), read.setup_command.as_deref()), (Some("custom"), Some("http://x"), Some("hermes setup")));
        assert_eq!(projection_of("nonsense").provider, None);
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for key in [
            "configManagement", "configDescription", "providerLabel", "providerHint", "groupApiKey", "groupOauth", "groupAws", "apiKeyHint", "modelName", "oauthHint", "awsHint", "unsupportedProvider", "setupTitle",
            "setupHint", "runSetup", "configureModel", "openConfigFolder", "copyCommand", "commandCopied", "advancedTitle", "rawConfigHint", "saveRawConfig",
        ] {
            assert!(catalog.has(&format!("AcpAgentSettings.hermes.{key}")), "{key}");
        }
        for key in ["toasts.configSaved", "toasts.saveConfigManagementFailed", "actions.saveConfigManagement"] {
            assert!(catalog.has(&format!("AcpAgentSettings.{key}")), "{key}");
        }
    }
}
