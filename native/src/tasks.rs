//! The board of tasks: things an agent is to do in a folder, each in a git
//! worktree of its own, whose result is looked over and then merged.
//!
//! The core keeps the tasks and runs them (its task engine, started with
//! the core): a task that is started waits its turn, gets its worktree and
//! its conversation, and when its agent's turn ends it is up for review.
//! From there it is merged into the branch it started from, handed back
//! with what is still to be done, or accepted as it is. This is the page
//! they are made, started and reviewed on.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::changes::{diff_row, parse_diff, DiffRow};
use crate::core::Core;
use crate::i18n::Catalog;

/// Where a task stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Todo,
    /// Started, and waiting for one of the folder's places to run in.
    Queued,
    /// Its worktree is being made and its agent started.
    Preparing,
    Running,
    /// Its agent waits for an answer: a question, or leave to do something.
    AwaitingInput,
    /// Its agent has finished; it is to be looked over.
    Review,
    Merging,
    Done,
    Failed,
    Canceled,
}

/// The four columns of the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Todo,
    InProgress,
    /// What waits for the user.
    Attention,
    Done,
}

impl Column {
    pub const ALL: [Column; 4] = [Column::Todo, Column::InProgress, Column::Attention, Column::Done];

    fn key(self) -> &'static str {
        match self {
            Column::Todo => "Tasks.colTodo",
            Column::InProgress => "Tasks.colInProgress",
            Column::Attention => "Tasks.colAttention",
            Column::Done => "Tasks.colDone",
        }
    }

    fn empty_key(self) -> &'static str {
        match self {
            Column::Todo => "Tasks.emptyColTodo",
            Column::InProgress => "Tasks.emptyColInProgress",
            Column::Attention => "Tasks.emptyColAttention",
            Column::Done => "Tasks.emptyColDone",
        }
    }
}

/// The catalog's name for how a task stands, from the core's name for it.
pub fn status_label(name: &str) -> Option<&'static str> {
    Status::parse(name).map(Status::key)
}

impl Status {
    pub const ALL: [Status; 10] =
        [Status::Todo, Status::Queued, Status::Preparing, Status::Running, Status::AwaitingInput, Status::Review, Status::Merging, Status::Done, Status::Failed, Status::Canceled];

    /// From the core's name for it.
    pub fn parse(name: &str) -> Option<Status> {
        Some(match name {
            "todo" => Status::Todo,
            "queued" => Status::Queued,
            "preparing" => Status::Preparing,
            "running" => Status::Running,
            "awaiting_input" => Status::AwaitingInput,
            "review" => Status::Review,
            "merging" => Status::Merging,
            "done" => Status::Done,
            "failed" => Status::Failed,
            "canceled" => Status::Canceled,
            _ => return None,
        })
    }

    fn key(self) -> &'static str {
        match self {
            Status::Todo => "Tasks.statusTodo",
            Status::Queued => "Tasks.statusQueued",
            Status::Preparing => "Tasks.statusPreparing",
            Status::Running => "Tasks.statusRunning",
            Status::AwaitingInput => "Tasks.statusAwaitingInput",
            Status::Review => "Tasks.statusReview",
            Status::Merging => "Tasks.statusMerging",
            Status::Done => "Tasks.statusDone",
            Status::Failed => "Tasks.statusFailed",
            Status::Canceled => "Tasks.statusCanceled",
        }
    }

    /// The column a task that stands so is in.
    pub fn column(self) -> Column {
        match self {
            Status::Todo => Column::Todo,
            Status::Queued | Status::Preparing | Status::Running | Status::Merging => Column::InProgress,
            Status::AwaitingInput | Status::Review | Status::Failed => Column::Attention,
            Status::Done | Status::Canceled => Column::Done,
        }
    }

    /// What can be done with a task that stands so, in the order offered.
    pub fn offers(self) -> &'static [Deed] {
        match self {
            Status::Todo => &[Deed::Start, Deed::Schedule, Deed::Edit, Deed::Delete],
            Status::Queued | Status::Preparing | Status::Running | Status::AwaitingInput => &[Deed::Cancel],
            Status::Review => &[Deed::Merge, Deed::Deliver, Deed::Return, Deed::Complete, Deed::Cancel],
            // A merge under way is the one thing that cannot be stopped.
            Status::Merging => &[],
            Status::Failed => &[Deed::Retry, Deed::Cancel],
            Status::Canceled => &[Deed::Requeue, Deed::Delete],
            Status::Done => &[Deed::Archive, Deed::Delete],
        }
    }
}

/// A thing that can be done with a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Start,
    Edit,
    Cancel,
    Retry,
    Requeue,
    /// Have it start by itself at a set time.
    Schedule,
    /// Commit what it changed and merge it into the branch it started from.
    Merge,
    /// Push what it did to the forge the item it was made of is on: as a
    /// pull request for an issue, back onto its branch for a pull request.
    Deliver,
    /// Bring it back onto the board from where it was put away.
    Unarchive,
    /// Hand it back to its agent, with what is still to be done.
    Return,
    /// Accept it without merging anything.
    Complete,
    Archive,
    Delete,
}

impl Deed {
    fn key(self) -> &'static str {
        match self {
            Deed::Start => "Tasks.actionStart",
            Deed::Edit => "Tasks.actionEdit",
            Deed::Cancel => "Tasks.actionCancel",
            Deed::Retry => "Tasks.actionRetry",
            Deed::Requeue => "Tasks.actionRequeue",
            Deed::Merge => "Tasks.actionMerge",
            Deed::Schedule => "Tasks.actionSchedule",
            Deed::Deliver => "Tasks.actionDeliverPr",
            Deed::Unarchive => "Tasks.actionUnarchive",
            Deed::Return => "Tasks.actionFollowUp",
            Deed::Complete => "Tasks.actionComplete",
            Deed::Archive => "Tasks.actionArchive",
            Deed::Delete => "Tasks.actionDelete",
        }
    }

    /// The name its button is found by.
    fn id(self) -> &'static str {
        match self {
            Deed::Start => "task-start",
            Deed::Edit => "task-edit",
            Deed::Cancel => "task-cancel",
            Deed::Retry => "task-retry",
            Deed::Requeue => "task-requeue",
            Deed::Merge => "task-merge",
            Deed::Schedule => "task-schedule",
            Deed::Deliver => "task-deliver",
            Deed::Unarchive => "task-unarchive",
            Deed::Return => "task-return",
            Deed::Complete => "task-complete",
            Deed::Archive => "task-archive",
            Deed::Delete => "task-delete",
        }
    }
}

/// A task, as the board shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: i32,
    pub folder: i32,
    pub title: String,
    /// What its agent is told.
    pub prompt: String,
    pub status: Status,
    /// The agent that does it, by the core's name for it.
    pub agent: Option<String>,
    /// The conversation it is done in, once it has been started.
    pub conversation: Option<i32>,
    /// What its agent said it came to.
    pub said: Option<String>,
    /// Why it failed, or what went wrong last.
    pub error: Option<String>,
    /// What it changed: `(files, lines added, lines removed)`.
    pub changed: Option<(i32, i32, i32)>,
    pub work_branch: Option<String>,
    pub base_branch: Option<String>,
    /// Its merge waits for another of the same folder to land.
    pub merge_waits: bool,
    /// The branch it is to start from, where one was named for it.
    pub wanted_base: Option<String>,
    /// The item of a forge it was made of, when it was made of one.
    pub source: Option<Source>,
    /// When it starts by itself, in milliseconds since 1970.
    pub scheduled: Option<i64>,
    /// When anything about it last changed.
    pub updated: i64,
    /// It was put away.
    pub archived: bool,
}

/// The item of a forge a task was made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// A pull request, and not an issue.
    pub change: bool,
    pub repo: String,
    pub number: i64,
    pub url: String,
    /// For a pull request: the branch the work goes back to.
    pub head: Option<String>,
    /// The pull request the task was delivered as, once it was.
    pub delivered: Option<String>,
    /// The forge says "merge request" for what the others call a pull request.
    pub gitlab: bool,
}

/// How tasks are run unless a task says otherwise, as the core keeps it.
pub type TaskSettings = codeg_lib::models::WorkTaskFolderSettings;

/// A title, a description and an agent kept under a name, to make tasks from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    pub id: i32,
    pub name: String,
    pub title: String,
    pub prompt: String,
    pub agent: Option<String>,
}

/// The stages a task's agent is told something at, each with words of
/// the user's own after the built-in ones: the core's name for the stage,
/// the catalog's for its label, and for what is typed and what it means.
pub const STAGES: [(&str, &str, &str, &str); 5] = [
    (codeg_lib::models::STAGE_PROMPT_ALL, "Tasks.settingsPromptStageAll", "Tasks.settingsPromptPlaceholderAll", "Tasks.settingsPromptHintAll"),
    ("work", "Tasks.statusRunning", "Tasks.settingsPromptPlaceholderWork", "Tasks.settingsPromptHintWork"),
    ("retry", "Tasks.actionRetry", "Tasks.settingsPromptPlaceholderRetry", "Tasks.settingsPromptHintRetry"),
    ("return", "Tasks.actionFollowUp", "Tasks.settingsPromptPlaceholderReturn", "Tasks.settingsPromptHintReturn"),
    ("merge", "Tasks.actionMerge", "Tasks.settingsPromptPlaceholderMerge", "Tasks.settingsPromptHintMerge"),
];

/// The form the settings of tasks are changed in.
#[derive(Debug, Clone)]
pub struct SettingsForm {
    /// For this folder, or with `None` for every folder.
    pub folder: Option<i32>,
    /// The folder has settings of its own, in place of those for every folder.
    pub own: bool,
    /// What is set. What the boxes hold is read from the boxes when it is stored.
    pub values: TaskSettings,
    /// Which stage's words are in the box: one of [`STAGES`].
    pub stage: &'static str,
}

/// A step in what became of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The core's name for what happened.
    pub kind: String,
    /// Who did it: the user, the engine, the agent.
    pub actor: String,
    pub at: i64,
    /// What it says beside its kind.
    pub note: Option<String>,
}

/// The catalog's name for a step of a task's record, where it has one:
/// `status_changed` is `Tasks.eventStatusChanged`.
pub fn step_label(kind: &str) -> String {
    let named: String = kind.split('_').map(|word| word.chars().take(1).flat_map(char::to_uppercase).chain(word.chars().skip(1)).collect::<String>()).collect();
    format!("Tasks.event{named}")
}

/// A moment typed as `2026-10-14 09:30`, on this machine's clock, in
/// milliseconds since 1970.
pub fn moment_of(typed: &str) -> Option<i64> {
    let typed = typed.trim().replace('T', " ");
    let at = chrono::NaiveDateTime::parse_from_str(&typed, "%Y-%m-%d %H:%M").ok()?;
    at.and_local_timezone(chrono::Local).earliest().map(|at| at.timestamp_millis())
}

/// A moment as it is typed and shown: to the minute, on this machine's clock.
pub fn moment(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at).map_or_else(String::new, |at| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
}

/// A title for a task made out of a piece of text: its first line that
/// says anything, without the marks Markdown heads a line with, and no
/// longer than a card's title should be.
pub fn title_of(text: &str) -> String {
    let line = text.lines().map(|line| line.trim().trim_start_matches(['#', '-', '*', '>', ' ']).trim()).find(|line| !line.is_empty()).unwrap_or_default();
    let mut title: String = line.chars().take(60).collect();
    if line.chars().count() > 60 {
        title.push('…');
    }
    title
}

pub enum TasksEvent {
    /// Show the conversation a task is done in.
    Open(i32),
    Closed,
}

impl EventEmitter<TasksEvent> for TasksView {}

/// The form a task is made or changed in.
struct Form {
    of: Option<i32>,
    folder: Option<i32>,
    agent: String,
}

/// What is asked for before a deed that needs words: the message a merge
/// is committed under, what is still to be done, the title a pull request
/// is opened under, or the time a task starts at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asking {
    MergeMessage,
    Feedback,
    Deliver,
    Schedule,
}

pub struct TasksView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    agents: Vec<(String, SharedString)>,
    folders: Vec<(i32, SharedString)>,
    listed: Vec<Task>,
    loaded: bool,
    selected: Option<i32>,
    /// The files the selected task changed: `(file, added, removed)`.
    changed: Vec<(String, i32, i32)>,
    /// The file of those whose changes are shown, and the changes.
    shown: Option<(String, Vec<DiffRow>)>,
    form: Option<Form>,
    title: Entity<InputState>,
    prompt: Entity<TextareaState>,
    /// The words a merge or a handing back is asked for, and which.
    asking: Option<Asking>,
    words: Entity<TextareaState>,
    /// The task that asks whether it is really to be deleted.
    removing: Option<i32>,
    /// What the last thing done came to: `(it failed, the words)`.
    said: Option<(bool, SharedString)>,
    /// What became of the selected task, step by step.
    steps: Vec<Step>,
    /// The time a task is to start at, as it is typed.
    when: Entity<InputState>,
    /// A pull request is opened as a draft, and the worktree goes once the work is delivered.
    deliver_draft: bool,
    deliver_delete: bool,
    /// Where the pull request is that the last delivery opened.
    delivered: Option<String>,
    /// The tasks are shown as a list, and not on the board.
    as_list: bool,
    /// A task's worktree goes with it when it is deleted.
    remove_worktree: bool,
    /// Only the tasks that stand so are listed.
    only: Option<Status>,
    /// Those put away are shown too.
    with_archived: bool,
    busy: bool,
    /// The branch a task is to start from, as it is typed.
    base: Entity<InputState>,
    /// The tasks kept to make others from.
    templates: Vec<Template>,
    /// The form the settings of tasks are changed in, while it is shown.
    settings: Option<SettingsForm>,
    worktree_root: Entity<InputState>,
    init_command: Entity<InputState>,
    preflight: Entity<InputState>,
    compact_command: Entity<InputState>,
    stage_words: Entity<TextareaState>,
    window: AnyWindowHandle,
}

impl TasksView {
    pub fn new(
        core: Arc<Core>,
        catalog: Rc<Catalog>,
        agents: Vec<(String, SharedString)>,
        folders: Vec<(i32, SharedString)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Tasks.titlePlaceholder")));
        let prompt = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 14));
        let words = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 8));
        let when = cx.new(|cx| InputState::new(window, cx).placeholder("2026-10-14 09:30"));
        let base = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Tasks.baseBranchDefault")));
        let worktree_root = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Tasks.settingsWorktreeRootPlaceholder")));
        let init_command = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Tasks.settingsInitCommandPlaceholder")));
        let preflight = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Tasks.settingsPreflightCustomPlaceholder")));
        let compact_command = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Tasks.settingsCompactCommandPlaceholder")));
        let stage_words = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10));
        let mut view = Self {
            core,
            catalog,
            agents,
            folders,
            listed: Vec::new(),
            loaded: false,
            selected: None,
            changed: Vec::new(),
            shown: None,
            form: None,
            title,
            prompt,
            asking: None,
            words,
            removing: None,
            said: None,
            steps: Vec::new(),
            when,
            deliver_draft: false,
            deliver_delete: false,
            delivered: None,
            as_list: false,
            remove_worktree: true,
            only: None,
            with_archived: false,
            busy: false,
            base,
            templates: Vec::new(),
            settings: None,
            worktree_root,
            init_command,
            preflight,
            compact_command,
            stage_words,
            window: window.window_handle(),
        };
        view.reload(cx);
        view
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn set_folders(&mut self, folders: Vec<(i32, SharedString)>, cx: &mut Context<Self>) {
        self.folders = folders;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn listed(&self) -> &[Task] {
        &self.listed
    }

    pub fn task(&self, id: i32) -> Option<&Task> {
        self.listed.iter().find(|task| task.id == id)
    }

    /// The tasks kept to make others from.
    pub fn templates(&self) -> &[Template] {
        &self.templates
    }

    /// The form the settings of tasks are changed in, while it is shown.
    pub fn settings(&self) -> Option<&SettingsForm> {
        self.settings.as_ref()
    }

    /// What became of the selected task, step by step, oldest first.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub fn is_list(&self) -> bool {
        self.as_list
    }

    pub fn shows_archived(&self) -> bool {
        self.with_archived
    }

    /// Where the pull request is that the last delivery opened.
    pub fn delivered(&self) -> Option<&str> {
        self.delivered.as_deref()
    }

    /// What can be done with a task, in the order offered: what fits how
    /// it stands, without what only a task made of a forge's item can
    /// have done; one put away can only be brought back or deleted.
    pub fn offered(&self, task: &Task) -> Vec<Deed> {
        match task.archived {
            true => vec![Deed::Unarchive, Deed::Delete],
            false => task.status.offers().iter().copied().filter(|deed| *deed != Deed::Deliver || task.source.as_ref().is_some_and(|source| source.delivered.is_none())).collect(),
        }
    }

    /// The tasks of the list view: those that stand as the filter says, the
    /// one that changed last first.
    pub fn rows(&self) -> Vec<&Task> {
        let mut rows: Vec<&Task> = self.listed.iter().filter(|task| self.only.is_none_or(|only| task.status == only)).collect();
        rows.sort_by_key(|task| std::cmp::Reverse(task.updated));
        rows
    }

    /// Show the tasks as a list, or on the board.
    pub fn set_list(&mut self, as_list: bool, cx: &mut Context<Self>) {
        self.as_list = as_list;
        cx.notify();
    }

    /// List only the tasks that stand so, or with `None` all of them.
    pub fn set_only(&mut self, only: Option<Status>, cx: &mut Context<Self>) {
        self.only = only;
        cx.notify();
    }

    /// Show the tasks that were put away as well, or not.
    pub fn toggle_archived(&mut self, cx: &mut Context<Self>) {
        self.with_archived = !self.with_archived;
        self.reload(cx);
    }

    pub fn selected(&self) -> Option<i32> {
        self.selected
    }

    /// The files the selected task changed: `(file, added, removed)`.
    pub fn changed(&self) -> &[(String, i32, i32)] {
        &self.changed
    }

    /// The file whose changes are shown, and how many lines of diff there are.
    pub fn shown(&self) -> Option<(&str, usize)> {
        self.shown.as_ref().map(|(file, rows)| (file.as_str(), rows.len()))
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(failed, words)| (*failed, words.to_string()))
    }

    /// The task the form is open on: `Some(None)` for a new one.
    pub fn form_of(&self) -> Option<Option<i32>> {
        self.form.as_ref().map(|form| form.of)
    }

    pub fn asking(&self) -> Option<Asking> {
        self.asking
    }

    pub fn asks_to_remove(&self) -> Option<i32> {
        self.removing
    }

    /// Read the board again, and what the selected task changed.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let (core, with_archived) = (self.core.clone(), self.with_archived);
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move {
                    match with_archived {
                        true => core.all_tasks().await,
                        false => core.tasks().await,
                    }
                }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(listed) => {
                        tracing::info!(
                            "[native] tasks={} review={}",
                            listed.len(),
                            listed.iter().filter(|task| task.status == Status::Review).count()
                        );
                        this.listed = listed;
                        this.loaded = true;
                        if !this.selected.is_some_and(|id| this.task(id).is_some()) {
                            this.selected = None;
                            this.changed.clear();
                            this.shown = None;
                            this.steps.clear();
                        }
                        this.load_changed(cx);
                        this.load_steps(cx);
                    }
                    Err(error) => this.said = Some((true, error.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What the selected task changed: asked of git through the core, for a
    /// task that has a worktree to ask in.
    fn load_changed(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self.selected.and_then(|id| self.task(id)) else { return };
        if !matches!(task.status, Status::Review | Status::AwaitingInput | Status::Running | Status::Failed) {
            self.changed.clear();
            self.shown = None;
            return;
        }
        let (id, core) = (task.id, self.core.clone());
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.task_changed(id).await }
            });
            let Ok(Ok(changed)) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.selected == Some(id) {
                    // The file shown may no longer be among them.
                    if !this.shown.as_ref().is_some_and(|(file, _)| changed.iter().any(|(name, ..)| name == file)) {
                        this.shown = None;
                    }
                    this.changed = changed;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What became of the selected task: its record, as the core keeps it.
    fn load_steps(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.task_steps(id).await }
            });
            let Ok(steps) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.selected == Some(id) && this.steps != steps {
                    this.steps = steps;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Show a task beside the board.
    pub fn select(&mut self, id: i32, cx: &mut Context<Self>) {
        if self.selected != Some(id) {
            self.selected = Some(id);
            self.changed.clear();
            self.shown = None;
            self.asking = None;
            self.removing = None;
            self.steps.clear();
            self.delivered = None;
            self.load_changed(cx);
            self.load_steps(cx);
        }
        self.settings = None;
        self.form = None;
        cx.notify();
    }

    /// Show what the selected task changed in one of its files.
    pub fn show_file(&mut self, file: String, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let (core, file) = (core.clone(), file.clone());
                async move { core.task_diff(id, file).await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.selected != Some(id) {
                    return;
                }
                match result {
                    Ok(diff) => this.shown = Some((file, parse_diff(&diff))),
                    Err(error) => this.said = Some((true, error.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the form: on a task that has not been started, to change it,
    /// or empty for a new one.
    pub fn open_form(&mut self, of: Option<i32>, window: &mut Window, cx: &mut Context<Self>) {
        let stored = of.and_then(|id| self.task(id)).cloned();
        let (title, prompt) = stored.as_ref().map(|task| (task.title.clone(), task.prompt.clone())).unwrap_or_default();
        let base = stored.as_ref().and_then(|task| task.wanted_base.clone()).unwrap_or_default();
        self.title.update(cx, |state, cx| state.set_value(title, window, cx));
        self.prompt.update(cx, |state, cx| state.set_value(prompt, window, cx));
        self.base.update(cx, |state, cx| state.set_value(base, window, cx));
        self.settings = None;
        self.load_templates(cx);
        let first = self.agents.first().map(|(agent, _)| agent.clone()).unwrap_or_default();
        self.form = Some(match &stored {
            Some(task) => Form { of: Some(task.id), folder: Some(task.folder), agent: task.agent.clone().unwrap_or(first) },
            None => Form {
                of: None,
                folder: match self.folders.as_slice() {
                    [(only, _)] => Some(*only),
                    _ => None,
                },
                agent: first,
            },
        });
        self.asking = None;
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    /// Open the form for a new task that starts with this title and
    /// description, in this folder when it is one a task can be made in.
    pub fn open_form_with(&mut self, title: String, prompt: String, folder: Option<i32>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_form(None, window, cx);
        self.title.update(cx, |state, cx| state.set_value(title, window, cx));
        self.prompt.update(cx, |state, cx| state.set_value(prompt, window, cx));
        if let (Some(form), Some(folder)) = (self.form.as_mut(), folder.filter(|folder| self.folders.iter().any(|(id, _)| id == folder))) {
            form.folder = Some(folder);
        }
        cx.notify();
    }

    /// What the form's boxes hold: `(title, description, folder)`.
    pub fn form_holds(&self, cx: &App) -> Option<(String, String, Option<i32>)> {
        let form = self.form.as_ref()?;
        Some((self.title.read(cx).value().to_string(), self.prompt.read(cx).value().to_string(), form.folder))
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
            // A task there is stays in its folder: its worktree would not follow.
            if form.of.is_none() {
                form.folder = Some(folder);
                cx.notify();
            }
        }
    }

    /// Store what the form holds. What is missing from it is said, and
    /// nothing is written.
    pub fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else { return };
        let (title, prompt) = (self.title.read(cx).value().trim().to_string(), self.prompt.read(cx).value().trim().to_string());
        let missing = if title.is_empty() {
            Some("Tasks.errorTitle")
        } else if prompt.is_empty() {
            Some("Tasks.errorPrompt")
        } else if form.folder.is_none() {
            Some("Tasks.errorFolder")
        } else {
            None
        };
        let (None, Some(folder)) = (missing, form.folder) else {
            self.said = missing.map(|key| (true, self.catalog.t(key).into()));
            cx.notify();
            return;
        };
        let (of, agent) = (form.of, Some(form.agent.clone()).filter(|agent| !agent.is_empty()));
        let base = Some(self.base.read(cx).value().trim().to_string()).filter(|base| !base.is_empty());
        let core = self.core.clone();
        self.said = None;
        cx.spawn(async move |this, cx| {
            let saved = core.in_order({
                let core = core.clone();
                async move { core.save_task(of, folder, title, prompt, agent, base).await }
            });
            let result = saved.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(id) => {
                        this.form = None;
                        this.selected = Some(id);
                    }
                    Err(error) => this.said = Some((true, error.into())),
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    // ---- templates ---------------------------------------------------------------

    fn load_templates(&mut self, cx: &mut Context<Self>) {
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.task_templates().await }
            });
            let Ok(templates) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.templates = templates;
                cx.notify();
            });
        })
        .detach();
    }

    /// Fill the form from a template: its title, its description, its agent where that is still offered.
    pub fn use_template(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(template) = self.templates.iter().find(|template| template.id == id).cloned() else { return };
        self.title.update(cx, |state, cx| state.set_value(template.title, window, cx));
        self.prompt.update(cx, |state, cx| state.set_value(template.prompt, window, cx));
        if let (Some(form), Some(agent)) = (self.form.as_mut(), template.agent.filter(|agent| self.agents.iter().any(|(known, _)| known == agent))) {
            form.agent = agent;
        }
        cx.notify();
    }

    /// Keep what the form holds as a template, under its title.
    pub fn keep_template(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else { return };
        let (title, prompt) = (self.title.read(cx).value().trim().to_string(), self.prompt.read(cx).value().trim().to_string());
        let missing = match (title.is_empty(), prompt.is_empty()) {
            (true, _) => Some("Tasks.errorTitle"),
            (_, true) => Some("Tasks.errorPrompt"),
            _ => None,
        };
        if let Some(missing) = missing {
            self.said = Some((true, self.catalog.t(missing).into()));
            cx.notify();
            return;
        }
        let (core, agent) = (self.core.clone(), Some(form.agent.clone()).filter(|agent| !agent.is_empty()));
        self.said = None;
        cx.spawn(async move |this, cx| {
            let kept = core.spawn({
                let core = core.clone();
                async move { core.save_task_template(title.clone(), title, prompt, agent).await }
            });
            let kept = kept.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = kept {
                    this.said = Some((true, error.into()));
                }
                this.load_templates(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn drop_template(&mut self, id: i32, cx: &mut Context<Self>) {
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let dropped = core.spawn({
                let core = core.clone();
                async move { core.delete_task_template(id).await }
            });
            let dropped = dropped.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = dropped {
                    this.said = Some((true, error.into()));
                }
                this.load_templates(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- the settings of tasks -------------------------------------------------------

    fn show_settings(&mut self, form: SettingsForm, window: &mut Window, cx: &mut Context<Self>) {
        let mut set = |input: &Entity<InputState>, value: &Option<String>| input.update(cx, |state, cx| state.set_value(value.clone().unwrap_or_default(), window, cx));
        set(&self.worktree_root, &form.values.worktree_root);
        set(&self.init_command, &form.values.init_command);
        set(&self.preflight, &form.values.preflight_command);
        set(&self.compact_command, &form.values.compact_command);
        let words = form.values.stage_prompts.get(form.stage).cloned().unwrap_or_default();
        self.stage_words.update(cx, |state, cx| state.set_value(words, window, cx));
        self.settings = Some(form);
        self.form = None;
        cx.notify();
    }

    /// Show the settings of tasks: those for every folder, or with a folder,
    /// its own where it has any (else those it follows). With `own`, a
    /// folder is given its own, or follows again, whatever is stored.
    pub fn open_settings(&mut self, folder: Option<i32>, own: Option<bool>, cx: &mut Context<Self>) {
        let (core, window) = (self.core.clone(), self.window);
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.task_settings(folder).await }
            });
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match read {
                    Ok((everywhere, stored)) => {
                        let has = own.unwrap_or(stored.is_some());
                        let values = stored.filter(|_| has).unwrap_or(everywhere);
                        this.said = None;
                        this.show_settings(SettingsForm { folder, own: has, values, stage: STAGES[0].0 }, window, cx);
                    }
                    Err(error) => {
                        this.said = Some((true, error.into()));
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        cx.notify();
    }

    /// Change one of the settings that is not typed.
    pub fn set_setting(&mut self, change: impl FnOnce(&mut TaskSettings), cx: &mut Context<Self>) {
        if let Some(form) = &mut self.settings {
            change(&mut form.values);
            form.values.max_concurrent = form.values.max_concurrent.clamp(0, 16);
            form.values.auto_compact_percent = form.values.auto_compact_percent.clamp(0, 95);
            cx.notify();
        }
    }

    /// Put another stage's words into the box: those that were in it are kept as they were left.
    pub fn show_stage(&mut self, stage: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.stage_words.read(cx).value().to_string();
        let Some(form) = self.settings.as_mut().filter(|form| form.stage != stage && STAGES.iter().any(|(known, ..)| *known == stage)) else { return };
        form.values.stage_prompts.insert(form.stage.to_string(), typed);
        form.stage = stage;
        let words = form.values.stage_prompts.get(stage).cloned().unwrap_or_default();
        self.stage_words.update(cx, |state, cx| state.set_value(words, window, cx));
        cx.notify();
    }

    /// Store what the form holds, for the scope it is for.
    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        let (Some(form), false) = (self.settings.clone(), self.busy) else { return };
        let typed = |input: &Entity<InputState>| Some(input.read(cx).value().trim().to_string()).filter(|typed| !typed.is_empty());
        let mut values = form.values;
        values.worktree_root = typed(&self.worktree_root);
        values.init_command = typed(&self.init_command);
        values.preflight_command = typed(&self.preflight);
        values.compact_command = typed(&self.compact_command);
        values.stage_prompts.insert(form.stage.to_string(), self.stage_words.read(cx).value().to_string());
        // A stage with no words has no entry.
        values.stage_prompts.retain(|_, words| !words.trim().is_empty());
        // A folder that follows the settings for every folder has none of its own.
        let settings = (form.folder.is_none() || form.own).then_some(values);
        let (core, folder) = (self.core.clone(), form.folder);
        self.busy = true;
        self.said = None;
        cx.spawn(async move |this, cx| {
            let stored = core.spawn({
                let core = core.clone();
                async move { core.set_task_settings(folder, settings).await }
            });
            let stored = stored.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match stored {
                    Ok(()) => this.settings = None,
                    Err(error) => this.said = Some((true, error.into())),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Do something to a task through the core and read the board again;
    /// what went wrong is said.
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

    /// Do `deed` with task `id`. One that needs words (a merge, a handing
    /// back) asks for them first; deleting asks whether it is meant.
    pub fn act(&mut self, id: i32, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        self.removing = None;
        match deed {
            Deed::Start => self.change(cx, move |core| async move { core.start_task(id).await }),
            Deed::Cancel => self.change(cx, move |core| async move { core.cancel_task(id).await }),
            Deed::Retry => self.change(cx, move |core| async move { core.retry_task(id).await }),
            Deed::Requeue => self.change(cx, move |core| async move { core.requeue_task(id).await }),
            Deed::Complete => self.change(cx, move |core| async move { core.complete_task(id).await }),
            Deed::Archive => self.change(cx, move |core| async move { core.archive_task(id).await }),
            Deed::Unarchive => self.change(cx, move |core| async move { core.unarchive_task(id).await }),
            Deed::Schedule => {
                // It starts out as the time it is set for, or an hour from now.
                let start = self.task(id).and_then(|task| task.scheduled).unwrap_or_else(|| chrono::Utc::now().timestamp_millis() + 3_600_000);
                self.when.update(cx, |state, cx| {
                    state.set_value(moment(start), window, cx);
                    state.focus(window, cx);
                });
                self.asking = Some(Asking::Schedule);
                cx.notify();
            }
            Deed::Deliver => {
                // A pull request for an issue is opened under a title: the task's, without the number it was given.
                let title = self.task(id).map(|task| task.title.split_once(" · ").filter(|(number, _)| number.starts_with('#')).map_or(task.title.as_str(), |(_, title)| title).to_string()).unwrap_or_default();
                self.words.update(cx, |state, cx| {
                    state.set_placeholder(self.catalog.t("Tasks.deliverPrTitleLabel"), window, cx);
                    state.set_value(title, window, cx);
                });
                (self.deliver_draft, self.deliver_delete, self.delivered) = (false, false, None);
                self.asking = Some(Asking::Deliver);
                cx.notify();
            }
            Deed::Edit => self.open_form(Some(id), window, cx),
            Deed::Delete => {
                self.removing = Some(id);
                self.remove_worktree = true;
                cx.notify();
            }
            Deed::Merge | Deed::Return => {
                let asking = if deed == Deed::Merge { Asking::MergeMessage } else { Asking::Feedback };
                // A merge is offered a message to start from; what is to be
                // done still is the user's to say.
                let (start, hint) = match (asking, self.task(id)) {
                    (Asking::MergeMessage, Some(task)) => (task.title.clone(), self.catalog.t("Tasks.mergeMessagePlaceholder")),
                    _ => (String::new(), self.catalog.t("Tasks.followUpPlaceholderRevise")),
                };
                self.words.update(cx, |state, cx| {
                    state.set_placeholder(hint, window, cx);
                    state.set_value(start, window, cx);
                    state.focus(window, cx);
                });
                self.asking = Some(asking);
                cx.notify();
            }
        }
    }

    /// Start the first task that is still to do, and show it. (For the
    /// smoke test, which has no mouse.)
    pub fn start_first(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.listed.iter().find(|task| task.status == Status::Todo).map(|task| task.id) else { return };
        self.select(id, cx);
        self.change(cx, move |core| async move { core.start_task(id).await });
    }

    /// Give up the words being asked for.
    pub fn stop_asking(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        cx.notify();
    }

    /// The words asked for are given: the merge or the handing back goes ahead.
    pub fn answer(&mut self, cx: &mut Context<Self>) {
        let (Some(asking), Some(id)) = (self.asking, self.selected) else { return };
        match asking {
            Asking::Deliver => return self.deliver(cx),
            Asking::Schedule => return self.schedule(Some(self.when.read(cx).value().to_string()), cx),
            _ => {}
        }
        let words = self.words.read(cx).value().trim().to_string();
        if words.is_empty() {
            return;
        }
        self.asking = None;
        match asking {
            Asking::MergeMessage => self.change(cx, move |core| async move { core.merge_task(id, words).await.map(drop) }),
            Asking::Feedback => self.change(cx, move |core| async move { core.return_task(id, words).await }),
            Asking::Deliver | Asking::Schedule => {}
        }
    }

    /// Have the selected task start at the time that was typed, or with
    /// `None` not by itself any more. A time that cannot be read is said to be one.
    pub fn schedule(&mut self, typed: Option<String>, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let at = match typed.as_deref().map(moment_of) {
            Some(None) => {
                self.said = Some((true, format!("{}: 2026-10-14 09:30", self.catalog.t("Tasks.scheduleTimeLabel")).into()));
                cx.notify();
                return;
            }
            Some(Some(at)) => Some(at),
            None => None,
        };
        self.asking = None;
        let (core, catalog) = (self.core.clone(), self.catalog.clone());
        cx.spawn(async move |this, cx| {
            let set = core.spawn({
                let core = core.clone();
                async move { core.schedule_task(id, at).await }
            });
            let set = set.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.said = Some(match (set, at) {
                    (Ok(()), Some(at)) => (false, catalog.tf("Tasks.toastScheduled", &[("time", moment(at).into())]).into()),
                    (Ok(()), None) => (false, catalog.t("Tasks.toastScheduleCleared").into()),
                    (Err(error), _) => (true, error.into()),
                });
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Set the time that is typed to one of the ready-made ones.
    pub fn schedule_in(&mut self, at: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.when.update(cx, |state, cx| state.set_value(moment(at), window, cx));
    }

    pub fn toggle_draft(&mut self, cx: &mut Context<Self>) {
        self.deliver_draft = !self.deliver_draft;
        cx.notify();
    }

    pub fn toggle_deliver_delete(&mut self, cx: &mut Context<Self>) {
        self.deliver_delete = !self.deliver_delete;
        cx.notify();
    }

    /// Deliver the selected task: push what it did, and for an issue open
    /// the pull request under the title in the box.
    pub fn deliver(&mut self, cx: &mut Context<Self>) {
        let (Some(id), false) = (self.selected, self.busy) else { return };
        let Some(source) = self.task(id).and_then(|task| task.source.clone()) else { return };
        let title = Some(self.words.read(cx).value().trim().to_string()).filter(|title| !title.is_empty() && !source.change);
        let (core, catalog, draft, delete) = (self.core.clone(), self.catalog.clone(), self.deliver_draft, self.deliver_delete);
        self.busy = true;
        self.said = None;
        cx.spawn(async move |this, cx| {
            let sent = core.spawn({
                let core = core.clone();
                async move { core.deliver_task(id, title, draft, delete).await }
            });
            let sent = sent.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match sent {
                    Ok(url) => {
                        tracing::info!("[native] task delivered");
                        let done = match (source.change, source.gitlab) {
                            (true, true) => "Tasks.deliverPrBackDoneMr",
                            (true, false) => "Tasks.deliverPrBackDone",
                            (false, true) => "Tasks.deliverPrDoneMr",
                            (false, false) => "Tasks.deliverPrDone",
                        };
                        this.asking = None;
                        this.said = Some((false, catalog.t(done).into()));
                        this.delivered = Some(url);
                    }
                    // The form stays: what the forge or git said is what has to be put right first.
                    Err(error) => this.said = Some((true, error.into())),
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether a task's worktree goes with it when it is deleted.
    pub fn removes_worktree(&self) -> bool {
        self.remove_worktree
    }

    pub fn toggle_remove_worktree(&mut self, cx: &mut Context<Self>) {
        self.remove_worktree = !self.remove_worktree;
        cx.notify();
    }

    /// Delete the task that asked whether it was meant. Where the core will
    /// not (its worktree holds work nobody committed), the question stays,
    /// so that the task can be deleted without its worktree.
    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.removing else { return };
        let (core, worktree) = (self.core.clone(), self.remove_worktree);
        self.said = None;
        cx.spawn(async move |this, cx| {
            let ran = core.in_order({
                let core = core.clone();
                async move { core.delete_task(id, worktree).await }
            });
            let result = ran.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.removing = None,
                    Err(error) => this.said = Some((true, error.into())),
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// What a card says under its state: the item it was made of, when it
    /// starts by itself, and that it was put away.
    fn card_notes(&self, task: &Task) -> Option<SharedString> {
        let mut notes = Vec::new();
        notes.extend(task.source.as_ref().map(|source| format!("{}#{}", source.repo, source.number)));
        notes.extend(task.scheduled.filter(|_| task.status == Status::Todo).map(|at| self.catalog.tf("Tasks.scheduleBadge", &[("time", moment(at).into())])));
        if task.archived {
            notes.push(self.catalog.t("Tasks.actionArchive"));
        }
        (!notes.is_empty()).then(|| notes.join(" · ").into())
    }

    fn agent_name(&self, agent: Option<&str>) -> SharedString {
        let Some(agent) = agent else { return "—".into() };
        self.agents.iter().find(|(known, _)| known == agent).map_or_else(|| agent.to_string().into(), |(_, name)| name.clone())
    }

    fn folder_name(&self, folder: i32) -> SharedString {
        self.folders.iter().find(|(id, _)| *id == folder).map_or_else(|| "—".into(), |(_, name)| name.clone())
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Tasks.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let choice = |id: SharedString, on: bool, name: SharedString| Button::new(id).xsmall().when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(name);
        let agents = self.agents.iter().map(|(agent, name)| {
            let to = agent.clone();
            choice(format!("task-agent-{agent}").into(), form.agent == *agent, name.clone()).on_click(cx.listener(move |this, _, _, cx| this.choose_agent(&to, cx)))
        });
        let folders = self.folders.iter().map(|(folder, name)| {
            let to = *folder;
            choice(format!("task-folder-{folder}").into(), form.folder == Some(*folder), name.clone())
                .disabled(form.of.is_some() && form.folder != Some(*folder))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_folder(to, cx)))
        });
        let templates = self.templates.iter().enumerate().map(|(index, template)| {
            let id = template.id;
            h_flex()
                .gap_0p5()
                .child(div().id(("task-template", index)).test_support().child(
                    Button::new(("task-template-button", index)).outline().xsmall().label(SharedString::from(template.name.clone())).on_click(cx.listener(move |this, _, window, cx| this.use_template(id, window, cx))),
                ))
                .child(div().id(("task-template-drop", index)).test_support().child(
                    Button::new(("task-template-drop-button", index)).ghost().xsmall().label("✕").tooltip(t("templateDelete")).on_click(cx.listener(move |this, _, _, cx| this.drop_template(id, cx))),
                ))
        });
        v_flex()
            .gap_2()
            .p_3()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(if form.of.is_some() { t("editorTitleEdit") } else { t("editorTitleNew") }))
            .child(label(t("titleLabel")))
            .child(div().id("task-title").test_support().child(Input::new(&self.title).small()))
            .child(label(t("promptLabel")))
            .child(div().id("task-prompt").test_support().child(Textarea::new(&self.prompt)))
            .child(label(self.catalog.t("Automations.agent").into()))
            .child(h_flex().gap_1().flex_wrap().children(agents))
            .child(label(self.catalog.t("Automations.folder").into()))
            .child(h_flex().gap_1().flex_wrap().children(folders))
            .child(label(t("baseBranch")))
            .child(div().id("task-base").test_support().child(Input::new(&self.base).small()))
            .child(div().text_xs().text_color(muted).child(t("baseBranchHint")))
            // Kept to make others from: pressed, one fills the form; what the form holds can be kept as another.
            .child(label(t("templates")))
            .when(self.templates.is_empty(), |form| form.child(div().text_xs().text_color(muted).child(t("templatesEmpty"))))
            .child(h_flex().gap_1().flex_wrap().children(templates))
            .child(h_flex().child(div().id("task-template-keep").test_support().child(
                Button::new("task-template-keep-button").ghost().xsmall().label(t("templateSaveCurrent")).on_click(cx.listener(|this, _, _, cx| this.keep_template(cx))),
            )))
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        div()
                            .id("task-save")
                            .test_support()
                            .child(Button::new("task-save-button").primary().small().label(t("save")).on_click(cx.listener(|this, _, _, cx| this.save_form(cx)))),
                    )
                    .child(Button::new("task-form-cancel").ghost().small().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| this.close_form(cx)))),
            )
            .into_any_element()
    }

    /// The form the settings of tasks are changed in: what is set scrolls,
    /// and storing it or leaving it stays in sight below.
    fn render_settings(&self, form: &SettingsForm, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Tasks.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let hint = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let chip = |id: SharedString, on: bool, name: SharedString| Button::new(id).xsmall().selected(on).when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(name);
        let tick = |id: &'static str, on: bool, words: SharedString| h_flex().id(id).test_support().gap_2().items_center().cursor_pointer().text_xs().child(div().flex_none().child(if on { "☑" } else { "☐" })).child(words);
        let values = &form.values;
        // Whose settings: every folder's, or one project's.
        let scopes = std::iter::once((None, t("settingsScopeGlobal"))).chain(self.folders.iter().map(|(folder, name)| (Some(*folder), name.clone()))).enumerate().map(|(index, (folder, name))| {
            div().id(("task-settings-scope", index)).test_support().child(
                chip(SharedString::from(format!("task-settings-scope-button-{index}")), form.folder == folder, name).on_click(cx.listener(move |this, _, _, cx| this.open_settings(folder, None, cx))),
            )
        });
        let folder = form.folder;
        let sources = folder.map(|_| {
            v_flex()
                .gap_1()
                .child(label(t("settingsSource")))
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().id("task-settings-source-global").test_support().child(
                            chip("task-settings-source-global-button".into(), !form.own, t("settingsSourceGlobal")).on_click(cx.listener(move |this, _, _, cx| this.open_settings(folder, Some(false), cx))),
                        ))
                        .child(div().id("task-settings-source-custom").test_support().child(
                            chip("task-settings-source-custom-button".into(), form.own, t("settingsSourceCustom")).on_click(cx.listener(move |this, _, _, cx| this.open_settings(folder, Some(true), cx))),
                        )),
                )
                .child(hint(t(if form.own { "settingsSourceCustomHint" } else { "settingsSourceGlobalFollow" })))
        });
        let fields = (form.folder.is_none() || form.own).then(|| {
            let agents = std::iter::once((None, SharedString::from("—"))).chain(self.agents.iter().map(|(agent, name)| (Some(agent.clone()), name.clone()))).enumerate().map(|(index, (agent, name))| {
                let on = values.default_agent_type == agent;
                div().id(("task-settings-agent", index)).test_support().child(
                    chip(SharedString::from(format!("task-settings-agent-button-{index}")), on, name).on_click(cx.listener(move |this, _, _, cx| {
                        let agent = agent.clone();
                        this.set_setting(move |values| values.default_agent_type = agent, cx);
                    })),
                )
            });
            let step = |id: &'static str, sign: &'static str| div().id(id).test_support().child(Button::new(SharedString::from(format!("{id}-button"))).outline().xsmall().label(sign));
            let squash = values.merge_strategy != "merge";
            let stage = STAGES.iter().find(|(stage, ..)| *stage == form.stage).unwrap_or(&STAGES[0]);
            let stages = STAGES.iter().enumerate().map(|(index, (stage, name, ..))| {
                let stage = *stage;
                // One that has words says so, whichever is in the box.
                let has = values.stage_prompts.get(stage).is_some_and(|words| !words.trim().is_empty()) && form.stage != stage;
                let name: SharedString = if has { format!("{} •", self.catalog.t(name)).into() } else { self.catalog.t(name).into() };
                div().id(("task-settings-stage", index)).test_support().child(
                    chip(SharedString::from(format!("task-settings-stage-button-{index}")), form.stage == stage, name).on_click(cx.listener(move |this, _, window, cx| this.show_stage(stage, window, cx))),
                )
            });
            v_flex()
                .gap_2()
                .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("settingsTabGeneral")))
                .child(label(t("settingsAgent")))
                .child(h_flex().gap_1().flex_wrap().children(agents))
                .child(tick("task-settings-auto-process", values.auto_process, t("settingsAutoProcess")).on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.auto_process = !values.auto_process, cx))))
                .child(hint(t("settingsAutoProcessHint")))
                .child(label(t("settingsMaxConcurrent")))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(step("task-settings-concurrent-less", "−").on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.max_concurrent -= 1, cx))))
                        .child(div().w_8().text_center().text_sm().child(values.max_concurrent.to_string()))
                        .child(step("task-settings-concurrent-more", "+").on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.max_concurrent += 1, cx))))
                        .child(hint(t("settingsMaxConcurrentHint"))),
                )
                .child(label(t("settingsAutoCompact")))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(step("task-settings-compact-less", "−").on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.auto_compact_percent -= 5, cx))))
                        .child(div().w_12().text_center().text_sm().child(format!("{}%", values.auto_compact_percent)))
                        .child(step("task-settings-compact-more", "+").on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.auto_compact_percent += 5, cx)))),
                )
                .child(hint(t("settingsAutoCompactHint")))
                .child(label(t("settingsCompactCommand")))
                .child(div().id("task-settings-compact-command").test_support().child(Input::new(&self.compact_command).small()))
                .child(hint(t("settingsCompactCommandHint")))
                .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("settingsTabMerge")))
                .child(label(t("settingsMergeStrategy")))
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().id("task-settings-squash").test_support().child(
                            chip("task-settings-squash-button".into(), squash, t("strategySquash")).on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.merge_strategy = "squash".into(), cx))),
                        ))
                        .child(div().id("task-settings-merge").test_support().child(
                            chip("task-settings-merge-button".into(), !squash, t("strategyMerge")).on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.merge_strategy = "merge".into(), cx))),
                        )),
                )
                .child(hint(t(if squash { "strategySquashHint" } else { "strategyMergeHint" })))
                .child(tick("task-settings-auto-merge", values.auto_merge, t("settingsAutoMerge")).on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.auto_merge = !values.auto_merge, cx))))
                .child(hint(t("settingsAutoMergeHint")))
                .child(tick("task-settings-delete-worktree", values.delete_worktree_default, t("settingsDeleteWorktree")).on_click(cx.listener(|this, _, _, cx| this.set_setting(|values| values.delete_worktree_default = !values.delete_worktree_default, cx))))
                .child(label(t("settingsPreflight")))
                .child(div().id("task-settings-preflight").test_support().child(Input::new(&self.preflight).small()))
                .child(hint(t("settingsPreflightHint")))
                .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("settingsTabWorktree")))
                .child(label(t("settingsWorktreeRoot")))
                .child(div().id("task-settings-root").test_support().child(Input::new(&self.worktree_root).small()))
                .child(hint(t("settingsWorktreeRootHint")))
                .child(label(t("settingsInitCommand")))
                .child(div().id("task-settings-init").test_support().child(Input::new(&self.init_command).small()))
                .child(hint(t("settingsInitCommandHint")))
                .child(div().pt_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("settingsTabPrompts")))
                .child(hint(t("settingsPromptsIntro")))
                .child(h_flex().gap_1().flex_wrap().children(stages))
                .child(div().id("task-settings-words").test_support().child(Textarea::new(&self.stage_words)))
                .child(hint(self.catalog.t(stage.3).into()))
        });
        let whose: SharedString = form.folder.map_or_else(|| t("settingsScopeGlobal"), |folder| self.folder_name(folder));
        let set = v_flex()
            .id("task-settings-fields")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .gap_2()
            .child(label(t("settingsScope")))
            .child(h_flex().gap_1().flex_wrap().children(scopes))
            .when(form.folder.is_none(), |set| set.child(hint(t("settingsScopeGlobalHint"))))
            .children(sources)
            .children(fields);
        v_flex()
            .id("task-settings")
            .test_support()
            .size_full()
            .p_3()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(t("settingsTitle")))
            .child(hint(self.catalog.tf("Tasks.settingsDescription", &[("folder", whose.to_string().into())]).into()))
            .child(set)
            .children(self.said.clone().map(|(failed, words)| div().flex_none().text_xs().text_color(if failed { theme.danger } else { theme.success }).child(words)))
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .child(div().id("task-settings-save").test_support().child(
                        Button::new("task-settings-save-button").primary().small().label(t("save")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save_settings(cx))),
                    ))
                    .child(div().id("task-settings-cancel").test_support().child(
                        Button::new("task-settings-cancel-button").ghost().small().label(t("cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.leave_settings(cx))),
                    )),
            )
            .into_any_element()
    }

    /// Beside the board: what the selected task is, what can be done with
    /// it, and what it changed.
    fn render_detail(&self, task: &Task, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Tasks.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let id = task.id;
        let field = |name: SharedString, value: SharedString| h_flex().gap_3().text_xs().child(div().w_20().flex_none().text_color(muted).child(name)).child(div().flex_1().min_w_0().child(value));
        // Delivering goes by another name for a pull request (the work goes back to it) and on GitLab.
        let deliver_label = match task.source.as_ref().map(|source| (source.change, source.gitlab)) {
            Some((true, true)) => "Tasks.deliverPrBackTitleMr",
            Some((true, false)) => "Tasks.deliverPrBackTitle",
            Some((false, true)) => "Tasks.actionDeliverPrMr",
            _ => "Tasks.actionDeliverPr",
        };
        let deeds = self.offered(task).into_iter().map(|deed| {
            div().id(deed.id()).test_support().child(
                Button::new(SharedString::from(format!("{}-button", deed.id())))
                    .small()
                    .when(matches!(deed, Deed::Start | Deed::Merge | Deed::Retry), |button| button.primary())
                    .when(!matches!(deed, Deed::Start | Deed::Merge | Deed::Retry), |button| button.ghost())
                    .label(self.catalog.t(if deed == Deed::Deliver { deliver_label } else { deed.key() }))
                    .on_click(cx.listener(move |this, _, window, cx| this.act(id, deed, window, cx))),
            )
        });
        let open = task.conversation.map(|conversation| {
            div().id("task-open").test_support().child(
                Button::new("task-open-button").ghost().small().label(t("actionViewSession")).on_click(cx.listener(move |_, _, _, cx| cx.emit(TasksEvent::Open(conversation)))),
            )
        });
        let tick = |id: &'static str, on: bool, words: SharedString| h_flex().id(id).test_support().gap_2().items_center().cursor_pointer().text_xs().child(div().flex_none().child(if on { "☑" } else { "☐" })).child(words);
        let asking = self.asking.map(|asking| {
            let source = task.source.as_ref();
            let (change, gitlab) = source.map_or((false, false), |source| (source.change, source.gitlab));
            // What is being asked, in a line.
            let about: SharedString = match asking {
                Asking::MergeMessage => t("mergeMessage"),
                Asking::Feedback => t("actionFollowUp"),
                Asking::Schedule => t("scheduleDescription"),
                Asking::Deliver => {
                    let (repo, base) = (source.map(|source| source.repo.clone()).unwrap_or_default(), task.base_branch.clone().unwrap_or_default());
                    match (change, gitlab) {
                        (false, false) => self.catalog.tf("Tasks.deliverPrDescription", &[("repo", repo.into()), ("base", base.into())]).into(),
                        (false, true) => self.catalog.tf("Tasks.deliverPrDescriptionMr", &[("repo", repo.into()), ("base", base.into())]).into(),
                        (true, gitlab) => {
                            let (number, branch) = (source.map_or(0, |source| source.number.max(0) as usize), source.and_then(|source| source.head.clone()).unwrap_or_default());
                            self.catalog.tf(if gitlab { "Tasks.deliverPrBackDescriptionMr" } else { "Tasks.deliverPrBackDescription" }, &[("repo", repo.into()), ("number", number.into()), ("branch", branch.into())]).into()
                        }
                    }
                }
            };
            let go: SharedString = match asking {
                Asking::MergeMessage => t("actionMerge"),
                Asking::Feedback => t("followUpSubmit"),
                Asking::Schedule => t("save"),
                Asking::Deliver if self.busy => t("deliverPrSubmitting"),
                Asking::Deliver if change => t("deliverPrBackSubmit"),
                Asking::Deliver => t("deliverPrSubmit"),
            };
            // What is typed: words, a title (an issue's pull request has one; work pushed back has none), or a time.
            let typed: Option<AnyElement> = match asking {
                Asking::Schedule => {
                    let now = chrono::Local::now();
                    let tomorrow = (now + chrono::Duration::days(1)).date_naive().and_hms_opt(9, 0, 0).and_then(|at| at.and_local_timezone(chrono::Local).earliest()).map_or(0, |at| at.timestamp_millis());
                    let ready = [("task-when-1h", "scheduleInAnHour", now.timestamp_millis() + 3_600_000), ("task-when-3h", "scheduleInThreeHours", now.timestamp_millis() + 3 * 3_600_000), ("task-when-tomorrow", "scheduleTomorrow", tomorrow)];
                    Some(
                        v_flex()
                            .gap_1()
                            .child(div().id("task-when").test_support().child(Input::new(&self.when).small()))
                            .child(h_flex().gap_1().children(ready.map(|(id, label, at)| {
                                div().id(id).test_support().child(Button::new(SharedString::from(format!("{id}-button"))).ghost().xsmall().label(t(label)).on_click(cx.listener(move |this, _, window, cx| this.schedule_in(at, window, cx))))
                            })))
                            .into_any_element(),
                    )
                }
                Asking::Deliver if change => None,
                _ => Some(div().id("task-words").test_support().child(Textarea::new(&self.words)).into_any_element()),
            };
            let ticks = (asking == Asking::Deliver).then(|| {
                v_flex()
                    .gap_1()
                    .when(!change, |ticks| ticks.child(tick("task-deliver-draft", self.deliver_draft, t("deliverPrDraft")).on_click(cx.listener(|this, _, _, cx| this.toggle_draft(cx)))))
                    .child(tick("task-deliver-delete", self.deliver_delete, t(if change { "deliverPrBackDeleteWorktree" } else { "deliverPrDeleteWorktree" })).on_click(cx.listener(|this, _, _, cx| this.toggle_deliver_delete(cx))))
            });
            v_flex()
                .gap_1()
                .child(div().text_xs().text_color(muted).child(about))
                .children(typed)
                .children(ticks)
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().id("task-answer").test_support().child(Button::new("task-answer-button").primary().xsmall().label(go).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.answer(cx)))))
                        .when(asking == Asking::Schedule && task.scheduled.is_some(), |row| {
                            row.child(div().id("task-when-clear").test_support().child(
                                Button::new("task-when-clear-button").ghost().xsmall().label(t("scheduleClear")).on_click(cx.listener(|this, _, _, cx| this.schedule(None, cx))),
                            ))
                        })
                        .child(Button::new("task-asking-cancel").ghost().xsmall().label(t("cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.stop_asking(cx)))),
                )
        });
        // Where it came from, where it went, and when it starts.
        let source = task.source.as_ref().map(|source| {
            let url = source.url.clone();
            h_flex()
                .gap_3()
                .items_center()
                .text_xs()
                .child(div().w_20().flex_none().text_color(muted).child(SharedString::from(if source.change { "PR" } else { "Issue" })))
                .child(div().min_w_0().truncate().font_family(theme.mono_font_family.clone()).child(SharedString::from(format!("{}#{}", source.repo, source.number))))
                .child(Button::new("task-source-open").ghost().xsmall().label(t("deliverPrOpen")).on_click(move |_, _, cx| cx.open_url(&url)))
        });
        let delivered = self.delivered.clone().or_else(|| task.source.as_ref().and_then(|source| source.delivered.clone())).map(|url| {
            let open = url.clone();
            h_flex()
                .id("task-delivered")
                .test_support()
                .gap_2()
                .items_center()
                .text_xs()
                .child(div().flex_1().min_w_0().truncate().text_color(theme.success).font_family(theme.mono_font_family.clone()).child(SharedString::from(url)))
                .child(Button::new("task-delivered-open").ghost().xsmall().label(t("deliverPrOpen")).on_click(move |_, _, cx| cx.open_url(&open)))
        });
        // What became of it, step by step.
        let steps = self.steps.iter().map(|step| {
            let key = step_label(&step.kind);
            let what: SharedString = if self.catalog.has(&key) { self.catalog.t(&key).into() } else { step.kind.clone().into() };
            // A step that names a state names it as the board does.
            let note = step.note.as_deref().map(|note| status_label(note).map_or_else(|| crate::conversation::clip(note, 2), |key| self.catalog.t(key).into()));
            h_flex()
                .gap_2()
                .text_xs()
                .child(div().flex_none().w_24().text_color(muted).child(SharedString::from(moment(step.at))))
                .child(div().flex_none().child(what))
                .children(note.map(|note| div().flex_1().min_w_0().truncate().text_color(muted).child(note)))
        });
        let removing = (self.removing == Some(id)).then(|| {
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(div().text_xs().text_color(theme.danger).child(self.catalog.tf("Tasks.deleteConfirmBody", &[("title", task.title.as_str().into())])))
                // One that has a worktree: whether that goes too.
                .when(task.work_branch.is_some(), |row| {
                    row.child(tick("task-delete-worktree", self.remove_worktree, t("deleteWithWorktree")).on_click(cx.listener(|this, _, _, cx| this.toggle_remove_worktree(cx))))
                })
                .child(
                    div()
                        .id("task-delete-confirm")
                        .test_support()
                        .child(Button::new("task-delete-confirm-button").danger().xsmall().label(t("actionDelete")).on_click(cx.listener(|this, _, _, cx| this.remove(cx)))),
                )
                .child(Button::new("task-delete-cancel").ghost().xsmall().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| {
                    this.removing = None;
                    cx.notify();
                })))
        });
        let files: Vec<AnyElement> = self
            .changed
            .iter()
            .enumerate()
            .map(|(index, (file, added, removed))| {
                let (to_show, chosen) = (file.clone(), self.shown.as_ref().is_some_and(|(shown, _)| shown == file));
                h_flex()
                    .id(("task-file", index))
                    .test_support()
                    .gap_2()
                    .px_1()
                    .text_xs()
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(theme.accent))
                    .hover(|row| row.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_file(to_show.clone(), cx)))
                    .child(div().flex_1().min_w_0().truncate().font_family(theme.mono_font_family.clone()).child(file.clone()))
                    .child(div().flex_none().text_color(theme.success).child(format!("+{added}")))
                    .child(div().flex_none().text_color(theme.danger).child(format!("−{removed}")))
                    .into_any_element()
            })
            .collect();
        let line_height = px(18.);
        let diff = self.shown.as_ref().map(|(_, rows)| {
            v_flex()
                .id("task-diff")
                .max_h(px(360.))
                .overflow_scroll()
                .border_1()
                .border_color(theme.border)
                .rounded_md()
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .children(rows.iter().map(|row| diff_row(row, line_height, theme)))
        });
        let branches: Option<SharedString> = match (&task.work_branch, &task.base_branch) {
            (Some(work), Some(base)) => Some(format!("{work} → {base}").into()),
            (Some(work), None) => Some(work.clone().into()),
            _ => None,
        };
        let status: SharedString = match task.merge_waits {
            true => format!("{} · {}", self.catalog.t(task.status.key()), t("badgeMergeQueued")).into(),
            false => self.catalog.t(task.status.key()).into(),
        };
        v_flex()
            .gap_3()
            .p_3()
            .child(div().text_base().font_weight(FontWeight::BOLD).child(task.title.clone()))
            .child(h_flex().gap_2().flex_wrap().children(deeds).children(open))
            .children(asking)
            .children(removing)
            .child(
                v_flex()
                    .gap_1()
                    .child(field(t("listColStatus"), status))
                    .child(field(self.catalog.t("Automations.agent").into(), self.agent_name(task.agent.as_deref())))
                    .child(field(self.catalog.t("Automations.folder").into(), self.folder_name(task.folder)))
                    .children(branches.map(|branches| field(t("baseBranch"), branches)))
                    .children(task.scheduled.map(|at| field(t("detailScheduled"), moment(at).into())))
                    .children(source)
                    .child(field(t("promptLabel"), crate::conversation::clip(&task.prompt, 6))),
            )
            .children(delivered)
            .children(task.error.clone().map(|error| div().text_xs().text_color(theme.danger).child(crate::conversation::clip(&error, 6))))
            .children(task.said.clone().map(|said| div().text_xs().child(crate::conversation::clip(&said, 8))))
            .when(!files.is_empty(), |detail| detail.child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t("listColChanges"))))
            .children(files)
            .children(diff)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t("detailTimeline")))
            .when(self.steps.is_empty(), |detail| detail.child(div().text_xs().text_color(muted).child(t("detailTimelineEmpty"))))
            .child(v_flex().id("task-steps").test_support().gap_1().children(steps))
            .into_any_element()
    }
}

impl Render for TasksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Tasks.{key}")).into() };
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
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(t("title")))
            .child(div().flex_1().truncate().text_xs().text_color(muted).child(t("emptyHint")))
            .child(
                div().id("task-new").test_support().child(
                    Button::new("task-new-button")
                        .small()
                        .label(t("new"))
                        .disabled(self.agents.is_empty() || self.folders.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx))),
                ),
            )
            .child(div().id("tasks-settings").test_support().child(
                Button::new("tasks-settings-button").ghost().small().label(t("settingsTitle")).on_click(cx.listener(|this, _, _, cx| this.open_settings(None, None, cx))),
            ))
            .child(div().id("tasks-view").test_support().child(
                Button::new("tasks-view-button").ghost().small().label(t(if self.as_list { "viewSwitchToBoard" } else { "viewSwitchToList" })).on_click(cx.listener(|this, _, _, cx| {
                    let as_list = !this.as_list;
                    this.set_list(as_list, cx);
                })),
            ))
            .child(div().id("tasks-archived").test_support().child(
                Button::new("tasks-archived-button")
                    .small()
                    .selected(self.with_archived)
                    .when(self.with_archived, |button| button.outline())
                    .when(!self.with_archived, |button| button.ghost())
                    .label(t("showArchived"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_archived(cx))),
            ))
            .child(Button::new("task-refresh").ghost().small().label(self.catalog.t("Automations.refresh")).on_click(cx.listener(|this, _, _, cx| this.reload(cx))))
            .child(
                div().id("tasks-close").test_support().child(
                    Button::new("tasks-close-button").ghost().small().label(self.catalog.t("Folder.common.close")).on_click(cx.listener(|_, _, _, cx| cx.emit(TasksEvent::Closed))),
                ),
            );
        let columns: Vec<AnyElement> = Column::ALL
            .into_iter()
            .map(|column| {
                let cards: Vec<AnyElement> = self
                    .listed
                    .iter()
                    .filter(|task| task.status.column() == column)
                    .map(|task| {
                        let (id, chosen) = (task.id, self.selected == Some(task.id) && self.form.is_none());
                        let colour = match task.status {
                            Status::Failed => theme.danger,
                            Status::AwaitingInput | Status::Review => theme.warning,
                            Status::Done => theme.success,
                            Status::Running | Status::Preparing | Status::Queued | Status::Merging => theme.info,
                            Status::Todo | Status::Canceled => muted,
                        };
                        let changed = task.changed.filter(|(files, ..)| *files > 0).map(|(files, added, removed)| {
                            let files: SharedString = self.catalog.tf("Tasks.filesChanged", &[("count", (files as usize).into())]).into();
                            h_flex()
                                .gap_2()
                                .text_xs()
                                .child(div().text_color(muted).child(files))
                                .child(div().text_color(theme.success).child(format!("+{added}")))
                                .child(div().text_color(theme.danger).child(format!("−{removed}")))
                        });
                        v_flex()
                            .id(("task-card", id as usize))
                            .test_support()
                            .p_2()
                            .gap_1()
                            .rounded_md()
                            .border_1()
                            .border_color(if chosen { theme.primary } else { theme.border })
                            .bg(theme.background)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
                            .child(div().text_sm().child(crate::conversation::clip(&task.title, 2)))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .text_xs()
                                    .child(div().flex_none().size_1p5().rounded_full().bg(colour))
                                    .child(div().flex_none().text_color(colour).child(self.catalog.t(task.status.key())))
                                    .child(div().flex_1().min_w_0().truncate().text_color(muted).child(self.folder_name(task.folder))),
                            )
                            .children(changed)
                            .children(self.card_notes(task).map(|notes| div().w_full().truncate().text_xs().text_color(muted).child(notes)))
                            .into_any_element()
                    })
                    .collect();
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .p_2()
                    .border_r_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.catalog.t(column.key()))
                            .child(div().text_color(muted).child(cards.len().to_string())),
                    )
                    .when(cards.is_empty(), |list| list.child(div().text_xs().text_color(muted).child(self.catalog.t(column.empty_key()))))
                    .children(cards)
                    .into_any_element()
            })
            .collect();
        // The same tasks as a list: the one that changed last first, narrowed to those that stand one way.
        let list = self.as_list.then(|| {
            let view = cx.entity().downgrade();
            let (all, only) = (t("statusFilterAll"), self.only);
            let names: Vec<(Status, SharedString)> = Status::ALL.into_iter().map(|status| (status, self.catalog.t(status.key()).into())).collect();
            let now: SharedString = only.map_or_else(|| all.clone(), |only| self.catalog.t(only.key()).into());
            let filter = Button::new("tasks-only-button").ghost().xsmall().label(format!("{}: {now}", self.catalog.t("Tasks.statusFilter"))).dropdown_menu(move |mut menu, _, _| {
                let whole = view.clone();
                menu = menu.item(PopupMenuItem::new(all.clone()).checked(only.is_none()).on_click(move |_, _, cx| {
                    let _ = whole.update(cx, |this, cx| this.set_only(None, cx));
                }));
                for (status, name) in &names {
                    let (view, status) = (view.clone(), *status);
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(only == Some(status)).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.set_only(Some(status), cx));
                    }));
                }
                menu
            });
            let rows = self.rows();
            let nothing = rows.is_empty();
            let lines = rows.into_iter().map(|task| {
                let (id, chosen) = (task.id, self.selected == Some(task.id) && self.form.is_none());
                let changed = task.changed.filter(|(files, ..)| *files > 0).map(|(_, added, removed)| format!("+{added} −{removed}")).unwrap_or_default();
                h_flex()
                    .id(("task-row", id as usize))
                    .test_support()
                    .w_full()
                    .gap_3()
                    .px_2()
                    .py_1()
                    .items_center()
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .when(chosen, |row| row.bg(theme.accent))
                    .hover(|row| row.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
                    .child(div().flex_none().w_20().child(self.catalog.t(task.status.key())))
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(SharedString::from(task.title.clone())))
                    .child(div().flex_none().w_32().truncate().text_color(muted).child(self.folder_name(task.folder)))
                    .child(div().flex_none().w_20().text_color(muted).child(changed))
                    .child(div().flex_none().w_32().text_color(muted).child(SharedString::from(moment(task.updated))))
            });
            let head = h_flex()
                .w_full()
                .gap_3()
                .px_2()
                .text_xs()
                .text_color(muted)
                .child(div().flex_none().w_20().child(t("listColStatus")))
                .child(div().flex_1().child(t("listColTask")))
                .child(div().flex_none().w_32().child(t("listColLocation")))
                .child(div().flex_none().w_20().child(t("listColChanges")))
                .child(div().flex_none().w_32().child(t("listColUpdated")));
            v_flex()
                .id("tasks-list")
                .test_support()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .p_2()
                .gap_1()
                .child(h_flex().child(filter))
                .child(head)
                .when(nothing, |list| list.child(div().px_2().text_xs().text_color(muted).child(t("listEmpty"))))
                .children(lines)
                .into_any_element()
        });
        let board = match list {
            Some(list) => list,
            None => h_flex().id("tasks-board").flex_1().min_w_0().h_full().items_start().overflow_y_scroll().children(columns).into_any_element(),
        };
        let said = self.said.clone().map(|(failed, words)| div().px_3().pb_2().text_xs().text_color(if failed { cx.theme().danger } else { cx.theme().success }).child(words));
        // The settings stand by themselves: they fill their side and keep their own buttons in sight.
        let settings = self.settings.clone().map(|form| self.render_settings(&form, cx));
        let detail: Option<AnyElement> = match (&self.form, self.selected.and_then(|id| self.task(id)).cloned()) {
            _ if settings.is_some() => None,
            (Some(form), _) => Some(self.render_form(form, cx)),
            (None, Some(task)) => Some(self.render_detail(&task, cx)),
            (None, None) => None,
        };
        v_flex().size_full().child(header).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .child(board)
                .children(settings.map(|settings| div().w(px(460.)).flex_none().h_full().child(settings)))
                .children(detail.map(|detail| v_flex().id("task-detail").w(px(420.)).flex_none().h_full().overflow_y_scroll().child(detail).children(said))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{moment, moment_of, step_label, title_of, Column, Deed, Status};

    #[test]
    fn a_time_is_typed_to_the_minute_and_a_step_is_named_by_the_catalog() {
        let at = moment_of("2031-03-04 05:06").expect("a time");
        assert_eq!(moment(at), "2031-03-04 05:06");
        assert_eq!(moment_of(" 2031-03-04T05:06 "), Some(at));
        for not_one in ["", "明天", "2031-03-04", "05:06", "2031-13-01 00:00", "2031-03-04 25:00"] {
            assert_eq!(moment_of(not_one), None, "{not_one}");
        }
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for kind in ["created", "status_changed", "agent_verdict", "merge_attempt", "user_action", "diff_stat", "forge_writeback"] {
            assert!(catalog.has(&step_label(kind)), "{kind}: {}", step_label(kind));
        }
        assert_eq!(step_label("status_changed"), "Tasks.eventStatusChanged");
        // One the catalog has no words for is shown by its own name: nothing is hidden.
        assert!(!catalog.has(&step_label("something_new")));
        assert_eq!(Status::ALL.len(), 10);
    }

    #[test]
    fn a_task_made_out_of_text_is_titled_by_its_first_line() {
        assert_eq!(title_of("## 修一下登录\n\n登录页在窄屏上溢出。"), "修一下登录");
        assert_eq!(title_of("\n\n- 先看日志\n- 再改"), "先看日志");
        assert_eq!(title_of("   "), "");
        let long = "很".repeat(80);
        let title = title_of(&long);
        assert_eq!(title.chars().count(), 61);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn a_task_is_in_the_column_of_who_has_to_move_next_and_offers_what_fits() {
        let all = ["todo", "queued", "preparing", "running", "awaiting_input", "review", "merging", "done", "failed", "canceled"];
        let columns: Vec<Column> = all.iter().map(|name| Status::parse(name).expect("a status the core has").column()).collect();
        use Column::*;
        assert_eq!(columns, [Todo, InProgress, InProgress, InProgress, Attention, Attention, InProgress, Done, Attention, Done]);
        assert_eq!(Status::parse("something new"), None);

        assert_eq!(Status::Todo.offers(), [Deed::Start, Deed::Schedule, Deed::Edit, Deed::Delete]);
        assert_eq!(Status::Review.offers(), [Deed::Merge, Deed::Deliver, Deed::Return, Deed::Complete, Deed::Cancel]);
        assert!(Status::Merging.offers().is_empty(), "a merge under way cannot be stopped");
        // What is running can be stopped and nothing else; nothing unfinished is merged.
        for status in [Status::Queued, Status::Preparing, Status::Running, Status::AwaitingInput] {
            assert_eq!(status.offers(), [Deed::Cancel]);
        }
        for status in [Status::Todo, Status::Running, Status::Failed, Status::Canceled, Status::Done] {
            assert!(!status.offers().contains(&Deed::Merge), "{status:?}");
        }
    }
}
