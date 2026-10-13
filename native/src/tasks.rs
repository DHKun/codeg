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
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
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
            Status::Todo => &[Deed::Start, Deed::Edit, Deed::Delete],
            Status::Queued | Status::Preparing | Status::Running | Status::AwaitingInput => &[Deed::Cancel],
            Status::Review => &[Deed::Merge, Deed::Return, Deed::Complete, Deed::Cancel],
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
    /// Commit what it changed and merge it into the branch it started from.
    Merge,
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
/// is committed under, or what is still to be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asking {
    MergeMessage,
    Feedback,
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
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.tasks().await }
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
                        }
                        this.load_changed(cx);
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

    /// Show a task beside the board.
    pub fn select(&mut self, id: i32, cx: &mut Context<Self>) {
        if self.selected != Some(id) {
            self.selected = Some(id);
            self.changed.clear();
            self.shown = None;
            self.asking = None;
            self.removing = None;
            self.load_changed(cx);
        }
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
        self.title.update(cx, |state, cx| state.set_value(title, window, cx));
        self.prompt.update(cx, |state, cx| state.set_value(prompt, window, cx));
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
        let core = self.core.clone();
        self.said = None;
        cx.spawn(async move |this, cx| {
            let saved = core.in_order({
                let core = core.clone();
                async move { core.save_task(of, folder, title, prompt, agent).await }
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
            Deed::Edit => self.open_form(Some(id), window, cx),
            Deed::Delete => {
                self.removing = Some(id);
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
        let words = self.words.read(cx).value().trim().to_string();
        if words.is_empty() {
            return;
        }
        self.asking = None;
        match asking {
            Asking::MergeMessage => self.change(cx, move |core| async move { core.merge_task(id, words).await.map(drop) }),
            Asking::Feedback => self.change(cx, move |core| async move { core.return_task(id, words).await }),
        }
    }

    /// Delete the task that asked whether it was meant.
    pub fn remove(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.removing.take() {
            self.change(cx, move |core| async move { core.delete_task(id).await });
        }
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

    /// Beside the board: what the selected task is, what can be done with
    /// it, and what it changed.
    fn render_detail(&self, task: &Task, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Tasks.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let id = task.id;
        let field = |name: SharedString, value: SharedString| h_flex().gap_3().text_xs().child(div().w_20().flex_none().text_color(muted).child(name)).child(div().flex_1().min_w_0().child(value));
        let deeds = task.status.offers().iter().map(|deed| {
            let deed = *deed;
            div().id(deed.id()).test_support().child(
                Button::new(SharedString::from(format!("{}-button", deed.id())))
                    .small()
                    .when(matches!(deed, Deed::Start | Deed::Merge | Deed::Retry), |button| button.primary())
                    .when(!matches!(deed, Deed::Start | Deed::Merge | Deed::Retry), |button| button.ghost())
                    .label(self.catalog.t(deed.key()))
                    .on_click(cx.listener(move |this, _, window, cx| this.act(id, deed, window, cx))),
            )
        });
        let open = task.conversation.map(|conversation| {
            div().id("task-open").test_support().child(
                Button::new("task-open-button").ghost().small().label(t("actionViewSession")).on_click(cx.listener(move |_, _, _, cx| cx.emit(TasksEvent::Open(conversation)))),
            )
        });
        let asking = self.asking.map(|asking| {
            v_flex()
                .gap_1()
                .child(div().text_xs().text_color(muted).child(match asking {
                    Asking::MergeMessage => t("mergeMessage"),
                    Asking::Feedback => t("actionFollowUp"),
                }))
                .child(div().id("task-words").test_support().child(Textarea::new(&self.words)))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div().id("task-answer").test_support().child(
                                Button::new("task-answer-button")
                                    .primary()
                                    .xsmall()
                                    .label(match asking {
                                        Asking::MergeMessage => t("actionMerge"),
                                        Asking::Feedback => t("followUpSubmit"),
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.answer(cx))),
                            ),
                        )
                        .child(Button::new("task-asking-cancel").ghost().xsmall().label(t("cancel")).on_click(cx.listener(|this, _, _, cx| this.stop_asking(cx)))),
                )
        });
        let removing = (self.removing == Some(id)).then(|| {
            h_flex()
                .gap_2()
                .items_center()
                .child(div().text_xs().text_color(theme.danger).child(format!("{}？", t("actionDelete"))))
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
                    .child(field(t("promptLabel"), crate::conversation::clip(&task.prompt, 6))),
            )
            .children(task.error.clone().map(|error| div().text_xs().text_color(theme.danger).child(crate::conversation::clip(&error, 6))))
            .children(task.said.clone().map(|said| div().text_xs().child(crate::conversation::clip(&said, 8))))
            .when(!files.is_empty(), |detail| detail.child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t("listColChanges"))))
            .children(files)
            .children(diff)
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
        let said = self.said.clone().map(|(failed, words)| div().px_3().pb_2().text_xs().text_color(if failed { cx.theme().danger } else { cx.theme().success }).child(words));
        let detail: Option<AnyElement> = match (&self.form, self.selected.and_then(|id| self.task(id)).cloned()) {
            (Some(form), _) => Some(self.render_form(form, cx)),
            (None, Some(task)) => Some(self.render_detail(&task, cx)),
            (None, None) => None,
        };
        v_flex().size_full().child(header).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .child(h_flex().id("tasks-board").flex_1().min_w_0().h_full().items_start().overflow_y_scroll().children(columns))
                .children(detail.map(|detail| v_flex().id("task-detail").w(px(420.)).flex_none().h_full().overflow_y_scroll().child(detail).children(said))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{title_of, Column, Deed, Status};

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

        assert_eq!(Status::Todo.offers(), [Deed::Start, Deed::Edit, Deed::Delete]);
        assert_eq!(Status::Review.offers(), [Deed::Merge, Deed::Return, Deed::Complete, Deed::Cancel]);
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
