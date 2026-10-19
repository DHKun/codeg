//! Cline's part of the config page.
//!
//! Cline keeps its providers in `settings/providers.json` under its data
//! directory (`~/.cline/data`, or `CLINE_DIR`; the file itself can be put
//! elsewhere with `CLINE_PROVIDER_SETTINGS_PATH`). The core reads the one it
//! used last into a projection, the agent listing's config for Cline: the
//! provider, its key, its model and its address. It writes those four back
//! into that provider's entry and makes it the one used, leaving the other
//! providers, and every other setting of this one, as they are
//! (`acp_update_agent_config_core`, through the wrapper file). A field left
//! empty is taken out of the entry.
//!
//! Three providers are Cline's own sign-ins: their credential is a token
//! Cline gets itself through `cline auth <provider>`, which prints a code
//! and waits for a page in the browser. For those there is no key or
//! address here, only that command, to run in one of the application's
//! terminals or to copy, and the core leaves their credential alone. The
//! others are the ones a single key is enough for. A provider set up some
//! other way (`cline auth bedrock`) is shown by its name and kept.
//!
//! Choosing a provider shows what the store has for it, and empty fields
//! where it has nothing: a key is never carried from one provider to
//! another. The store is read for that where the core reads it; the keys
//! are the user's own, shown masked, and not logged.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;

use crate::agent_forms::{RunInTerminal, Saved};
use crate::core::Core;
use crate::i18n::Catalog;

/// Cline's own sign-ins, by its name for each and the one its registry shows.
pub const SIGN_IN: [(&str, &str); 3] = [("cline", "Cline Usage-Billing"), ("cline-pass", "ClinePass"), ("openai-codex", "OpenAI ChatGPT Subscription")];

/// The providers a key of one's own is enough for. Cline knows many more;
/// these are the ones the web front end sets up.
pub const OWN_KEY: [(&str, &str); 8] = [
    ("anthropic", "Anthropic"),
    ("openai-native", "OpenAI"),
    ("openai-compatible", "OpenAI Compatible"),
    ("openrouter", "OpenRouter"),
    ("gemini", "Gemini"),
    ("deepseek", "DeepSeek"),
    ("ollama", "Ollama"),
    ("lmstudio", "LM Studio"),
];

/// Whether Cline signs in to this provider itself.
pub fn signs_in_itself(provider: &str) -> bool {
    SIGN_IN.iter().any(|(id, _)| *id == provider)
}

/// The name a provider is shown by: its own, or its id for one set up elsewhere.
pub fn name_of(provider: &str) -> String {
    SIGN_IN.iter().chain(OWN_KEY.iter()).find(|(id, _)| *id == provider).map_or_else(|| provider.to_string(), |(_, name)| name.to_string())
}

/// What starts (or mends) a sign-in.
pub fn sign_in_command(provider: &str) -> String {
    format!("cline auth {provider}")
}

/// One provider's settings, in the projection's names.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Projection {
    pub api_provider: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub api_base_url: Option<String>,
}

pub fn projection_of(json: &str) -> Projection {
    serde_json::from_str(json).unwrap_or_default()
}

/// The provider as the form has it: Anthropic when none is named, and the
/// older name of an endpoint of one's own under its present one, as the core
/// reads it.
pub fn normalized(provider: Option<&str>) -> String {
    match provider.map(str::trim) {
        None | Some("") => "anthropic",
        Some("openai") => "openai-compatible",
        Some(other) => other,
    }
    .to_string()
}

/// What Cline's store has for each provider, by its id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    /// The one in use, as the core reads it.
    pub projection: Projection,
    /// Every provider in the file, with what it has.
    pub providers: BTreeMap<String, Projection>,
}

impl Stored {
    /// What is shown for a provider: the one in use as the core reads it,
    /// another as the file has it.
    pub fn of(&self, provider: &str) -> Option<Projection> {
        if normalized(self.projection.api_provider.as_deref()) == provider {
            return Some(self.projection.clone());
        }
        self.providers.get(provider).cloned()
    }
}

/// Where the core reads Cline's providers.
pub fn providers_path(home: &std::path::Path) -> PathBuf {
    let given = |name: &str| std::env::var(name).ok().map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
    if let Some(path) = given("CLINE_PROVIDER_SETTINGS_PATH") {
        return PathBuf::from(path);
    }
    given("CLINE_DIR").map_or_else(|| home.join(".cline").join("data"), PathBuf::from).join("settings").join("providers.json")
}

/// Each provider of a `providers.json`, with what its entry has.
pub fn providers_of(text: &str) -> BTreeMap<String, Projection> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(text) else {
        return BTreeMap::new();
    };
    let Some(providers) = root.get("providers").and_then(|providers| providers.as_object()) else {
        return BTreeMap::new();
    };
    providers
        .iter()
        .map(|(id, entry)| {
            let settings = entry.get("settings");
            let given = |name: &str| settings.and_then(|settings| settings.get(name)).and_then(|value| value.as_str()).map(str::trim).filter(|value| !value.is_empty()).map(str::to_string);
            let id = normalized(Some(id));
            (id.clone(), Projection { api_provider: Some(id), api_key: given("apiKey"), model: given("model"), api_base_url: given("baseUrl") })
        })
        .collect()
}

/// What is written, as the web front end writes it: the provider, and each
/// of the others trimmed where it is not empty. A sign-in has no key or
/// address of the form's.
pub fn config_of(provider: &str, key: &str, model: &str, address: &str) -> String {
    let own = !signs_in_itself(provider);
    let mut config = serde_json::Map::new();
    config.insert("apiProvider".into(), provider.into());
    for (name, value, sent) in [("apiKey", key, own), ("model", model, true), ("apiBaseUrl", address, own)] {
        let value = value.trim();
        if sent && !value.is_empty() {
            config.insert(name.into(), value.into());
        }
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(config)).unwrap_or_default()
}

pub struct ClineForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    stored: Stored,
    provider: String,
    key: Entity<InputState>,
    model: Entity<InputState>,
    address: Entity<InputState>,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for ClineForm {}
impl EventEmitter<RunInTerminal> for ClineForm {}

impl ClineForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |placeholder: &str, masked: bool, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder.to_string()));
        Self {
            key: input("sk-...", true, cx),
            model: input("claude-sonnet-5-5", false, cx),
            // Cline wants a whole address, and an endpoint like OpenAI's its version too.
            address: input("https://api.openai.com/v1", false, cx),
            core,
            catalog,
            stored: Stored::default(),
            provider: "anthropic".to_string(),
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

    /// The key typed.
    pub fn key(&self, cx: &App) -> String {
        self.key.read(cx).value().to_string()
    }

    /// Show what Cline's store has, on the provider it uses.
    pub fn set(&mut self, stored: &Stored, window: &mut Window, cx: &mut Context<Self>) {
        self.stored = stored.clone();
        let provider = normalized(stored.projection.api_provider.as_deref());
        self.show(&provider, true, window, cx);
    }

    /// Choose a provider, and show what the store has for it.
    pub fn set_provider(&mut self, provider: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show(provider, false, window, cx);
    }

    fn show(&mut self, provider: &str, model_too: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.provider = provider.to_string();
        let stored = self.stored.of(provider);
        let value = |pick: fn(&Projection) -> &Option<String>| stored.as_ref().and_then(|stored| pick(stored).clone()).unwrap_or_default();
        let (key, model, address) = (value(|stored| &stored.api_key), value(|stored| &stored.model), value(|stored| &stored.api_base_url));
        self.key.update(cx, |state, cx| state.set_value(key, window, cx));
        self.address.update(cx, |state, cx| state.set_value(address, window, cx));
        // A model typed for another provider stays, as on the web front end, but for one the store names.
        if model_too || stored.is_some() {
            self.model.update(cx, |state, cx| state.set_value(model, window, cx));
        }
        cx.notify();
    }

    /// Write the provider, its key, its model and its address.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let config = config_of(&self.provider, &typed(&self.key), &typed(&self.model), &typed(&self.address));
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_cline(config).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(_) => (this.t("toasts.clineSaved"), false),
                    Err(error) => (format!("{}: {error}", this.t("toasts.saveClineFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Sign in in a terminal of the application's.
    pub fn run_sign_in(&mut self, cx: &mut Context<Self>) {
        cx.emit(RunInTerminal(sign_in_command(&self.provider)));
    }

    pub fn copy_sign_in(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(sign_in_command(&self.provider)));
        self.said = Some((self.t("grok.commandCopied"), false));
        cx.notify();
    }
}

impl Render for ClineForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| self.t(key);
        let theme = cx.theme();
        let (muted, danger, success, mono) = (theme.muted_foreground, theme.danger, theme.success, theme.mono_font_family.clone());
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let field = |id: &'static str, name: &'static str, input: &Entity<InputState>| v_flex().gap_1().child(label(name.into())).child(div().id(id).test_support().child(Input::new(input).small()));
        let view = cx.entity().downgrade();
        let now = self.provider.clone();
        // One set up elsewhere is a group of its own, so that it can be chosen again.
        let elsewhere = (!SIGN_IN.iter().chain(OWN_KEY.iter()).any(|(id, _)| *id == now)).then(|| now.clone());
        let groups: Vec<(SharedString, Vec<(String, String)>)> = [
            (t("cline.signInGroup"), SIGN_IN.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect()),
            (t("cline.byoGroup"), OWN_KEY.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect()),
        ]
        .into_iter()
        .chain(elsewhere.map(|id| (t("cline.externalGroup"), vec![(id.clone(), id)])))
        .collect();
        let pick = Button::new("cline-provider-button").outline().xsmall().label(SharedString::from(name_of(&self.provider))).disabled(self.busy).dropdown_menu(move |mut menu, _, _| {
            for (index, (group, providers)) in groups.iter().enumerate() {
                if index > 0 {
                    menu = menu.separator();
                }
                menu = menu.item(PopupMenuItem::new(group.clone()).disabled(true));
                for (id, name) in providers {
                    let (view, id) = (view.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(SharedString::from(name.clone())).checked(id == now).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.set_provider(&id, window, cx));
                    }));
                }
            }
            menu
        });
        let sign_in = signs_in_itself(&self.provider);
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child("Cline"))
            .child(label(t("cline.configDescription")))
            .child(h_flex().gap_2().items_center().child(label("Provider".into())).child(div().id("cline-provider").test_support().child(pick)))
            .when(sign_in, |form| {
                form.child(label(t("cline.signInHint")))
                    .child(div().text_xs().font_family(mono).child(SharedString::from(sign_in_command(&self.provider))))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().id("cline-run-sign-in").test_support().child(
                                Button::new("cline-run-sign-in-button").outline().xsmall().label(SharedString::from(self.catalog.t("Native.agentConfig.runInTerminal"))).on_click(cx.listener(|this, _, _, cx| this.run_sign_in(cx))),
                            ))
                            .child(Button::new("cline-copy-button").ghost().xsmall().label(t("grok.copyCommand")).on_click(cx.listener(|this, _, _, cx| this.copy_sign_in(cx)))),
                    )
            })
            .when(!sign_in, |form| form.child(field("cline-key", "API Key", &self.key)))
            .child(field("cline-model", "Model", &self.model))
            .when(!sign_in, |form| form.child(field("cline-address", "API URL", &self.address)))
            .child(h_flex().child(div().id("cline-save").test_support().child(
                Button::new("cline-save-button").primary().small().label(t("actions.saveClineConfig")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().id("cline-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
    }
}

#[cfg(test)]
mod tests {
    use super::{config_of, name_of, normalized, projection_of, providers_of, signs_in_itself, Projection, Stored};

    #[test]
    fn what_is_written_has_no_key_for_a_sign_in_and_nothing_empty() {
        let written: serde_json::Value = serde_json::from_str(&config_of("openrouter", " sk-or ", " anthropic/claude ", "")).unwrap();
        assert_eq!(written, serde_json::json!({"apiProvider": "openrouter", "apiKey": "sk-or", "model": "anthropic/claude"}));
        let written: serde_json::Value = serde_json::from_str(&config_of("cline-pass", "sk", "m", "https://x")).unwrap();
        assert_eq!(written, serde_json::json!({"apiProvider": "cline-pass", "model": "m"}));
        // The order the web front end writes them in.
        assert!(config_of("openai-compatible", "k", "m", "https://x/v1").find("apiKey") < config_of("openai-compatible", "k", "m", "https://x/v1").find("apiBaseUrl"));
        assert!(signs_in_itself("openai-codex") && !signs_in_itself("openai-native"));
        assert_eq!((name_of("cline"), name_of("bedrock")), ("Cline Usage-Billing".to_string(), "bedrock".to_string()));
    }

    #[test]
    fn the_store_is_read_for_each_provider() {
        assert_eq!((normalized(None), normalized(Some(" ")), normalized(Some("openai")), normalized(Some("gemini"))), ("anthropic".into(), "anthropic".into(), "openai-compatible".into(), "gemini".into()));
        let file = r#"{"version":1,"lastUsedProvider":"anthropic","providers":{
            "anthropic":{"settings":{"provider":"anthropic","apiKey":"sk-a","model":"claude"}},
            "openai":{"settings":{"provider":"openai","apiKey":" sk-o ","baseUrl":"https://o/v1","model":""}},
            "cline":{"settings":{"provider":"cline","auth":{"accessToken":"t"}},"tokenSource":"oauth"}}}"#;
        let providers = providers_of(file);
        assert_eq!(providers.len(), 3);
        assert_eq!(providers["openai-compatible"], Projection { api_provider: Some("openai-compatible".into()), api_key: Some("sk-o".into()), model: None, api_base_url: Some("https://o/v1".into()) });
        assert_eq!(providers["cline"].api_key, None);
        assert!(providers_of("nonsense").is_empty() && providers_of("{}").is_empty());
        // The one in use is as the core reads it; the others as the file has them; one not there, nothing.
        let stored = Stored { projection: projection_of(r#"{"apiProvider":"anthropic","apiKey":"sk-legacy"}"#), providers };
        assert_eq!(stored.of("anthropic").and_then(|stored| stored.api_key), Some("sk-legacy".into()));
        assert_eq!(stored.of("openai-compatible").and_then(|stored| stored.api_base_url), Some("https://o/v1".into()));
        assert_eq!(stored.of("gemini"), None);
        assert_eq!(projection_of("[]"), Projection::default());
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for key in ["cline.configDescription", "cline.signInGroup", "cline.byoGroup", "cline.externalGroup", "cline.signInHint", "grok.copyCommand", "grok.commandCopied", "toasts.clineSaved", "toasts.saveClineFailed", "actions.saveClineConfig"] {
            assert!(catalog.has(&format!("AcpAgentSettings.{key}")), "{key}");
        }
        assert!(catalog.has("Native.agentConfig.runInTerminal"));
    }
}
