//! Pi's part of the config page.
//!
//! Pi keeps its settings in files of its own under its agent directory
//! (`~/.pi/agent`, or another its runtime names): the provider, model and
//! thinking level in `settings.json`, a key per provider in `auth.json`,
//! providers of one's own in `models.json`. The core reads and writes them
//! (`acp_update_pi_config_core`, through the wrapper file); this is the form.
//!
//! A provider of one's own must also say, for the model chosen, whether it
//! reasons and at which levels: pi treats a model that does not declare it
//! as one with `off` alone, and clamps every level asked for down to it. The
//! rules of that declaration (`thinkingLevelMap`) are pi's own and are kept
//! here exactly as the web front end keeps them (`src/lib/pi-thinking.ts`).
//!
//! Which pi runs is Pi's environment: the one on the `PATH` through the
//! bundled adapter, or a command of one's own, with its agent and session
//! directories optionally elsewhere. Checking a command runs it (to ask its
//! version), so only the program does that.
//!
//! Whether the `pi` on the `PATH` is there is asked of it (its version),
//! and it can be installed into the global npm directory or taken out of it;
//! what pi says of its models (which reason, at which levels) is asked of it
//! too. All three run programs of the user's machine, so only the program
//! does them. The directories pi has been told to trust are listed from its
//! `trust.json`, and a decision can be taken back.
//!
//! The key is the user's own, typed masked, handed to the core, and not
//! shown again: the form says only that one is saved.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::commands::acp::{PiCatalogStatus, PiCommandValidation, PiConfigProjection, PiModelCatalog, PiModelReasoningSpec};
use codeg_lib::native_api::PiConfig;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agent_env::Env;
use crate::agent_forms::Saved;
use crate::core::Core;
use crate::i18n::Catalog;

/// pi's thinking levels, in its order: the only ones it ever offers.
pub const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// pi's `thinkingLevelMap`: a level mapped to nothing is not offered; one
/// mapped to text is offered and sent as that text.
pub type LevelMap = BTreeMap<String, Option<String>>;

/// What pi sends for a level the map says nothing of.
pub fn implicit_wire(level: &str) -> &str {
    if level == "off" {
        "none"
    } else {
        level
    }
}

/// The levels pi offers for a map: a level mapped to nothing is dropped,
/// and `xhigh` and `max` need an entry of their own to be there at all.
pub fn levels_from_map(map: Option<&LevelMap>) -> Vec<&'static str> {
    LEVELS
        .into_iter()
        .filter(|level| match map.and_then(|map| map.get(*level)) {
            Some(None) => false,
            Some(Some(_)) => true,
            None => !matches!(*level, "xhigh" | "max"),
        })
        .collect()
}

/// The level pi runs a model at when asked for `level`: the level itself
/// where the model has it, else the nearest above that it has, else the
/// nearest below.
pub fn clamp(level: &str, available: &[&str]) -> String {
    if available.contains(&level) {
        return level.to_string();
    }
    let asked = LEVELS.iter().position(|known| *known == level).unwrap_or(0);
    LEVELS[asked..]
        .iter()
        .chain(LEVELS[..asked].iter().rev())
        .find(|candidate| available.contains(candidate))
        .or(available.first())
        .unwrap_or(&"off")
        .to_string()
}

/// A model's reasoning, as the form edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reasoning {
    pub enabled: bool,
    /// The levels offered, in pi's order.
    pub levels: Vec<String>,
    /// What is sent for a level, where it is not what pi sends by itself.
    pub wire: BTreeMap<String, String>,
}

/// A stored declaration, as the form shows it: what merely restates the
/// implicit value is no override, so that saving what was read writes it back
/// unchanged.
pub fn reasoning_of(reasoning: Option<bool>, map: Option<&LevelMap>) -> Reasoning {
    let levels: Vec<String> = levels_from_map(map).into_iter().map(str::to_string).collect();
    let wire = levels
        .iter()
        .filter_map(|level| {
            let mapped = map?.get(level)?.as_deref()?;
            (mapped != implicit_wire(level)).then(|| (level.clone(), mapped.to_string()))
        })
        .collect();
    Reasoning { enabled: reasoning == Some(true), levels, wire }
}

/// The map that is stored for a declaration: a level not offered mapped to
/// nothing, and an offered one given an entry only where it must have one
/// (a value of its own, `off`, `xhigh`, `max`).
pub fn map_of(reasoning: &Reasoning) -> LevelMap {
    LEVELS
        .into_iter()
        .filter_map(|level| {
            if !reasoning.levels.iter().any(|offered| offered == level) {
                return Some((level.to_string(), None));
            }
            match reasoning.wire.get(level).map(|wire| wire.trim()).filter(|wire| !wire.is_empty()) {
                Some(wire) => Some((level.to_string(), Some(wire.to_string()))),
                None => matches!(level, "off" | "xhigh" | "max").then(|| (level.to_string(), Some(implicit_wire(level).to_string()))),
            }
        })
        .collect()
}

/// Offer a level, or no longer; the levels stay in pi's order.
pub fn toggle_level(levels: &[String], level: &str) -> Vec<String> {
    let on = !levels.iter().any(|offered| offered == level);
    LEVELS.into_iter().filter(|known| (*known == level && on) || (*known != level && levels.iter().any(|offered| offered == known))).map(str::to_string).collect()
}

/// The providers pi takes a single key for, by its name for them and theirs.
pub const PROVIDERS: [(&str, &str); 28] = [
    ("anthropic", "Anthropic"),
    ("openai", "OpenAI"),
    ("google", "Google Gemini"),
    ("openrouter", "OpenRouter"),
    ("vercel-ai-gateway", "Vercel AI Gateway"),
    ("xai", "xAI"),
    ("deepseek", "DeepSeek"),
    ("groq", "Groq"),
    ("cerebras", "Cerebras"),
    ("mistral", "Mistral"),
    ("nvidia", "NVIDIA NIM"),
    ("together", "Together AI"),
    ("fireworks", "Fireworks"),
    ("huggingface", "Hugging Face"),
    ("kimi-coding", "Kimi For Coding"),
    ("moonshotai", "Moonshot AI"),
    ("moonshotai-cn", "Moonshot AI (China)"),
    ("zai", "Z.AI Coding Plan (Global)"),
    ("zai-coding-cn", "Z.AI Coding Plan (China)"),
    ("minimax", "MiniMax"),
    ("minimax-cn", "MiniMax (China)"),
    ("ant-ling", "Ant Ling"),
    ("xiaomi", "Xiaomi MiMo"),
    ("xiaomi-token-plan-cn", "Xiaomi MiMo Token Plan (China)"),
    ("xiaomi-token-plan-ams", "Xiaomi MiMo Token Plan (Amsterdam)"),
    ("xiaomi-token-plan-sgp", "Xiaomi MiMo Token Plan (Singapore)"),
    ("opencode", "OpenCode Zen"),
    ("opencode-go", "OpenCode Go"),
];

/// The APIs a provider of one's own can speak.
pub const APIS: [&str; 4] = ["openai-completions", "openai-responses", "anthropic-messages", "google-generative-ai"];

pub const COMMAND_ENV: &str = "PI_ACP_PI_COMMAND";
pub const AGENT_DIR_ENV: &str = "PI_CODING_AGENT_DIR";
pub const SESSION_DIR_ENV: &str = "PI_CODING_AGENT_SESSION_DIR";

fn absolute(path: &str) -> bool {
    path.starts_with('/') || path.starts_with("\\\\") || (path.len() > 2 && path.as_bytes()[1] == b':' && matches!(path.as_bytes()[2], b'/' | b'\\'))
}

/// A command that names a path, but not a whole one: it would be looked for
/// relative to wherever pi happens to start.
pub fn relative_command(command: &str) -> bool {
    let command = command.trim();
    !command.is_empty() && (command.contains(['/', '\\']) || (command.len() > 1 && command.as_bytes()[1] == b':')) && !absolute(command)
}

/// An agent directory that is neither whole nor under the home directory.
pub fn relative_agent_dir(dir: &str) -> bool {
    let dir = dir.trim();
    !dir.is_empty() && dir != "~" && !dir.starts_with("~/") && !dir.starts_with("~\\") && !absolute(dir)
}

/// Pi's environment after the runtime form: a command of one's own with its
/// directories, or none of the three, so that the `pi` on the `PATH` runs.
pub fn runtime_env(before: &Env, custom: bool, command: &str, agent_dir: &str, session_dir: &str) -> Env {
    let mut env = before.clone();
    let command = command.trim();
    for name in [COMMAND_ENV, AGENT_DIR_ENV, SESSION_DIR_ENV] {
        env.remove(name);
    }
    if custom && !command.is_empty() {
        env.insert(COMMAND_ENV.to_string(), command.to_string());
        for (name, value) in [(AGENT_DIR_ENV, agent_dir.trim()), (SESSION_DIR_ENV, session_dir.trim())] {
            if !value.is_empty() {
                env.insert(name.to_string(), value.to_string());
            }
        }
    }
    env
}

/// What saving the provider's form would be refused for, by the catalog's
/// name for it (under `AcpAgentSettings.pi`), as the web front end refuses it.
pub fn refusal(saved_agent_dir: &str, provider: &str, model: &str, custom_address: Option<&str>, reasoning: &Reasoning, level: Option<&str>) -> Option<&'static str> {
    let custom = custom_address.is_some();
    match () {
        _ if relative_agent_dir(saved_agent_dir) => Some("relativeAgentDir"),
        _ if provider.trim().is_empty() || model.trim().is_empty() => Some("providerModelRequired"),
        _ if custom_address.is_some_and(|address| address.trim().is_empty()) => Some("baseUrlRequired"),
        _ if custom && reasoning.enabled && reasoning.levels.is_empty() => Some("levelsEmptyError"),
        _ if custom && reasoning.enabled && level.is_some_and(|level| !reasoning.levels.iter().any(|offered| offered == level)) => Some("defaultLevelUnlisted"),
        _ => None,
    }
}

/// The provider chosen, or one of one's own being written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Provider {
    Named(String),
    /// A new one of one's own (its name typed).
    Own,
}

pub struct PiForm {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    projection: Option<PiConfigProjection>,
    env: Env,
    provider: Provider,
    api: &'static str,
    level: Option<String>,
    reasoning: Reasoning,
    own_id: Entity<InputState>,
    address: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
    /// What is sent for each level, where it is typed (pi's order).
    wire: Vec<Entity<InputState>>,
    custom_runtime: bool,
    command: Entity<InputState>,
    agent_dir: Entity<InputState>,
    session_dir: Entity<InputState>,
    checked: Option<Result<PiCommandValidation, String>>,
    /// Whether the `pi` on the `PATH` is there.
    binary: Option<Result<PiCommandValidation, String>>,
    /// It is being looked for, installed or taken out.
    binary_busy: bool,
    asking_uninstall: bool,
    /// The directories pi was told to trust or not.
    trust: Option<Result<Vec<(String, bool)>, String>>,
    /// What pi says of its models.
    models_told: Option<Result<PiModelCatalog, String>>,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for PiForm {}

impl PiForm {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |placeholder: &str, masked: bool, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(masked).placeholder(placeholder.to_string()));
        let fields = (
            input("my-gateway", false, cx),
            input("https://gateway.example/v1", false, cx),
            input("claude-sonnet-5", false, cx),
            input("sk-...", true, cx),
            input("/usr/local/bin/pi", false, cx),
            input("~/.pi/agent", false, cx),
            input("~/.pi/agent/sessions", false, cx),
        );
        let wire = LEVELS.iter().map(|level| input(implicit_wire(level), false, cx)).collect();
        let (own_id, address, model, key, command, agent_dir, session_dir) = fields;
        Self {
            core,
            catalog,
            projection: None,
            env: Env::new(),
            provider: Provider::Named(String::new()),
            api: APIS[0],
            level: None,
            reasoning: Reasoning::default(),
            own_id,
            address,
            model,
            key,
            wire,
            custom_runtime: false,
            command,
            agent_dir,
            session_dir,
            checked: None,
            binary: None,
            binary_busy: false,
            asking_uninstall: false,
            trust: None,
            models_told: None,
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

    pub fn provider(&self) -> &Provider {
        &self.provider
    }

    pub fn reasoning(&self) -> &Reasoning {
        &self.reasoning
    }

    pub fn checked(&self) -> Option<&Result<PiCommandValidation, String>> {
        self.checked.as_ref()
    }

    pub fn binary(&self) -> Option<&Result<PiCommandValidation, String>> {
        self.binary.as_ref()
    }

    pub fn trust(&self) -> Option<&Result<Vec<(String, bool)>, String>> {
        self.trust.as_ref()
    }

    pub fn models_told(&self) -> Option<&Result<PiModelCatalog, String>> {
        self.models_told.as_ref()
    }

    /// Ask again whether pi is there, what it says of its models, and what it was told to trust.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.binary = None;
        self.binary_busy = true;
        self.trust = None;
        self.models_told = None;
        let core = self.core.clone();
        let asked = self.core.spawn(async move { (core.check_pi_command("pi".into()).await, core.pi_trust().await, core.pi_catalog().await) });
        cx.spawn(async move |this, cx| {
            let (binary, trust, catalog) = asked.await.unwrap_or_else(|error| (Err(error.to_string()), Err(error.to_string()), Err(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                tracing::info!("[native] pi found={} trusted dirs={}", binary.as_ref().is_ok_and(|found| found.found), trust.as_ref().map_or(0, Vec::len));
                this.binary_busy = false;
                (this.binary, this.trust, this.models_told) = (Some(binary), Some(trust), Some(catalog));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn ask_uninstall(&mut self, cx: &mut Context<Self>) {
        self.asking_uninstall = true;
        cx.notify();
    }

    pub fn keep_installed(&mut self, cx: &mut Context<Self>) {
        self.asking_uninstall = false;
        cx.notify();
    }

    /// Install pi into the global npm directory, or take it out.
    pub fn install(&mut self, install: bool, cx: &mut Context<Self>) {
        if self.binary_busy {
            return;
        }
        self.binary_busy = true;
        self.asking_uninstall = false;
        self.said = None;
        let core = self.core.clone();
        let done = self.core.spawn(async move { core.install_pi(install).await });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.binary_busy = false;
                let (ok, failed) = if install { ("toasts.piBinaryInstalled", "toasts.piBinaryInstallFailed") } else { ("toasts.piBinaryUninstalled", "toasts.piBinaryUninstallFailed") };
                this.said = Some(match done {
                    Ok(()) => (this.t(ok), false),
                    Err(error) => (format!("{}: {error}", this.t(failed)).into(), true),
                });
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Take back what pi was told about a directory.
    pub fn revoke(&mut self, path: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let core = self.core.clone();
        let done = self.core.spawn(async move { core.revoke_pi_trust(path).await });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if let Err(error) = done {
                    this.said = Some((format!("{}: {error}", this.t("toasts.savePiTrustFailed")).into(), true));
                }
                let core = this.core.clone();
                let read = this.core.spawn(async move { core.pi_trust().await });
                cx.spawn(async move |this, cx| {
                    let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
                    let _ = this.update(cx, |this, cx| {
                        this.trust = Some(read);
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Show what pi's files say, and its environment.
    pub fn set(&mut self, projection: &PiConfigProjection, env: &Env, window: &mut Window, cx: &mut Context<Self>) {
        self.projection = Some(projection.clone());
        self.env = env.clone();
        self.custom_runtime = env.get(COMMAND_ENV).is_some_and(|command| !command.trim().is_empty());
        self.level = projection.default_thinking_level.clone();
        let provider = projection.default_provider.clone().unwrap_or_default();
        let model = projection.default_model.clone().unwrap_or_default();
        self.provider = Provider::Named(provider.clone());
        self.choose(&provider, &model, window, cx);
        let value = |name: &str| env.get(name).cloned().unwrap_or_default();
        for (input, value) in [(&self.model, model), (&self.key, String::new()), (&self.command, value(COMMAND_ENV)), (&self.agent_dir, value(AGENT_DIR_ENV)), (&self.session_dir, value(SESSION_DIR_ENV))] {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.checked = None;
        self.refresh(cx);
    }

    /// The provider of one's own of this name, as pi's `models.json` has it.
    fn own(&self, id: &str) -> Option<&codeg_lib::commands::acp::PiCustomProvider> {
        self.projection.as_ref()?.custom_providers.iter().find(|provider| provider.id == id)
    }

    /// Take a provider's address, API and the chosen model's reasoning from
    /// pi's files, where it is one of one's own.
    fn choose(&mut self, provider: &str, model: &str, window: &mut Window, cx: &mut Context<Self>) {
        let own = self.own(provider).cloned();
        let address = own.as_ref().map(|own| own.base_url.clone()).unwrap_or_default();
        self.api = own.as_ref().and_then(|own| APIS.iter().find(|api| **api == own.api)).copied().unwrap_or(APIS[0]);
        let declared = own.as_ref().and_then(|own| own.models.iter().find(|entry| entry.id == model)).map(|entry| reasoning_of(entry.reasoning, Some(&entry.thinking_level_map)));
        self.reasoning = declared.unwrap_or_default();
        self.address.update(cx, |state, cx| state.set_value(address, window, cx));
        for (level, input) in LEVELS.iter().zip(&self.wire) {
            let wire = self.reasoning.wire.get(*level).cloned().unwrap_or_default();
            input.update(cx, |state, cx| state.set_value(wire, window, cx));
        }
    }

    /// Choose a provider: one pi knows, one of one's own already written, or a new one.
    pub fn set_provider(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        if let Provider::Named(id) = &provider {
            let model = self.model.read(cx).value().to_string();
            self.choose(id, &model, window, cx);
        } else {
            self.reasoning = Reasoning::default();
            self.address.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        self.provider = provider;
        cx.notify();
    }

    pub fn set_api(&mut self, api: &'static str, cx: &mut Context<Self>) {
        self.api = api;
        cx.notify();
    }

    pub fn set_level(&mut self, level: Option<&'static str>, cx: &mut Context<Self>) {
        self.level = level.map(str::to_string);
        cx.notify();
    }

    pub fn toggle_reasoning(&mut self, cx: &mut Context<Self>) {
        self.reasoning.enabled = !self.reasoning.enabled;
        cx.notify();
    }

    pub fn toggle_level(&mut self, level: &str, cx: &mut Context<Self>) {
        self.reasoning.levels = toggle_level(&self.reasoning.levels, level);
        cx.notify();
    }

    /// The name of the provider written, and whether it is one of one's own
    /// (with its address as typed).
    fn written_provider(&self, cx: &App) -> (String, Option<String>) {
        let address = self.address.read(cx).value().to_string();
        match &self.provider {
            Provider::Own => (self.own_id.read(cx).value().trim().to_string(), Some(address)),
            Provider::Named(id) if self.own(id).is_some() => (id.clone(), Some(address)),
            Provider::Named(id) => (id.clone(), None),
        }
    }

    /// Write the provider, the model, the level and the key.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let (provider, custom) = self.written_provider(cx);
        let model = self.model.read(cx).value().trim().to_string();
        let key = self.key.read(cx).value().trim().to_string();
        let mut reasoning = self.reasoning.clone();
        reasoning.wire = LEVELS.iter().zip(&self.wire).map(|(level, input)| (level.to_string(), input.read(cx).value().trim().to_string())).filter(|(_, wire)| !wire.is_empty()).collect();
        let saved_dir = self.env.get(AGENT_DIR_ENV).cloned().unwrap_or_default();
        if let Some(refused) = refusal(&saved_dir, &provider, &model, custom.as_deref(), &reasoning, self.level.as_deref()) {
            self.said = Some((self.t(&format!("pi.{refused}")), true));
            cx.notify();
            return;
        }
        // A provider of one's own that does not reason runs at `off`, whatever is chosen.
        let level = match (&custom, reasoning.enabled) {
            (Some(_), false) => Some("off".to_string()),
            _ => self.level.clone(),
        };
        let config = PiConfig {
            provider,
            model,
            thinking_level: level,
            api_key: Some(key).filter(|key| !key.is_empty()),
            custom_api: custom.as_ref().map(|_| self.api.to_string()),
            model_reasoning: custom.as_ref().map(|_| PiModelReasoningSpec { reasoning: reasoning.enabled, thinking_level_map: map_of(&reasoning) }),
            custom_base_url: custom.map(|address| address.trim().to_string()),
        };
        let core = self.core.clone();
        self.write(async move { core.set_pi(config).await }, "toasts.piSaved", "toasts.savePiFailed", cx);
    }

    /// Write which pi runs.
    pub fn save_runtime(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let (command, agent_dir, session_dir) = (typed(&self.command), typed(&self.agent_dir), typed(&self.session_dir));
        let refused = match () {
            _ if self.custom_runtime && command.trim().is_empty() => Some("pi.customIncomplete"),
            _ if self.custom_runtime && relative_command(&command) => Some("pi.relativeCommandPath"),
            _ if self.custom_runtime && relative_agent_dir(&agent_dir) => Some("pi.relativeAgentDir"),
            _ => None,
        };
        if let Some(refused) = refused {
            self.said = Some((self.t(refused), true));
            cx.notify();
            return;
        }
        let env = runtime_env(&self.env, self.custom_runtime, &command, &agent_dir, &session_dir);
        let core = self.core.clone();
        self.write(async move { core.set_agent_env(codeg_lib::models::AgentType::Pi, env).await }, "toasts.piRuntimeSaved", "toasts.savePiRuntimeFailed", cx);
    }

    fn write(&mut self, work: impl std::future::Future<Output = Result<(), String>> + Send + 'static, done: &'static str, failed: &'static str, cx: &mut Context<Self>) {
        self.busy = true;
        self.said = None;
        let written = self.core.spawn(work);
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(()) => (this.t(done), false),
                    Err(error) => (format!("{}: {error}", this.t(failed)).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn set_custom_runtime(&mut self, custom: bool, cx: &mut Context<Self>) {
        self.custom_runtime = custom;
        cx.notify();
    }

    /// Find the command typed, and ask it its version.
    pub fn check_command(&mut self, cx: &mut Context<Self>) {
        let command = self.command.read(cx).value().trim().to_string();
        if command.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.checked = None;
        let core = self.core.clone();
        let checked = self.core.spawn(async move { core.check_pi_command(command).await });
        cx.spawn(async move |this, cx| {
            let checked = checked.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.checked = Some(checked);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for PiForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| self.t(&format!("pi.{key}"));
        let (provider_name, custom) = self.written_provider(cx);
        let model = self.model.read(cx).value().trim().to_string();
        let has_key = !provider_name.is_empty() && self.projection.as_ref().is_some_and(|projection| projection.auth_providers.contains(&provider_name));
        let theme = cx.theme();
        let (muted, danger, success, warning, mono) = (theme.muted_foreground, theme.danger, theme.success, theme.warning, theme.mono_font_family.clone());
        let view = cx.entity().downgrade();
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let field = |id: &'static str, name: SharedString, input: &Entity<InputState>| v_flex().gap_1().child(label(name)).child(div().id(id).test_support().child(Input::new(input).small()));
        let chip = |id: SharedString, on: bool, text: SharedString| Button::new(id).xsmall().selected(on).when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(text).disabled(self.busy);
        let tick = |id: &'static str, on: bool, text: SharedString| h_flex().id(id).test_support().gap_2().items_center().cursor_pointer().text_xs().child(div().flex_none().child(if on { "☑" } else { "☐" })).child(text);
        // The providers: pi's own, those of one's own already written, and a new one.
        let owns: Vec<String> = self.projection.as_ref().map(|projection| projection.custom_providers.iter().map(|provider| provider.id.clone()).collect()).unwrap_or_default();
        let shown: SharedString = match &self.provider {
            Provider::Own => t("customProvider"),
            Provider::Named(id) if id.is_empty() => t("providerPlaceholder"),
            Provider::Named(id) => PROVIDERS.iter().find(|(known, _)| known == id).map_or_else(|| id.clone(), |(_, name)| name.to_string()).into(),
        };
        let choices: Vec<(Provider, SharedString)> = PROVIDERS
            .iter()
            .map(|(id, name)| (Provider::Named(id.to_string()), SharedString::from(*name)))
            .chain(owns.iter().filter(|own| !PROVIDERS.iter().any(|(id, _)| id == own)).map(|own| (Provider::Named(own.clone()), SharedString::from(own.clone()))))
            .chain(std::iter::once((Provider::Own, t("customProvider"))))
            .collect();
        let chosen = self.provider.clone();
        let pick = {
            let view = view.clone();
            Button::new("pi-provider-button").outline().xsmall().label(shown).disabled(self.busy).dropdown_menu(move |mut menu, _, _| {
                for (provider, name) in &choices {
                    let (view, provider) = (view.clone(), provider.clone());
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(provider == chosen).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.set_provider(provider.clone(), window, cx));
                    }));
                }
                menu
            })
        };
        // What pi says of the model chosen, where it said anything.
        let told = match &self.models_told {
            Some(Ok(catalog)) if catalog.status == PiCatalogStatus::Ok => Some(catalog.models.iter().find(|entry| entry.provider == provider_name && entry.id == model)),
            _ => None,
        };
        let told_levels: Option<Vec<&str>> = told.flatten().map(|entry| if entry.reasoning { levels_from_map(Some(&entry.thinking_level_map)) } else { vec!["off"] });
        // The levels the model can be run at, as far as this form can tell.
        let available: Vec<&str> = match (&custom, self.reasoning.enabled) {
            (Some(_), true) => self.reasoning.levels.iter().filter_map(|level| LEVELS.iter().find(|known| *known == level).copied()).collect(),
            (Some(_), false) => vec!["off"],
            (None, _) => LEVELS.to_vec(),
        };
        let level_name = |level: &str| t(&format!("thinking.{level}")).to_string();
        let catalog_hint: Option<SharedString> = match (&custom, model.is_empty(), told, &told_levels) {
            (Some(_), _, _, _) | (_, true, _, _) => None,
            (None, false, None, _) => Some(t("catalogUnavailable")),
            (None, false, Some(None), _) => Some(t("modelNotListed")),
            (None, false, Some(Some(_)), Some(levels)) if levels == &vec!["off"] => Some(self.catalog.tf("AcpAgentSettings.pi.modelNoThinking", &[("model", model.as_str().into())]).into()),
            (None, false, Some(Some(_)), Some(levels)) => {
                let names = levels.iter().map(|level| level_name(level)).collect::<Vec<_>>().join("、");
                Some(self.catalog.tf("AcpAgentSettings.pi.modelLevels", &[("model", model.as_str().into()), ("levels", names.into())]).into())
            }
            _ => None,
        };
        let level_now = self.level.clone();
        let levels = std::iter::once(None).chain(available.iter().map(|level| Some(*level))).enumerate().map(|(index, level)| {
            let name: SharedString = level.map_or_else(|| self.t("grok.optionDefault"), |level| t(&format!("thinking.{level}")));
            div().id(("pi-level", index)).test_support().child(chip(format!("pi-level-button-{index}").into(), level_now.as_deref() == level, name).on_click(cx.listener(move |this, _, _, cx| this.set_level(level, cx))))
        });
        let apis = APIS.into_iter().enumerate().map(|(index, api)| {
            div().id(("pi-api", index)).test_support().child(chip(format!("pi-api-button-{index}").into(), self.api == api, api.into()).on_click(cx.listener(move |this, _, _, cx| this.set_api(api, cx))))
        });
        let offered = self.reasoning.levels.clone();
        let reasoning_levels = LEVELS.into_iter().enumerate().map(|(index, level)| {
            let on = offered.iter().any(|offered| offered == level);
            div().id(("pi-offer", index)).test_support().child(chip(format!("pi-offer-button-{index}").into(), on, t(&format!("thinking.{level}"))).on_click(cx.listener(move |this, _, _, cx| this.toggle_level(level, cx))))
        });
        let wire = LEVELS.iter().zip(&self.wire).enumerate().filter(|(_, (level, _))| offered.iter().any(|offered| offered == *level)).map(|(index, (level, input))| {
            h_flex().gap_2().items_center().child(div().w_20().text_xs().font_family(mono.clone()).child(*level)).child(div().id(("pi-wire", index)).test_support().w_48().child(Input::new(input).xsmall()))
        });
        // A level pi's own model lacks: what pi runs it at instead (it clamps; it does not refuse).
        let clamped = match (&self.level, &told_levels, custom.is_none()) {
            (Some(level), Some(levels), true) => {
                let effective = clamp(level, levels);
                (effective != *level).then(|| self.catalog.tf("AcpAgentSettings.pi.levelClamped", &[("model", model.as_str().into()), ("level", level_name(level).into()), ("effective", level_name(&effective).into())]))
            }
            _ => None,
        };
        let binary = match (&self.binary, self.binary_busy) {
            (_, true) => div().text_xs().text_color(muted).child(t("binaryChecking")).into_any_element(),
            (Some(Ok(found)), false) if found.found => div().id("pi-binary-found").test_support().text_xs().text_color(success).child(SharedString::from(format!(
                "{}{} {}",
                t("binaryInstalled"),
                found.version.as_ref().map(|version| format!(" · {version}")).unwrap_or_default(),
                found.resolved_path.clone().unwrap_or_default()
            )))
            .into_any_element(),
            (Some(Ok(_)), false) => div().id("pi-binary-missing").test_support().text_xs().text_color(muted).child(t("binaryMissing")).into_any_element(),
            (Some(Err(why)), false) => div().id("pi-binary-unknown").test_support().text_xs().text_color(muted).child(SharedString::from(why.clone())).into_any_element(),
            (None, false) => div().into_any_element(),
        };
        let found = matches!(&self.binary, Some(Ok(found)) if found.found);
        let binary_actions = h_flex()
            .gap_2()
            .child(div().id("pi-binary-recheck").test_support().child(Button::new("pi-binary-recheck-button").ghost().xsmall().label(t("recheck")).disabled(self.binary_busy).on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))))
            .when(!found && !self.asking_uninstall, |row| {
                row.child(div().id("pi-binary-install").test_support().child(
                    Button::new("pi-binary-install-button").outline().xsmall().label(t(if self.binary_busy { "installing" } else { "installBinary" })).disabled(self.binary_busy).on_click(cx.listener(|this, _, _, cx| this.install(true, cx))),
                ))
            })
            .when(found && !self.asking_uninstall, |row| {
                row.child(div().id("pi-binary-uninstall").test_support().child(
                    Button::new("pi-binary-uninstall-button").ghost().xsmall().label(self.t("actions.uninstall")).disabled(self.binary_busy).on_click(cx.listener(|this, _, _, cx| this.ask_uninstall(cx))),
                ))
            })
            .when(self.asking_uninstall, |row| {
                row.child(div().text_xs().text_color(danger).child(self.t("dialogs.confirmUninstallDescription")))
                    .child(div().id("pi-binary-uninstall-confirm").test_support().child(
                        Button::new("pi-binary-uninstall-confirm-button").danger().xsmall().label(self.t("actions.confirmUninstall")).on_click(cx.listener(|this, _, _, cx| this.install(false, cx))),
                    ))
                    .child(Button::new("pi-binary-keep-button").ghost().xsmall().label(self.t("actions.cancel")).on_click(cx.listener(|this, _, _, cx| this.keep_installed(cx))))
            });
        let trust_rows: Vec<AnyElement> = match &self.trust {
            None => vec![label(t("projectTrustLoading")).into_any_element()],
            Some(Err(why)) => vec![div().text_xs().text_color(danger).child(SharedString::from(why.clone())).into_any_element()],
            Some(Ok(entries)) if entries.is_empty() => vec![label(t("projectTrustEmpty")).into_any_element()],
            Some(Ok(entries)) => entries
                .iter()
                .enumerate()
                .map(|(index, (path, trusted))| {
                    let path = path.clone();
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).child(SharedString::from(path.clone())))
                        .child(div().flex_none().text_color(if *trusted { success } else { muted }).child(t(if *trusted { "projectTrustTrusted" } else { "projectTrustDenied" })))
                        .child(div().id(("pi-trust-revoke", index)).test_support().child(
                            Button::new(("pi-trust-revoke-button", index)).ghost().xsmall().label(t("projectTrustRevoke")).disabled(self.busy).on_click(cx.listener(move |this, _, _, cx| this.revoke(path.clone(), cx))),
                        ))
                        .into_any_element()
                })
                .collect(),
        };
        let checked = self.checked.as_ref().map(|checked| match checked {
            Ok(found) if found.found => div()
                .id("pi-command-found")
                .test_support()
                .text_xs()
                .text_color(success)
                .child(SharedString::from(format!("{} {}", found.resolved_path.clone().unwrap_or_default(), found.version.clone().unwrap_or_default()))),
            Ok(_) => div().id("pi-command-missing").test_support().text_xs().text_color(danger).child(t("commandNotFound")),
            Err(why) => div().id("pi-command-missing").test_support().text_xs().text_color(danger).child(SharedString::from(why.clone())),
        });
        let custom_runtime = self.custom_runtime;
        let runtime = v_flex()
            .gap_2()
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("runtimeTitle")))
            .child(label(t("runtimeDescription")))
            .child(
                h_flex()
                    .gap_1()
                    .child(div().id("pi-runtime-default").test_support().child(chip("pi-runtime-default-button".into(), !custom_runtime, t("modeDefault")).on_click(cx.listener(|this, _, _, cx| this.set_custom_runtime(false, cx)))))
                    .child(div().id("pi-runtime-custom").test_support().child(chip("pi-runtime-custom-button".into(), custom_runtime, t("modeCustom")).on_click(cx.listener(|this, _, _, cx| this.set_custom_runtime(true, cx))))),
            )
            .child(label(t(if custom_runtime { "modeCustomHint" } else { "modeDefaultHint" })))
            .when(!custom_runtime, |runtime| runtime.child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("binaryTitle"))).child(label(t("binaryDescription"))).child(binary).child(binary_actions))
            .when(custom_runtime, |runtime| {
                runtime
                    .child(field("pi-command", t("commandLabel"), &self.command))
                    .child(label(t("commandHint")))
                    .child(h_flex().child(div().id("pi-check-command").test_support().child(
                        Button::new("pi-check-command-button").outline().xsmall().label(t("validate")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.check_command(cx))),
                    )))
                    .children(checked)
                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("advanced")))
                    .child(field("pi-agent-dir", t("configDirLabel"), &self.agent_dir))
                    .child(field("pi-session-dir", t("sessionDirLabel"), &self.session_dir))
                    .child(label(t("flagsHint")))
                    .child(label(t("configDirSkillsNote")))
                    .child(label(t("dirHistoryNote")))
            })
            .child(h_flex().child(div().id("pi-runtime-save").test_support().child(
                Button::new("pi-runtime-save-button").outline().small().label(t("saveRuntime")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save_runtime(cx))),
            )));
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("configManagement")))
            .child(label(t("configDescription")))
            .child(h_flex().gap_2().items_center().child(label(t("providerLabel"))).child(div().id("pi-provider").test_support().child(pick)))
            .when(self.provider == Provider::Own, |form| form.child(field("pi-own-id", t("providerIdLabel"), &self.own_id)))
            .when(custom.is_some(), |form| {
                form.child(label(t("customProviderHint")))
                    .child(field("pi-address", t("baseUrlLabel"), &self.address))
                    .child(label(t("apiProtocolLabel")))
                    .child(h_flex().gap_1().flex_wrap().children(apis))
            })
            .child(field("pi-model", t("modelLabel"), &self.model))
            .child(field("pi-key", t("apiKeyLabel"), &self.key))
            .child(label(if has_key { t("apiKeySetPlaceholder") } else { t("apiKeyHint") }))
            .when(custom.is_some(), |form| {
                form.child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("reasoningTitle")))
                    .child(tick("pi-reasoning", self.reasoning.enabled, t("reasoningEnableLabel")).on_click(cx.listener(|this, _, _, cx| this.toggle_reasoning(cx))))
                    .child(label(t("reasoningDescription")))
                    .when(self.reasoning.enabled, |form| {
                        form.child(label(t("levelsLabel")))
                            .child(h_flex().gap_1().flex_wrap().children(reasoning_levels))
                            .child(label(t("levelsHint")))
                            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(t("wireValuesTitle")))
                            .child(label(t("wireValuesHint")))
                            .children(wire)
                    })
            })
            .child(label(t("thinkingLabel")))
            .child(h_flex().gap_1().flex_wrap().children(levels))
            .children(catalog_hint.map(|hint| div().id("pi-catalog-hint").test_support().text_xs().text_color(muted).child(hint)))
            .children(clamped.map(|clamped| div().text_xs().text_color(warning).child(clamped)))
            .child(h_flex().child(div().id("pi-save").test_support().child(
                Button::new("pi-save-button").primary().small().label(t("saveConfig")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            )))
            .children(self.said.clone().map(|(said, failed)| div().id("pi-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
            .child(runtime)
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(t("projectTrustTitle")))
            .child(label(t("projectTrustDescription")))
            .children(trust_rows)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{clamp, implicit_wire, levels_from_map, map_of, reasoning_of, refusal, relative_agent_dir, relative_command, runtime_env, toggle_level, LevelMap, Reasoning, LEVELS};
    use crate::agent_env::Env;

    fn map(pairs: &[(&str, Option<&str>)]) -> LevelMap {
        pairs.iter().map(|(level, wire)| (level.to_string(), wire.map(str::to_string))).collect()
    }

    fn strings(levels: &[&str]) -> Vec<String> {
        levels.iter().map(|level| level.to_string()).collect()
    }

    #[test]
    fn pis_levels_are_read_and_written_as_pi_reads_them() {
        // Nothing mapped: all but xhigh and max. Mapped to nothing: gone. xhigh needs an entry.
        assert_eq!(levels_from_map(None), ["off", "minimal", "low", "medium", "high"]);
        assert_eq!(levels_from_map(Some(&map(&[("minimal", None), ("xhigh", Some("xhigh"))]))), ["off", "low", "medium", "high", "xhigh"]);
        assert_eq!((implicit_wire("off"), implicit_wire("high")), ("none", "high"));
        // Asked for a level the model lacks: the nearest above, else below.
        assert_eq!(clamp("medium", &["off", "high"]), "high");
        assert_eq!(clamp("max", &["off", "low"]), "low");
        assert_eq!(clamp("low", &["low"]), "low");
        assert_eq!(clamp("high", &[]), "off");

        // A declaration read and written again is what it was.
        let stored = map(&[("off", Some("none")), ("minimal", None), ("low", Some("LOW")), ("medium", None), ("xhigh", Some("xhigh")), ("max", None)]);
        let read = reasoning_of(Some(true), Some(&stored));
        assert_eq!(read, Reasoning { enabled: true, levels: strings(&["off", "low", "high", "xhigh"]), wire: BTreeMap::from([("low".to_string(), "LOW".to_string())]) });
        assert_eq!(map_of(&read), stored);
        // Never declared: off, and no levels to write but those pi offers by itself.
        assert!(!reasoning_of(None, None).enabled);
        // Toggled levels keep pi's order.
        assert_eq!(toggle_level(&strings(&["high", "low"]), "minimal"), strings(&["minimal", "low", "high"]));
        assert_eq!(toggle_level(&strings(&["low", "high"]), "low"), strings(&["high"]));
        assert_eq!(LEVELS.len(), 7);
    }

    #[test]
    fn which_pi_runs_and_what_is_refused() {
        let before: Env = [("PI_ACP_PI_COMMAND", "/old/pi"), ("PI_CODING_AGENT_DIR", "/old"), ("OTHER", "kept")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let custom = runtime_env(&before, true, " /opt/pi/bin/pi ", "~/.pi-work", "");
        assert_eq!(custom.get("PI_ACP_PI_COMMAND").map(String::as_str), Some("/opt/pi/bin/pi"));
        assert_eq!((custom.get("PI_CODING_AGENT_DIR").map(String::as_str), custom.get("PI_CODING_AGENT_SESSION_DIR"), custom.get("OTHER").map(String::as_str)), (Some("~/.pi-work"), None, Some("kept")));
        // The default: none of the three, the rest kept.
        assert_eq!(runtime_env(&before, false, "/ignored", "/ignored", "/ignored").into_iter().collect::<Vec<_>>(), [("OTHER".to_string(), "kept".to_string())]);
        // Custom with no command is the default too.
        assert!(!runtime_env(&before, true, " ", "/x", "").contains_key("PI_ACP_PI_COMMAND"));

        for (command, relative) in [("pi", false), ("/usr/bin/pi", false), ("./pi", true), ("bin/pi", true), ("C:\\pi\\pi.exe", false), ("", false)] {
            assert_eq!(relative_command(command), relative, "{command:?}");
        }
        for (dir, relative) in [("~/.pi", false), ("~", false), ("/abs", false), ("work/pi", true), ("", false)] {
            assert_eq!(relative_agent_dir(dir), relative, "{dir:?}");
        }

        let none = Reasoning::default();
        assert_eq!(refusal("rel/dir", "openai", "gpt", None, &none, None), Some("relativeAgentDir"));
        assert_eq!(refusal("", "openai", " ", None, &none, None), Some("providerModelRequired"));
        assert_eq!(refusal("", "own", "m", Some(" "), &none, None), Some("baseUrlRequired"));
        let empty = Reasoning { enabled: true, levels: Vec::new(), wire: BTreeMap::new() };
        assert_eq!(refusal("", "own", "m", Some("https://gw"), &empty, None), Some("levelsEmptyError"));
        let some = Reasoning { enabled: true, levels: strings(&["low"]), wire: BTreeMap::new() };
        assert_eq!(refusal("", "own", "m", Some("https://gw"), &some, Some("high")), Some("defaultLevelUnlisted"));
        assert_eq!(refusal("", "own", "m", Some("https://gw"), &some, Some("low")), None);
        // A level pi's own provider lacks is told, not refused.
        assert_eq!(refusal("", "openai", "gpt", None, &none, Some("max")), None);
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for level in LEVELS {
            assert!(catalog.has(&format!("AcpAgentSettings.pi.thinking.{level}")), "{level}");
        }
        for key in [
            "configManagement", "configDescription", "providerLabel", "modelLabel", "thinkingLabel", "apiKeyLabel", "apiKeyHint", "apiKeySetPlaceholder", "saveConfig", "providerModelRequired", "runtimeTitle",
            "runtimeDescription", "modeDefault", "modeDefaultHint", "modeCustom", "modeCustomHint", "commandLabel", "commandHint", "relativeCommandPath", "relativeAgentDir", "commandNotFound", "validate", "advanced",
            "configDirLabel", "sessionDirLabel", "flagsHint", "customIncomplete", "saveRuntime", "providerPlaceholder", "customProvider", "providerIdLabel", "apiProtocolLabel", "baseUrlLabel", "customProviderHint",
            "baseUrlRequired", "configDirSkillsNote", "dirHistoryNote", "reasoningTitle", "reasoningEnableLabel", "reasoningDescription", "levelsLabel", "levelsHint", "levelsEmptyError", "wireValuesTitle", "wireValuesHint",
            "defaultLevelUnlisted", "levelClamped", "binaryTitle", "binaryDescription", "binaryInstalled", "binaryMissing", "binaryChecking", "installBinary", "installing", "recheck", "projectTrustTitle",
            "projectTrustDescription", "projectTrustLoading", "projectTrustEmpty", "projectTrustTrusted", "projectTrustDenied", "projectTrustRevoke", "modelLevels", "modelNoThinking", "modelNotListed", "catalogUnavailable",
        ] {
            assert!(catalog.has(&format!("AcpAgentSettings.pi.{key}")), "{key}");
        }
        for key in ["piSaved", "savePiFailed", "piRuntimeSaved", "savePiRuntimeFailed", "piBinaryInstalled", "piBinaryInstallFailed", "piBinaryUninstalled", "piBinaryUninstallFailed", "savePiTrustFailed"] {
            assert!(catalog.has(&format!("AcpAgentSettings.toasts.{key}")), "{key}");
        }
        for key in ["actions.uninstall", "actions.confirmUninstall", "actions.cancel", "dialogs.confirmUninstallDescription", "grok.optionDefault"] {
            assert!(catalog.has(&format!("AcpAgentSettings.{key}")), "{key}");
        }
    }
}
