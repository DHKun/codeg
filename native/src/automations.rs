//! Automations: something an agent is told to do in a folder, by a
//! schedule or when asked to, with nobody at the window.
//!
//! The core keeps them and runs them (its automation engine, started with
//! the core): a run opens a conversation of its own, sends the prompt, and
//! is settled when the agent's turn ends. This is the page they are made,
//! changed, started and looked at on.
//!
//! A schedule is a five-field cron line, reckoned in this machine's time
//! zone. When it next comes due is always asked of the core, which is what
//! will run it.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// An automation, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Automation {
    pub id: i32,
    pub name: String,
    /// Off, it runs only when started by hand.
    pub enabled: bool,
    /// The cron line it runs by; `None` for one that is only started by hand.
    pub cron: Option<String>,
    /// When it next runs, in milliseconds since the epoch: only for one
    /// that has a schedule and is on.
    pub next_run: Option<i64>,
    /// The agent that runs it, by the core's name for it.
    pub agent: String,
    pub folder: Option<i32>,
    /// Each run in a git worktree of its own, rather than in the folder.
    pub own_worktree: bool,
    /// What the agent is told.
    pub prompt: String,
    pub last_run: Option<i64>,
    pub last_status: Option<RunStatus>,
    /// Runs that failed since the list was last looked at.
    pub failures_unseen: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    /// Came due while the run before it was still going.
    Skipped,
}

impl RunStatus {
    /// From the core's name for it.
    pub fn parse(name: &str) -> Option<RunStatus> {
        Some(match name {
            "running" => RunStatus::Running,
            "succeeded" => RunStatus::Succeeded,
            "failed" => RunStatus::Failed,
            "cancelled" => RunStatus::Cancelled,
            "skipped" => RunStatus::Skipped,
            _ => return None,
        })
    }

    fn key(self) -> &'static str {
        match self {
            RunStatus::Running => "Automations.statusRunning",
            RunStatus::Succeeded => "Automations.statusSucceeded",
            RunStatus::Failed => "Automations.statusFailed",
            RunStatus::Cancelled => "Automations.statusCancelled",
            RunStatus::Skipped => "Automations.statusSkipped",
        }
    }
}

/// One run of an automation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub id: i32,
    pub status: RunStatus,
    /// Started by hand rather than by the schedule.
    pub by_hand: bool,
    pub began: Option<i64>,
    pub ended: Option<i64>,
    /// The conversation it was had in, once there is one.
    pub conversation: Option<i32>,
    /// Why it failed, or what it came to.
    pub said: Option<String>,
}

/// What a form asks to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub prompt: String,
    pub agent: String,
    pub folder: Option<i32>,
    pub cron: Option<String>,
    pub own_worktree: bool,
    pub enabled: bool,
}

/// What is missing from a form, before the core is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Name,
    Prompt,
    Folder,
    Cron,
}

impl Missing {
    fn key(self) -> &'static str {
        match self {
            Missing::Name => "Automations.errorName",
            Missing::Prompt => "Automations.errorPrompt",
            Missing::Folder => "Automations.errorFolder",
            Missing::Cron => "Automations.errorCron",
        }
    }
}

/// What a form's boxes amount to, or the first thing missing from them.
/// `cron` is `None` for an automation that is only started by hand.
pub fn wanted(name: &str, prompt: &str, agent: &str, folder: Option<i32>, cron: Option<&str>, own_worktree: bool, enabled: bool) -> Result<Wanted, Missing> {
    let (name, prompt) = (name.trim(), prompt.trim());
    if name.is_empty() {
        return Err(Missing::Name);
    }
    if prompt.is_empty() {
        return Err(Missing::Prompt);
    }
    if folder.is_none() {
        return Err(Missing::Folder);
    }
    let cron = match cron.map(str::trim) {
        Some("") => return Err(Missing::Cron),
        cron => cron.map(str::to_string),
    };
    Ok(Wanted { name: name.to_string(), prompt: prompt.to_string(), agent: agent.to_string(), folder, cron, own_worktree, enabled })
}

/// A schedule, as far as it can be said in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Schedule {
    /// None: started by hand.
    Manual,
    EveryMinutes(u32),
    Hourly,
    Daily { hour: u32, minute: u32 },
    Weekdays { hour: u32, minute: u32 },
    /// `day` counts from Sunday, which is 0.
    Weekly { day: u32, hour: u32, minute: u32 },
    Monthly { day: u32, hour: u32, minute: u32 },
    /// A cron line that says more than the above: shown as it is.
    Other(String),
}

/// Read a cron line as one of the schedules there are words for.
pub fn read_schedule(cron: Option<&str>) -> Schedule {
    let Some(cron) = cron.map(str::trim).filter(|cron| !cron.is_empty()) else { return Schedule::Manual };
    let fields: Vec<&str> = cron.split_whitespace().collect();
    let other = || Schedule::Other(cron.to_string());
    let [minute, hour, day_of_month, month, day_of_week] = fields.as_slice() else { return other() };
    if *month != "*" {
        return other();
    }
    let number = |field: &str, below: u32| field.parse::<u32>().ok().filter(|value| *value < below);
    if let (Some(step), "*", "*", "*") = (minute.strip_prefix("*/").and_then(|step| step.parse::<u32>().ok()).filter(|step| (1..60).contains(step)), *hour, *day_of_month, *day_of_week) {
        return Schedule::EveryMinutes(step);
    }
    let Some(minute) = number(minute, 60) else { return other() };
    if (*hour, *day_of_month, *day_of_week) == ("*", "*", "*") {
        return if minute == 0 { Schedule::Hourly } else { other() };
    }
    let Some(hour) = number(hour, 24) else { return other() };
    match (*day_of_month, *day_of_week) {
        ("*", "*") => Schedule::Daily { hour, minute },
        ("*", "1-5") => Schedule::Weekdays { hour, minute },
        // Seven is Sunday too.
        ("*", day) => number(day, 8).map_or_else(other, |day| Schedule::Weekly { day: day % 7, hour, minute }),
        (day, "*") => day.parse::<u32>().ok().filter(|day| (1..=31).contains(day)).map_or_else(other, |day| Schedule::Monthly { day, hour, minute }),
        _ => other(),
    }
}

/// A schedule in the reader's language.
pub fn schedule_words(schedule: &Schedule, catalog: &Catalog) -> String {
    let time = |hour: &u32, minute: &u32| format!("{hour:02}:{minute:02}");
    match schedule {
        Schedule::Manual => catalog.t("Automations.manual"),
        Schedule::EveryMinutes(step) => catalog.tf("Automations.schedEveryMinutes", &[("n", (*step as usize).into())]),
        Schedule::Hourly => catalog.t("Automations.schedHourly"),
        Schedule::Daily { hour, minute } => catalog.tf("Automations.schedDaily", &[("time", time(hour, minute).as_str().into())]),
        Schedule::Weekdays { hour, minute } => catalog.tf("Automations.schedWeekdays", &[("time", time(hour, minute).as_str().into())]),
        Schedule::Weekly { day, hour, minute } => {
            let day = catalog.t(&format!("Automations.dow{day}"));
            catalog.tf("Automations.schedWeekly", &[("day", day.as_str().into()), ("time", time(hour, minute).as_str().into())])
        }
        Schedule::Monthly { day, hour, minute } => {
            catalog.tf("Automations.schedMonthly", &[("day", (*day as usize).into()), ("time", time(hour, minute).as_str().into())])
        }
        Schedule::Other(cron) => cron.clone(),
    }
}

/// A moment, to the minute, on this machine's clock.
fn when(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at).map_or_else(String::new, |at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
}

/// The schedules offered ready-made: the words for each, and its cron line.
const PRESETS: [(&str, &str); 3] =
    [("Automations.presetHourly", "0 * * * *"), ("Automations.presetDaily", "0 9 * * *"), ("Automations.presetWeekdays", "0 9 * * 1-5")];

pub enum AutomationsEvent {
    /// Show the conversation a run was had in.
    Open(i32),
    Closed,
}

impl EventEmitter<AutomationsEvent> for AutomationsView {}

/// The form: on an automation there is, to change it, or for a new one.
struct Form {
    of: Option<i32>,
    agent: String,
    folder: Option<i32>,
    scheduled: bool,
    own_worktree: bool,
    enabled: bool,
}

pub struct AutomationsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The agents an automation can be given to: the core's name for each,
    /// and the name it is shown under.
    agents: Vec<(String, SharedString)>,
    /// The folders one can run in.
    folders: Vec<(i32, SharedString)>,
    listed: Vec<Automation>,
    loaded: bool,
    /// The automation whose runs are shown beside the list.
    selected: Option<i32>,
    runs: Vec<Run>,
    form: Option<Form>,
    name: Entity<InputState>,
    prompt: Entity<TextareaState>,
    cron: Entity<InputState>,
    /// What the cron line in the form comes to: when it next comes due,
    /// or why it is no cron line.
    preview: Option<Result<Option<i64>, String>>,
    /// The automation that asks whether it is really to be deleted.
    removing: Option<i32>,
    /// What the last thing done came to: `(it failed, the words)`.
    said: Option<(bool, SharedString)>,
}

impl AutomationsView {
    pub fn new(
        core: Arc<Core>,
        catalog: Rc<Catalog>,
        agents: Vec<(String, SharedString)>,
        folders: Vec<(i32, SharedString)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Automations.namePlaceholder")));
        let prompt = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 14).placeholder(catalog.t("Automations.promptPlaceholder")));
        let cron = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Automations.cronPlaceholder")));
        cx.subscribe(&cron, |this: &mut Self, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.reckon(cx);
            }
        })
        .detach();
        let mut view = Self {
            core,
            catalog,
            agents,
            folders,
            listed: Vec::new(),
            loaded: false,
            selected: None,
            runs: Vec::new(),
            form: None,
            name,
            prompt,
            cron,
            preview: None,
            removing: None,
            said: None,
        };
        view.reload(cx);
        view
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    /// The folders changed (one was opened or taken off the list).
    pub fn set_folders(&mut self, folders: Vec<(i32, SharedString)>, cx: &mut Context<Self>) {
        self.folders = folders;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn listed(&self) -> &[Automation] {
        &self.listed
    }

    pub fn selected(&self) -> Option<i32> {
        self.selected
    }

    /// The runs of the automation that is selected, the latest first.
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// What the last thing done came to: `(it failed, the words)`.
    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(failed, words)| (*failed, words.to_string()))
    }

    /// The automation the form is open on: `Some(None)` for a new one.
    pub fn form_of(&self) -> Option<Option<i32>> {
        self.form.as_ref().map(|form| form.of)
    }

    /// What the cron line in the form comes to.
    pub fn preview(&self) -> Option<&Result<Option<i64>, String>> {
        self.preview.as_ref()
    }

    pub fn asks_to_remove(&self) -> Option<i32> {
        self.removing
    }

    /// Read the list again, and the runs of what is selected.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.automations().await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(listed) => {
                        tracing::info!("[native] automations={}", listed.len());
                        this.listed = listed;
                        this.loaded = true;
                        // What was selected may be gone; with nothing selected, the first is.
                        if !this.selected.is_some_and(|id| this.listed.iter().any(|automation| automation.id == id)) {
                            this.selected = this.listed.first().map(|automation| automation.id);
                            this.runs.clear();
                        }
                        this.load_runs(cx);
                    }
                    Err(error) => this.said = Some((true, error.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_runs(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.automation_runs(id).await }
            });
            let Ok(Ok(runs)) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                // Another was selected meanwhile: not its runs.
                if this.selected == Some(id) {
                    this.runs = runs;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Show the runs of this automation beside the list.
    pub fn select(&mut self, id: i32, cx: &mut Context<Self>) {
        if self.selected != Some(id) {
            self.selected = Some(id);
            self.runs.clear();
            self.removing = None;
            self.load_runs(cx);
        }
        self.form = None;
        cx.notify();
    }

    /// Open the form: on an automation, to change it, or empty for a new one.
    pub fn open_form(&mut self, of: Option<i32>, window: &mut Window, cx: &mut Context<Self>) {
        let stored = of.and_then(|id| self.listed.iter().find(|automation| automation.id == id)).cloned();
        let (name, prompt, cron) = match &stored {
            Some(automation) => (automation.name.clone(), automation.prompt.clone(), automation.cron.clone().unwrap_or_default()),
            None => Default::default(),
        };
        self.name.update(cx, |state, cx| state.set_value(name, window, cx));
        self.prompt.update(cx, |state, cx| state.set_value(prompt, window, cx));
        self.cron.update(cx, |state, cx| state.set_value(cron, window, cx));
        self.form = Some(match &stored {
            Some(automation) => Form {
                of: Some(automation.id),
                agent: automation.agent.clone(),
                folder: automation.folder,
                scheduled: automation.cron.is_some(),
                own_worktree: automation.own_worktree,
                enabled: automation.enabled,
            },
            // A new one starts with the first agent, in the only folder when
            // there is only one, started by hand, and switched on.
            None => Form {
                of: None,
                agent: self.agents.first().map(|(agent, _)| agent.clone()).unwrap_or_default(),
                folder: match self.folders.as_slice() {
                    [(only, _)] => Some(*only),
                    _ => None,
                },
                scheduled: false,
                own_worktree: false,
                enabled: true,
            },
        });
        self.removing = None;
        self.said = None;
        self.reckon(cx);
        cx.notify();
    }

    pub fn close_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    pub fn choose_agent(&mut self, agent: &str, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.agent = agent.to_string();
            cx.notify();
        }
    }

    pub fn choose_folder(&mut self, folder: i32, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.folder = Some(folder);
            cx.notify();
        }
    }

    /// In the form: by a schedule, or only when started by hand.
    pub fn set_scheduled(&mut self, scheduled: bool, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.scheduled = scheduled;
            self.reckon(cx);
            cx.notify();
        }
    }

    /// In the form: each run in a git worktree of its own, or in the folder.
    pub fn toggle_worktree(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.own_worktree = !form.own_worktree;
            cx.notify();
        }
    }

    /// In the form: one of the schedules offered ready-made.
    pub fn use_preset(&mut self, cron: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.cron.update(cx, |state, cx| state.set_value(cron, window, cx));
        self.reckon(cx);
    }

    /// Work out what the cron line in the form comes to. The core reckons
    /// it, the way its scheduler will.
    fn reckon(&mut self, cx: &mut Context<Self>) {
        let typed = self.cron.read(cx).value().trim().to_string();
        let scheduled = self.form.as_ref().is_some_and(|form| form.scheduled);
        self.preview = (scheduled && !typed.is_empty()).then(|| self.core.automation_next_run(&typed));
        cx.notify();
    }

    /// Store what the form holds. What is missing from it is said, by this
    /// page or by the core, and nothing is written.
    pub fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else { return };
        let (name, prompt, cron) = (self.name.read(cx).value().to_string(), self.prompt.read(cx).value().to_string(), self.cron.read(cx).value().to_string());
        let wanted = match wanted(&name, &prompt, &form.agent, form.folder, form.scheduled.then_some(cron.as_str()), form.own_worktree, form.enabled) {
            Ok(wanted) => wanted,
            Err(missing) => {
                self.said = Some((true, self.catalog.t(missing.key()).into()));
                cx.notify();
                return;
            }
        };
        let of = form.of;
        let core = self.core.clone();
        self.said = None;
        cx.spawn(async move |this, cx| {
            let saved = core.in_order({
                let core = core.clone();
                async move { core.save_automation(of, wanted).await }
            });
            let result = saved.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(id) => {
                        this.form = None;
                        this.selected = Some(id);
                        this.runs.clear();
                    }
                    // The form stays, for what was refused to be put right.
                    Err(error) => this.said = Some((true, error.into())),
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Do something to what is stored and read the list again; what went
    /// wrong is said.
    fn change<F>(&mut self, cx: &mut Context<Self>, run: impl FnOnce(Arc<Core>) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let core = self.core.clone();
        self.said = None;
        cx.spawn(async move |this, cx| {
            let ran = core.in_order(run(core.clone()));
            let result = ran.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.said = Some((true, error.into()));
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn set_enabled(&mut self, id: i32, enabled: bool, cx: &mut Context<Self>) {
        self.change(cx, move |core| async move { core.set_automation_enabled(id, enabled).await });
    }

    /// Ask whether an automation is really to be deleted, or with `None`
    /// take the question back.
    pub fn ask_remove(&mut self, id: Option<i32>, cx: &mut Context<Self>) {
        self.removing = id;
        cx.notify();
    }

    pub fn remove(&mut self, id: i32, cx: &mut Context<Self>) {
        self.removing = None;
        self.change(cx, move |core| async move { core.delete_automation(id).await });
    }

    /// Start an automation now, whatever its schedule.
    pub fn run_now(&mut self, id: i32, cx: &mut Context<Self>) {
        self.change(cx, move |core| async move { core.run_automation(id).await.map(drop) });
    }

    /// Stop a run that is under way.
    pub fn cancel_run(&mut self, run: i32, cx: &mut Context<Self>) {
        self.change(cx, move |core| async move { core.cancel_automation_run(run).await });
    }

    fn agent_name(&self, agent: &str) -> SharedString {
        self.agents.iter().find(|(known, _)| known == agent).map_or_else(|| agent.to_string().into(), |(_, name)| name.clone())
    }

    fn folder_name(&self, folder: Option<i32>) -> Option<SharedString> {
        self.folders.iter().find(|(id, _)| Some(*id) == folder).map(|(_, name)| name.clone())
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Automations.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let choice = |id: SharedString, on: bool, name: SharedString| Button::new(id).xsmall().when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(name);
        let agents = self.agents.iter().map(|(agent, name)| {
            let to = agent.clone();
            choice(format!("automation-agent-{agent}").into(), form.agent == *agent, name.clone()).on_click(cx.listener(move |this, _, _, cx| this.choose_agent(&to, cx)))
        });
        let folders = self.folders.iter().map(|(folder, name)| {
            let to = *folder;
            div().id(("automation-folder", *folder as usize)).test_support().child(
                choice(format!("automation-folder-button-{folder}").into(), form.folder == Some(*folder), name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_folder(to, cx))),
            )
        });
        let presets = PRESETS.into_iter().map(|(key, cron)| {
            Button::new(SharedString::from(format!("automation-preset-{cron}")))
                .ghost()
                .xsmall()
                .label(self.catalog.t(key))
                .on_click(cx.listener(move |this, _, window, cx| this.use_preset(cron, window, cx)))
        });
        let preview = self.preview.as_ref().map(|preview| match preview {
            Ok(Some(at)) => div().text_xs().text_color(muted).child(format!("{} {}", t("nextRun"), when(*at))),
            Ok(None) => div().text_xs().text_color(muted).child(format!("{} {}", t("nextRun"), t("never"))),
            Err(why) => div().text_xs().text_color(theme.danger).child(why.clone()),
        });
        let schedule = form.scheduled.then(|| {
            v_flex()
                .gap_1()
                .child(label(t("cron")))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().id("automation-cron").test_support().w(px(200.)).font_family(theme.mono_font_family.clone()).child(Input::new(&self.cron).small()))
                        .children(presets),
                )
                .children(preview)
        });
        v_flex()
            .gap_2()
            .p_4()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(if form.of.is_some() { t("edit") } else { t("new") }))
            .child(label(t("name")))
            .child(div().id("automation-name").test_support().max_w(px(420.)).child(Input::new(&self.name).small()))
            .child(label(t("prompt")))
            .child(div().id("automation-prompt").test_support().child(Textarea::new(&self.prompt)))
            .child(label(t("agent")))
            .child(h_flex().gap_1().flex_wrap().children(agents))
            .child(label(t("folder")))
            .child(h_flex().gap_1().flex_wrap().children(folders))
            .child(label(t("trigger")))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div().id("automation-by-hand").test_support().child(
                            choice("automation-by-hand-button".into(), !form.scheduled, t("triggerManual")).on_click(cx.listener(|this, _, _, cx| this.set_scheduled(false, cx))),
                        ),
                    )
                    .child(
                        div().id("automation-scheduled").test_support().child(
                            choice("automation-scheduled-button".into(), form.scheduled, t("triggerSchedule")).on_click(cx.listener(|this, _, _, cx| this.set_scheduled(true, cx))),
                        ),
                    ),
            )
            .children(schedule)
            .child(label(t("isolation")))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div().id("automation-worktree").test_support().flex_none().child(
                            choice("automation-worktree-button".into(), form.own_worktree, t("isolationWorktree")).on_click(cx.listener(|this, _, _, cx| this.toggle_worktree(cx))),
                        ),
                    )
                    .when(!form.own_worktree, |line| line.child(div().flex_1().min_w_0().text_xs().text_color(muted).child(t("isolationSharedCaveat")))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        div()
                            .id("automation-save")
                            .test_support()
                            .child(Button::new("automation-save-button").primary().small().label(t("save")).on_click(cx.listener(|this, _, _, cx| this.save_form(cx)))),
                    )
                    .child(Button::new("automation-form-cancel").ghost().small().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| this.close_form(cx)))),
            )
            .into_any_element()
    }

    /// Beside the list: what the selected automation is, what can be done
    /// with it, and what it has run.
    fn render_detail(&self, automation: &Automation, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Automations.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let id = automation.id;
        let running = self.runs.iter().find(|run| run.status == RunStatus::Running).map(|run| run.id);
        let field = |name: SharedString, value: SharedString| h_flex().gap_3().text_xs().child(div().w_24().flex_none().text_color(muted).child(name)).child(div().flex_1().min_w_0().child(value));
        let schedule: SharedString = schedule_words(&read_schedule(automation.cron.as_deref()), &self.catalog).into();
        let next: Option<SharedString> = automation.next_run.map(|at| when(at).into());
        let enabled = automation.enabled;
        let actions = h_flex()
            .gap_2()
            .child(match running {
                // Under way: it can be stopped, not started again.
                Some(run) => div().id("automation-cancel-run").test_support().child(
                    Button::new("automation-cancel-run-button").outline().small().label(t("cancelRun")).on_click(cx.listener(move |this, _, _, cx| this.cancel_run(run, cx))),
                ),
                None => div().id("automation-run").test_support().child(
                    Button::new("automation-run-button").primary().small().label(t("runNow")).on_click(cx.listener(move |this, _, _, cx| this.run_now(id, cx))),
                ),
            })
            .child(
                div().id("automation-edit").test_support().child(
                    Button::new("automation-edit-button").ghost().small().label(t("edit")).on_click(cx.listener(move |this, _, window, cx| this.open_form(Some(id), window, cx))),
                ),
            )
            .child(
                div().id("automation-enabled").test_support().child(
                    Button::new("automation-enabled-button")
                        .ghost()
                        .small()
                        .label(if enabled { t("disable") } else { t("enable") })
                        .on_click(cx.listener(move |this, _, _, cx| this.set_enabled(id, !enabled, cx))),
                ),
            )
            .child(if self.removing == Some(id) {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_xs().text_color(theme.danger).child(t("deleteTitle")))
                    .child(
                        div().id("automation-remove-confirm").test_support().child(
                            Button::new("automation-remove-confirm-button").danger().small().label(t("delete")).on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx))),
                        ),
                    )
                    .child(Button::new("automation-remove-cancel").ghost().small().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| this.ask_remove(None, cx))))
                    .into_any_element()
            } else {
                div()
                    .id("automation-remove")
                    .test_support()
                    .child(Button::new("automation-remove-button").ghost().small().label(t("delete")).on_click(cx.listener(move |this, _, _, cx| this.ask_remove(Some(id), cx))))
                    .into_any_element()
            });
        let runs: Vec<AnyElement> = self
            .runs
            .iter()
            .enumerate()
            .map(|(index, run)| {
                let colour = match run.status {
                    RunStatus::Succeeded => theme.success,
                    RunStatus::Failed => theme.danger,
                    RunStatus::Running => theme.info,
                    RunStatus::Cancelled | RunStatus::Skipped => muted,
                };
                let open = run.conversation.map(|conversation| {
                    div().id(("automation-run-open", index)).test_support().flex_none().child(
                        Button::new(("automation-run-open-button", index))
                            .ghost()
                            .xsmall()
                            .label(t("viewConversation"))
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(AutomationsEvent::Open(conversation)))),
                    )
                });
                v_flex()
                    .py_1()
                    .gap_0p5()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .text_xs()
                            .child(div().w_16().flex_none().text_color(colour).child(self.catalog.t(run.status.key())))
                            .child(div().flex_none().font_family(theme.mono_font_family.clone()).child(run.began.map(when).unwrap_or_default()))
                            .child(div().flex_1().min_w_0().text_color(muted).child(if run.by_hand { t("manual") } else { t("triggerSchedule") }))
                            .children(open),
                    )
                    .children(run.said.clone().map(|said| div().text_xs().text_color(muted).child(crate::conversation::clip(&said, 3))))
                    .into_any_element()
            })
            .collect();
        v_flex()
            .gap_3()
            .p_4()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(automation.name.clone()))
                    .when(!enabled, |line| line.child(div().text_xs().text_color(muted).child(t("statusDisabled")))),
            )
            .child(actions)
            .child(
                v_flex()
                    .gap_1()
                    .child(field(t("trigger"), schedule))
                    .children(next.map(|next| field(t("nextRun"), next)))
                    .child(field(t("agent"), self.agent_name(&automation.agent)))
                    .child(field(t("folder"), self.folder_name(automation.folder).unwrap_or_else(|| "—".into())))
                    .child(field(t("isolation"), if automation.own_worktree { t("isolationWorktree") } else { t("isolationShared") }))
                    .child(field(t("prompt"), crate::conversation::clip(&automation.prompt, 6))),
            )
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t("runHistory")))
            .when(runs.is_empty(), |detail| detail.child(div().text_xs().text_color(muted).child(t("noRuns"))))
            .children(runs)
            .into_any_element()
    }
}

impl Render for AutomationsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Automations.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let header = h_flex()
            .flex_none()
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("title")))
            .child(div().flex_1().text_xs().text_color(muted).child(t("headerSubtitle")))
            .child(
                div().id("automation-new").test_support().child(
                    Button::new("automation-new-button")
                        .small()
                        .label(t("new"))
                        .disabled(self.agents.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx))),
                ),
            )
            .child(Button::new("automation-refresh").ghost().small().label(t("refresh")).on_click(cx.listener(|this, _, _, cx| this.reload(cx))))
            .child(
                div().id("automations-close").test_support().child(
                    Button::new("automations-close-button").ghost().small().label(self.catalog.t("Folder.common.close")).on_click(cx.listener(|_, _, _, cx| cx.emit(AutomationsEvent::Closed))),
                ),
            );
        let rows: Vec<AnyElement> = self
            .listed
            .iter()
            .enumerate()
            .map(|(index, automation)| {
                let (id, chosen) = (automation.id, self.selected == Some(automation.id) && self.form.is_none());
                let dot = match (automation.enabled, automation.last_status) {
                    (false, _) => muted,
                    (true, Some(RunStatus::Failed)) => theme.danger,
                    (true, Some(RunStatus::Running)) => theme.info,
                    (true, _) => theme.success,
                };
                let schedule: SharedString = schedule_words(&read_schedule(automation.cron.as_deref()), &self.catalog).into();
                div()
                    .id(("automation-row", index))
                    .test_support()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(theme.accent))
                    .hover(|row| row.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_none().size_1p5().rounded_full().bg(dot))
                            .child(div().flex_1().min_w_0().truncate().text_sm().child(automation.name.clone()))
                            .when(automation.failures_unseen > 0, |row| row.child(div().flex_none().text_xs().text_color(theme.danger).child(automation.failures_unseen.to_string()))),
                    )
                    .child(div().pl_3().truncate().text_xs().text_color(muted).child(schedule))
                    .into_any_element()
            })
            .collect();
        let list = v_flex()
            .id("automations-list")
            .w(px(280.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.border)
            .when(self.loaded && rows.is_empty(), |list| {
                list.child(v_flex().p_3().gap_1().child(div().text_sm().child(t("empty"))).child(div().text_xs().text_color(muted).child(t("emptyHint"))))
            })
            .children(rows);
        let said = self.said.clone().map(|(failed, words)| div().px_4().pb_2().text_xs().text_color(if failed { cx.theme().danger } else { cx.theme().success }).child(words));
        let detail: AnyElement = match (&self.form, self.selected.and_then(|id| self.listed.iter().find(|automation| automation.id == id)).cloned()) {
            (Some(form), _) => self.render_form(form, cx),
            (None, Some(automation)) => self.render_detail(&automation, cx),
            (None, None) => div().p_4().text_sm().text_color(muted).child(t("selectHint")).into_any_element(),
        };
        v_flex().size_full().child(header).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .child(list)
                .child(v_flex().id("automation-detail").flex_1().min_w_0().h_full().overflow_y_scroll().child(detail).children(said)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{read_schedule, wanted, Missing, Schedule};

    #[test]
    fn a_cron_line_is_read_as_a_schedule_there_are_words_for() {
        assert_eq!(read_schedule(None), Schedule::Manual);
        assert_eq!(read_schedule(Some("  ")), Schedule::Manual);
        assert_eq!(read_schedule(Some("*/15 * * * *")), Schedule::EveryMinutes(15));
        assert_eq!(read_schedule(Some("0 * * * *")), Schedule::Hourly);
        assert_eq!(read_schedule(Some("0 9 * * *")), Schedule::Daily { hour: 9, minute: 0 });
        assert_eq!(read_schedule(Some("30 18 * * 1-5")), Schedule::Weekdays { hour: 18, minute: 30 });
        assert_eq!(read_schedule(Some("0 9 * * 1")), Schedule::Weekly { day: 1, hour: 9, minute: 0 });
        assert_eq!(read_schedule(Some("0 9 * * 7")), Schedule::Weekly { day: 0, hour: 9, minute: 0 }, "seven is Sunday too");
        assert_eq!(read_schedule(Some("5 4 1 * *")), Schedule::Monthly { day: 1, hour: 4, minute: 5 });
        // More than there are words for, or no cron line at all: shown as it is.
        for cron in ["15 * * * *", "0 9 * 1 *", "0 9,18 * * *", "0 9 1 * 1", "*/0 * * * *", "0 25 * * *", "every day", "0 9 * *"] {
            assert_eq!(read_schedule(Some(cron)), Schedule::Other(cron.to_string()), "{cron}");
        }
    }

    #[test]
    fn a_form_says_the_first_thing_it_is_missing() {
        assert_eq!(wanted(" ", "do it", "a", Some(1), None, false, true), Err(Missing::Name));
        assert_eq!(wanted("n", " ", "a", Some(1), None, false, true), Err(Missing::Prompt));
        assert_eq!(wanted("n", "do it", "a", None, None, false, true), Err(Missing::Folder));
        assert_eq!(wanted("n", "do it", "a", Some(1), Some(" "), false, true), Err(Missing::Cron));
        let by_hand = wanted(" n ", " do it ", "a", Some(1), None, true, false).unwrap();
        assert_eq!((by_hand.name.as_str(), by_hand.prompt.as_str(), by_hand.cron.as_deref(), by_hand.own_worktree, by_hand.enabled), ("n", "do it", None, true, false));
        assert_eq!(wanted("n", "do it", "a", Some(1), Some(" 0 9 * * * "), false, true).unwrap().cron.as_deref(), Some("0 9 * * *"));
    }
}
