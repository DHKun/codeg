//! The agents the core knows, on the settings page: what is installed of
//! each, installing and upgrading it, removing it, and switching it on and
//! off for new conversations.
//!
//! The core does the work (the same functions the Tauri build's settings
//! page calls) and reports progress as events; this shows the list and the
//! last thing the core said about whatever is going on.
//!
//! An agent's environment can be set here, a variable at a time. It can
//! carry API keys, so a value whose name looks like a secret's never comes
//! this far: the page is told only that it is set ([`shown_value`]). An
//! agent's own config files are not held or edited here at all.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// How an agent gets onto the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A package installed globally with npm.
    Npm,
    /// An archive downloaded into the app's own cache.
    Binary,
    /// Run through `uvx`; what is installed is the `uv` tool.
    Uvx,
}

impl Kind {
    pub fn parse(distribution: &str) -> Kind {
        match distribution {
            "npx" => Kind::Npm,
            "uvx" => Kind::Uvx,
            _ => Kind::Binary,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Npm => "npm",
            Kind::Binary => "binary",
            Kind::Uvx => "uvx",
        }
    }
}

/// One agent as the page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRow {
    pub agent: AgentType,
    pub name: String,
    pub kind: Kind,
    /// Whether it can run on this machine at all (a build for this platform
    /// exists, `uv` can be had).
    pub available: bool,
    /// Offered when a conversation is started.
    pub enabled: bool,
    /// The user's order.
    pub order: i32,
    pub installed: Option<String>,
    /// The version the registry pins: what installing gets.
    pub pinned: Option<String>,
    /// The entry is an adapter around a vendor's own program.
    pub adapter: bool,
    /// Registered by the user.
    pub custom: bool,
    /// The environment it is started with, as stored here: each name with
    /// its value as it may be shown ([`shown_value`]).
    pub env: Vec<(String, String)>,
}

/// What stands for a value that is not shown.
pub const HIDDEN: &str = "••••••";

/// A variable's value as the page may show it: itself, unless the name
/// says it is something to keep (a key, a token, a password), in which case
/// only that there is one.
pub fn shown_value(name: &str, value: &str) -> String {
    let name = name.to_ascii_uppercase();
    let kept = ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "AUTH", "CREDENTIAL", "COOKIE"];
    if kept.iter().any(|word| name.contains(word)) {
        HIDDEN.to_string()
    } else {
        value.to_string()
    }
}

/// Whether `name` can name an environment variable: letters, digits and
/// underscores, not starting with a digit.
pub fn is_variable_name(name: &str) -> bool {
    let mut letters = name.chars();
    letters.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_') && letters.all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
}

/// Where what is installed stands against what the registry pins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Missing,
    Current,
    /// The registry pins something newer.
    Outdated,
}

/// The numbers of a version, for comparing: `1.10.2-beta.1` is `[1, 10, 2]`.
fn numbers(version: &str) -> Vec<u64> {
    let core = version.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next().unwrap_or(core);
    core.split('.').map_while(|part| part.parse().ok()).collect()
}

/// Whether `pinned` is a later version than `installed`. Versions that are
/// not numbers compare as not later: an upgrade is offered only when it is
/// known to be one.
pub fn later(pinned: &str, installed: &str) -> bool {
    let (pinned, installed) = (numbers(pinned), numbers(installed));
    !pinned.is_empty() && !installed.is_empty() && pinned > installed
}

impl AgentRow {
    pub fn standing(&self) -> Standing {
        match (&self.installed, &self.pinned) {
            (None, _) => Standing::Missing,
            (Some(installed), Some(pinned)) if later(pinned, installed) => Standing::Outdated,
            _ => Standing::Current,
        }
    }
}

/// What is being done to an agent right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Busy {
    pub agent: AgentType,
    pub removing: bool,
    /// The last line the core reported.
    pub line: SharedString,
}

/// A progress event of the core's, as far as the page cares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Line(String),
    Ended,
}

impl Progress {
    /// From the payload of an `app://agent-install` event:
    /// `{task_id, kind, payload}`.
    pub fn parse(event: &serde_json::Value) -> Option<(String, Progress)> {
        let task = event.get("task_id")?.as_str()?.to_string();
        let text = event.get("payload").and_then(|payload| payload.as_str()).unwrap_or_default();
        let progress = match event.get("kind")?.as_str()? {
            "log" => Progress::Line(text.lines().last().unwrap_or_default().to_string()),
            "completed" | "failed" => Progress::Ended,
            _ => return None,
        };
        Some((task, progress))
    }
}

pub struct AgentsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    rows: Vec<AgentRow>,
    loaded: bool,
    loading: bool,
    /// Asked for again while a load was under way.
    reload_wanted: bool,
    /// What is under way, by the task id its progress comes under.
    busy: HashMap<String, Busy>,
    next_task: u64,
    /// The agent whose row asks whether it is really to be removed.
    removing: Option<AgentType>,
    /// What went wrong the last time something was done to an agent.
    failed: HashMap<AgentType, SharedString>,
    /// The agent whose environment is open under its row, with the boxes a
    /// variable is added through (its name, its value).
    env_open: Option<(AgentType, Entity<InputState>, Entity<InputState>)>,
}

impl AgentsView {
    /// Made empty: the list is asked for when this part of the settings is
    /// shown ([`Self::show`]), since asking looks at what is installed on
    /// the machine.
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, _: &mut Context<Self>) -> Self {
        Self {
            core,
            catalog,
            rows: Vec::new(),
            loaded: false,
            loading: false,
            reload_wanted: false,
            busy: HashMap::new(),
            next_task: 0,
            removing: None,
            failed: HashMap::new(),
            env_open: None,
        }
    }

    // ---- an agent's environment ---------------------------------------------

    /// The agent whose environment is open under its row.
    pub fn env_open_for(&self) -> Option<AgentType> {
        self.env_open.as_ref().map(|(agent, ..)| *agent)
    }

    /// Open an agent's environment under its row, or close it.
    pub fn toggle_env(&mut self, agent: AgentType, window: &mut Window, cx: &mut Context<Self>) {
        if self.env_open_for() == Some(agent) {
            self.env_open = None;
            cx.notify();
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("NAME"));
        let value = cx.new(|cx| InputState::new(window, cx).placeholder("value"));
        cx.subscribe_in(&value, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.add_env(window, cx);
            }
        })
        .detach();
        self.failed.remove(&agent);
        self.env_open = Some((agent, name, value));
        cx.notify();
    }

    /// Store what is in the boxes as a variable of the open agent's
    /// environment. A name that is already there gets the new value.
    pub fn add_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((agent, name, value)) = self.env_open.clone() else { return };
        let (typed, set) = (name.read(cx).value().trim().to_string(), value.read(cx).value().to_string());
        if !is_variable_name(&typed) {
            self.failed.insert(agent, format!("{}: {typed:?}", self.catalog.t("AcpAgentSettings.envVars")).into());
            cx.notify();
            return;
        }
        name.update(cx, |input, cx| input.set_value("", window, cx));
        value.update(cx, |input, cx| input.set_value("", window, cx));
        self.set_env(agent, typed, Some(set), cx);
    }

    /// Set a variable of an agent's environment, or with `None` take it out.
    pub fn set_env(&mut self, agent: AgentType, name: String, value: Option<String>, cx: &mut Context<Self>) {
        self.failed.remove(&agent);
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.in_order({
                let core = core.clone();
                async move { core.set_agent_env_var(agent, name, value).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => tracing::info!("[native] an agent's environment was stored"),
                    Err(error) => {
                        this.failed.insert(agent, error.into());
                    }
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Under the row of the agent whose environment is open: what is set,
    /// each with a way to take it out, and the boxes one is added through.
    fn render_env(&self, index: usize, row: &AgentRow, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (agent, name, value) = self.env_open.as_ref().filter(|(agent, ..)| *agent == row.agent)?;
        let (agent, theme) = (*agent, cx.theme());
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let set = row.env.iter().enumerate().map(|(place, (variable, shown))| {
            let variable = variable.clone();
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .font_family(theme.mono_font_family.clone())
                .child(div().flex_none().child(variable.clone()))
                .child(div().flex_none().text_color(theme.muted_foreground).child("="))
                .child(div().flex_1().min_w_0().truncate().text_color(theme.muted_foreground).child(shown.clone()))
                .child(
                    div().id(("agent-env-remove", index * 1000 + place)).test_support().flex_none().child(
                        Button::new(("agent-env-remove-button", index * 1000 + place))
                            .ghost()
                            .xsmall()
                            .label(t("Folder.conversationCard.delete"))
                            .on_click(cx.listener(move |this, _, _, cx| this.set_env(agent, variable.clone(), None, cx))),
                    ),
                )
        });
        Some(
            v_flex()
                .w_full()
                .pl_8()
                .gap_1()
                .children(set)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().id("agent-env-name").test_support().w(px(220.)).child(Input::new(name).small()))
                        .child(div().id("agent-env-value").test_support().flex_1().min_w_0().child(Input::new(value).small()))
                        .child(
                            div().id("agent-env-save").test_support().flex_none().child(
                                Button::new("agent-env-save-button")
                                    .xsmall()
                                    .primary()
                                    .label(t("Folder.conversationCard.save"))
                                    .on_click(cx.listener(|this, _, window, cx| this.add_env(window, cx))),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// This part of the settings came up: ask for the list if it has not been.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        if !self.loaded && !self.loading {
            self.reload(cx);
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn rows(&self) -> &[AgentRow] {
        &self.rows
    }

    pub fn row(&self, agent: AgentType) -> Option<&AgentRow> {
        self.rows.iter().find(|row| row.agent == agent)
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn busy_with(&self, agent: AgentType) -> Option<&Busy> {
        self.busy.values().find(|busy| busy.agent == agent)
    }

    pub fn failure(&self, agent: AgentType) -> Option<&SharedString> {
        self.failed.get(&agent)
    }

    pub fn asks_to_remove(&self) -> Option<AgentType> {
        self.removing
    }

    /// Ask the core for the list again. It looks at what is installed, so
    /// one at a time.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.reload_wanted = true;
            return;
        }
        self.loading = true;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let listed = core.spawn({
                let core = core.clone();
                async move { core.agent_rows().await }
            });
            let rows = match listed.await {
                Ok(Ok(rows)) => Some(rows),
                Ok(Err(error)) => {
                    tracing::error!("[native] listing agents failed: {error}");
                    None
                }
                Err(_) => None,
            };
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if let Some(rows) = rows {
                    tracing::info!(
                        "[native] agents listed={} installed={}",
                        rows.len(),
                        rows.iter().filter(|row| row.installed.is_some()).count()
                    );
                    this.rows = rows;
                    this.loaded = true;
                }
                if std::mem::take(&mut this.reload_wanted) {
                    this.reload(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn begin(&mut self, agent: AgentType, removing: bool) -> String {
        self.next_task += 1;
        let task = format!("native-agents-{}-{}", std::process::id(), self.next_task);
        self.failed.remove(&agent);
        self.busy.insert(task.clone(), Busy { agent, removing, line: SharedString::default() });
        task
    }

    fn finish(&mut self, task: &str, agent: AgentType, result: Result<(), String>, cx: &mut Context<Self>) {
        self.busy.remove(task);
        if let Err(error) = result {
            // The whole of it is for the user; the log gets that it failed.
            tracing::error!("[native] an agent action failed");
            self.failed.insert(agent, error.into());
        }
        self.reload(cx);
        cx.notify();
    }

    /// Install the agent, or replace what is installed with what the
    /// registry pins.
    pub fn install(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        if self.busy_with(agent).is_some() {
            return;
        }
        let replace = self.row(agent).is_some_and(|row| row.installed.is_some());
        let task = self.begin(agent, false);
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let (core, task) = (core.clone(), task.clone());
                async move { core.install_agent(agent, replace, task).await }
            });
            let result = match done.await {
                Ok(result) => result.map(|_| ()),
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| this.finish(&task, agent, result, cx));
        })
        .detach();
        cx.notify();
    }

    /// Have the agent's row ask whether it is really to be removed.
    pub fn ask_remove(&mut self, agent: Option<AgentType>, cx: &mut Context<Self>) {
        self.removing = agent;
        cx.notify();
    }

    /// Remove what is installed of the agent.
    pub fn remove(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        self.removing = None;
        if self.busy_with(agent).is_some() {
            return;
        }
        let task = self.begin(agent, true);
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let (core, task) = (core.clone(), task.clone());
                async move { core.uninstall_agent(agent, task).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| this.finish(&task, agent, result, cx));
        })
        .detach();
        cx.notify();
    }

    /// Offer the agent for new conversations, or stop offering it.
    pub fn set_enabled(&mut self, agent: AgentType, enabled: bool, cx: &mut Context<Self>) {
        // Shown at once; the list that comes back says what is stored.
        if let Some(row) = self.rows.iter_mut().find(|row| row.agent == agent) {
            row.enabled = enabled;
        }
        self.failed.remove(&agent);
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.in_order({
                let core = core.clone();
                async move { core.set_agent_enabled(agent, enabled).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.failed.insert(agent, error.into());
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// What the core reported about a task of ours. Others' tasks (an
    /// install offered in a conversation) are not ours to show.
    pub fn on_progress(&mut self, task: &str, progress: Progress, cx: &mut Context<Self>) {
        let Some(busy) = self.busy.get_mut(task) else { return };
        if let Progress::Line(line) = progress {
            if !line.trim().is_empty() {
                busy.line = line.into();
                cx.notify();
            }
        }
    }

    fn render_row(&self, index: usize, row: &AgentRow, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let agent = row.agent;
        let busy = self.busy_with(agent);
        let standing = row.standing();

        let version: SharedString = match (&row.installed, standing) {
            (None, _) => t("AcpAgentSettings.version.notInstalled"),
            (Some(installed), Standing::Outdated) => {
                format!("{installed} → {}", row.pinned.as_deref().unwrap_or_default()).into()
            }
            (Some(installed), _) => installed.clone().into(),
        };
        let badge = |text: SharedString| {
            div()
                .flex_none()
                .px_1()
                .rounded_sm()
                .border_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };

        let actions: AnyElement = if let Some(busy) = busy {
            let doing = if busy.removing { t("AcpAgentSettings.actions.uninstalling") } else { t("AcpAgentSettings.pi.installing") };
            div().flex_none().text_xs().text_color(theme.muted_foreground).child(doing).into_any_element()
        } else if self.removing == Some(agent) {
            h_flex()
                .flex_none()
                .gap_2()
                .child(
                    div().id(("agent-remove-confirm", index)).test_support().child(
                        Button::new(("agent-remove-confirm-button", index))
                            .danger()
                            .xsmall()
                            .label(t("AcpAgentSettings.actions.confirmUninstall"))
                            .on_click(cx.listener(move |this, _, _, cx| this.remove(agent, cx))),
                    ),
                )
                .child(
                    Button::new(("agent-remove-cancel", index))
                        .ghost()
                        .xsmall()
                        .label(t("AcpAgentSettings.actions.cancel"))
                        .on_click(cx.listener(|this, _, _, cx| this.ask_remove(None, cx))),
                )
                .into_any_element()
        } else {
            let install = (row.available && standing != Standing::Current).then(|| {
                let label = match standing {
                    Standing::Outdated => t("AcpAgentSettings.actions.upgrade"),
                    _ => t("AcpAgentSettings.actions.install"),
                };
                div().id(("agent-install", index)).test_support().child(
                    Button::new(("agent-install-button", index))
                        .primary()
                        .xsmall()
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.install(agent, cx))),
                )
            });
            let remove = row.installed.is_some().then(|| {
                div().id(("agent-remove", index)).test_support().child(
                    Button::new(("agent-remove-button", index))
                        .ghost()
                        .xsmall()
                        .label(t("AcpAgentSettings.actions.uninstall"))
                        .on_click(cx.listener(move |this, _, _, cx| this.ask_remove(Some(agent), cx))),
                )
            });
            h_flex().flex_none().gap_2().children(install).children(remove).into_any_element()
        };

        let env_open = self.env_open_for() == Some(agent);
        let env_label: SharedString = match row.env.len() {
            0 => t("AcpAgentSettings.envVars"),
            set => format!("{} {set}", t("AcpAgentSettings.envVars")).into(),
        };
        let env_button = div().id(("agent-env", index)).test_support().flex_none().child(
            Button::new(("agent-env-button", index))
                .xsmall()
                .when(env_open, |button| button.outline())
                .when(!env_open, |button| button.ghost())
                .label(env_label)
                .on_click(cx.listener(move |this, _, window, cx| this.toggle_env(agent, window, cx))),
        );

        let enabled = row.enabled;
        let switch = div().id(("agent-enabled", index)).test_support().flex_none().child(
            Button::new(("agent-enabled-button", index))
                .xsmall()
                .when(enabled, |button| button.outline())
                .when(!enabled, |button| button.ghost())
                .label(if enabled { t("AcpAgentSettings.status.enabled") } else { t("AcpAgentSettings.status.disabled") })
                .on_click(cx.listener(move |this, _, _, cx| this.set_enabled(agent, !enabled, cx))),
        );

        // Under the row: what the core last said while it works, or why the
        // last action failed.
        let note = match (busy, self.failed.get(&agent)) {
            (Some(busy), _) if !busy.line.is_empty() => Some((busy.line.clone(), theme.muted_foreground)),
            (None, Some(why)) => Some((why.clone(), theme.danger)),
            _ => None,
        };

        v_flex()
            .w_full()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .child(switch)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .when(!enabled, |name| name.text_color(theme.muted_foreground))
                                    .child(row.name.clone()),
                            )
                            .child(badge(row.kind.label().into()))
                            .when(row.adapter, |line| line.child(badge(t("AcpAgentSettings.adapter.badge"))))
                            .when(row.custom, |line| line.child(badge(t("AcpAgentSettings.customAgentBadge")))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(if row.installed.is_some() { theme.foreground } else { theme.muted_foreground })
                            .child(version),
                    )
                    .child(env_button)
                    .child(actions),
            )
            .children(self.render_env(index, row, cx))
            .children(note.map(|(text, color)| div().w_full().truncate().text_xs().text_color(color).child(text)))
            .into_any_element()
    }
}

impl Render for AgentsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let header = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("AcpAgentSettings.title")))
            .child(
                div().id("agents-refresh").test_support().child(
                    Button::new("agents-refresh-button")
                        .ghost()
                        .xsmall()
                        .loading(self.loading)
                        .label(t("AcpAgentSettings.actions.refreshCheck"))
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                ),
            );
        let body: AnyElement = if !self.loaded {
            div()
                .py_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t("AcpAgentSettings.loadingAgents"))
                .into_any_element()
        } else if self.rows.is_empty() {
            div()
                .py_2()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(t("AcpAgentSettings.emptyNoAgent"))
                .into_any_element()
        } else {
            let rows: Vec<AnyElement> =
                self.rows.clone().iter().enumerate().map(|(index, row)| self.render_row(index, row, cx)).collect();
            v_flex().w_full().children(rows).into_any_element()
        };
        v_flex().w_full().gap_2().child(header).child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{later, AgentRow, Kind, Progress, Standing};
    use codeg_lib::models::AgentType;

    fn row(installed: Option<&str>, pinned: Option<&str>) -> AgentRow {
        AgentRow {
            agent: AgentType::ClaudeCode,
            name: "Claude Code".into(),
            kind: Kind::Npm,
            available: true,
            enabled: true,
            order: 0,
            installed: installed.map(str::to_string),
            pinned: pinned.map(str::to_string),
            adapter: true,
            custom: false,
            env: Vec::new(),
        }
    }

    #[test]
    fn what_looks_like_a_secret_is_not_shown_and_a_name_must_be_a_variables() {
        use super::{is_variable_name, shown_value, HIDDEN};
        assert_eq!(shown_value("ANTHROPIC_BASE_URL", "https://example.test"), "https://example.test");
        assert_eq!(shown_value("NODE_OPTIONS", "--max-old-space-size=4096"), "--max-old-space-size=4096");
        for name in ["ANTHROPIC_API_KEY", "anthropic_auth_token", "GH_TOKEN", "DB_PASSWORD", "Client_Secret", "SESSION_COOKIE"] {
            assert_eq!(shown_value(name, "sk-not-a-real-one"), HIDDEN, "{name}");
        }
        assert!(is_variable_name("ANTHROPIC_BASE_URL") && is_variable_name("_x1"));
        for name in ["", "1ST", "A B", "A=B", "路径", "A-B"] {
            assert!(!is_variable_name(name), "{name:?}");
        }
    }

    #[test]
    fn an_upgrade_is_offered_only_when_the_pinned_version_is_known_to_be_later() {
        assert!(later("0.10.0", "0.9.12"), "by number, not by letter");
        assert!(later("1.2.1", "1.2"));
        assert!(later("v2.0.0", "1.9.9-beta.3"));
        assert!(!later("1.2.3", "1.2.3"));
        assert!(!later("1.2.3", "1.3.0"), "the user has something newer");
        assert!(!later("latest", "1.0.0"), "not a number: not known to be later");
        assert!(!later("1.0.0", "unknown"));

        assert_eq!(row(None, Some("1.0.0")).standing(), Standing::Missing);
        assert_eq!(row(Some("1.0.0"), Some("1.0.0")).standing(), Standing::Current);
        assert_eq!(row(Some("1.0.0"), Some("1.1.0")).standing(), Standing::Outdated);
        assert_eq!(row(Some("1.2.0"), Some("1.1.0")).standing(), Standing::Current);
        assert_eq!(row(Some("1.0.0"), None).standing(), Standing::Current);
    }

    #[test]
    fn the_kind_is_read_from_what_the_core_calls_the_distribution() {
        assert_eq!(Kind::parse("npx"), Kind::Npm);
        assert_eq!(Kind::parse("binary"), Kind::Binary);
        assert_eq!(Kind::parse("uvx"), Kind::Uvx);
    }

    #[test]
    fn progress_is_read_from_the_install_event() {
        let event = |kind: &str, payload: &str| serde_json::json!({ "task_id": "t1", "kind": kind, "payload": payload });
        assert_eq!(Progress::parse(&event("log", "added 3 packages\nfound 0 vulnerabilities")), Some(("t1".into(), Progress::Line("found 0 vulnerabilities".into()))));
        assert_eq!(Progress::parse(&event("completed", "done")), Some(("t1".into(), Progress::Ended)));
        assert_eq!(Progress::parse(&event("failed", "no network")), Some(("t1".into(), Progress::Ended)));
        assert_eq!(Progress::parse(&event("started", "")), None);
        assert_eq!(Progress::parse(&serde_json::json!({ "kind": "log" })), None);
    }
}
