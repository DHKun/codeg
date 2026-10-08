//! The main window: the sidebar of folders and conversations, the page
//! beside it, and the status bar.
//!
//! The window opens before the core has booted and fills in when it has, so
//! the first frame does not wait for the database.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use codeg_lib::models::system::{AppLocale, LanguageMode, SystemLanguageSettings};
use codeg_lib::db::entities::folder::FolderKind;
use codeg_lib::models::{AgentType, DbConversationSummary};
use codeg_lib::web::event_bridge::WebEvent;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _, Sizable as _, Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::{ConversationEvent, ConversationView, Subject};
use crate::core::{Appearance, Core, ImportSummary, Sidebar};
use crate::i18n::{Catalog, Locale};
use crate::link::DevCommand;

const APP_ID: &str = "codeg-native";
const ROW_HEIGHT: f32 = 34.0;
/// Channels whose events mean the sidebar's data changed.
const SIDEBAR_CHANNELS: [&str; 5] = [
    "conversation://changed",
    "conversations://bulk-changed",
    "folder://changed",
    "folder-group://changed",
    RESYNC,
];
/// Stands in for events lost when the UI fell behind the core.
const RESYNC: &str = "native://resync";

/// What the command line asked of this launch.
#[derive(Clone, Default)]
pub struct Launch {
    pub data_dir: PathBuf,
    /// Import the agents' local sessions as soon as the core is up.
    pub import: bool,
    /// Quit after this many seconds (for the smoke tests).
    pub exit_after: Option<f32>,
    /// A conversation a `codeg://` link on the command line asked for.
    pub open: Option<i32>,
    /// Honour `codeg://dev/…` links (see `link.rs`). Off unless the process
    /// was started with `CODEG_NATIVE_DEV=1`.
    pub dev: bool,
}

enum Status {
    Booting,
    Ready,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Conversations,
    Settings,
}

/// One line of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Folder { folder: usize, conversations: usize },
    Conversation(usize),
}

pub struct Shell {
    launch: Launch,
    catalog: Rc<Catalog>,
    core: Option<Arc<Core>>,
    status: Status,
    page: Page,
    sidebar: Sidebar,
    rows: Vec<Row>,
    collapsed: HashSet<i32>,
    selected: Option<i32>,
    /// The open conversation's view.
    conversation: Option<Entity<ConversationView>>,
    /// Views that were switched away from in the middle of a turn. They
    /// keep their session until the turn is over, or they are opened again.
    background: Vec<Entity<ConversationView>>,
    /// What to show next. Making its view takes the window, which the
    /// callers that ask for a conversation do not all have.
    wanted: Option<Subject>,
    window: AnyWindowHandle,
    /// A conversation asked for before the sidebar had loaded.
    pending_open: Option<i32>,
    scroll: UniformListScrollHandle,
    language: SystemLanguageSettings,
    appearance: Appearance,
    notice: Option<SharedString>,
    importing: bool,
    loading: bool,
    reload_wanted: bool,
    first_frame_logged: bool,
    logged_geometry: Option<(Size<Pixels>, f32, bool)>,
    /// Where `run` finds the core after the window has closed.
    booted: Booted,
    _tasks: Vec<Task<()>>,
}

type Booted = Arc<std::sync::Mutex<Option<Arc<Core>>>>;

impl Shell {
    fn new(
        launch: Launch,
        runtime: tokio::runtime::Handle,
        booted: Booted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let data_dir = launch.data_dir.clone();
        let boot = cx.spawn_in(window, async move |this, cx| {
            let booted = match runtime.spawn(Core::boot(data_dir)).await {
                Ok(result) => result,
                Err(error) => Err(format!("the core's startup task failed: {error}")),
            };
            let _ = this.update_in(cx, |this, window, cx| this.core_booted(booted, window, cx));
        });
        // The system's light or dark setting, until the stored preference is known.
        Theme::sync_system_appearance(Some(window), cx);
        let appearance_watch = cx.observe_window_appearance(window, |this, window, cx| {
            if this.appearance == Appearance::System {
                Theme::sync_system_appearance(Some(window), cx);
            }
        });
        std::mem::forget(appearance_watch);

        let mut tasks = vec![boot];
        if let Some(seconds) = launch.exit_after {
            tasks.push(cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                cx.update(|cx| cx.quit());
            }));
        }
        let pending_open = launch.open;
        Self {
            launch,
            catalog: Rc::new(Catalog::load(Locale::from_environment())),
            core: None,
            status: Status::Booting,
            page: Page::Conversations,
            sidebar: Sidebar::default(),
            rows: Vec::new(),
            collapsed: HashSet::new(),
            selected: None,
            conversation: None,
            background: Vec::new(),
            wanted: None,
            window: window.window_handle(),
            pending_open,
            scroll: UniformListScrollHandle::new(),
            language: SystemLanguageSettings::default(),
            appearance: Appearance::System,
            notice: None,
            importing: false,
            loading: false,
            reload_wanted: false,
            first_frame_logged: false,
            logged_geometry: None,
            booted,
            _tasks: tasks,
        }
    }

    fn t(&self, key: &str) -> SharedString {
        self.catalog.t(key).into()
    }

    // ---- the core ---------------------------------------------------------

    fn core_booted(&mut self, booted: Result<Arc<Core>, String>, window: &mut Window, cx: &mut Context<Self>) {
        let core = match booted {
            Ok(core) => core,
            Err(error) => {
                tracing::error!("[native] the core did not start: {error}");
                self.status = Status::Failed(error);
                cx.notify();
                return;
            }
        };
        tracing::info!("[native] core ready after {:.0} ms", ms_since_process_start());
        self.status = Status::Ready;
        self.start_event_pump(&core, cx);

        // The stored preferences, then the data.
        let settings = core.clone();
        let load = cx.spawn_in(window, async move |this, cx| {
            let task = settings.spawn({
                let core = settings.clone();
                async move { (core.language_settings().await, core.appearance().await) }
            });
            if let Ok((language, appearance)) = task.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.apply_language(language, window, cx);
                    this.apply_appearance(appearance, window, cx);
                });
            }
        });
        self._tasks.push(load);
        if let Ok(mut booted) = self.booted.lock() {
            *booted = Some(core.clone());
        }
        self.core = Some(core);
        self.reload_sidebar(cx);
        if self.launch.import {
            self.import(cx);
        }
        cx.notify();
    }

    /// Core events arrive on a tokio task and in bursts; they are handed to
    /// the UI in batches so a burst costs one update.
    fn start_event_pump(&mut self, core: &Arc<Core>, cx: &mut Context<Self>) {
        let Some(mut events) = core.take_events() else { return };
        let (forward, incoming) = smol::channel::unbounded::<WebEvent>();
        core.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let event = match events.recv().await {
                    Ok(event) => event,
                    Err(RecvError::Lagged(_)) => WebEvent {
                        channel: RESYNC.to_string(),
                        payload: Arc::new(serde_json::Value::Null),
                    },
                    Err(RecvError::Closed) => break,
                };
                if forward.send(event).await.is_err() {
                    break;
                }
            }
        });
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(first) = incoming.recv().await {
                let mut batch = vec![first];
                while let Ok(event) = incoming.try_recv() {
                    batch.push(event);
                }
                if this.update(cx, |this, cx| this.on_events(&batch, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
        });
        self._tasks.push(pump);
    }

    fn on_events(&mut self, events: &[WebEvent], cx: &mut Context<Self>) {
        if events.iter().any(|event| SIDEBAR_CHANNELS.contains(&event.channel.as_str())) {
            self.reload_sidebar(cx);
        }
        if let Some(progress) = events.iter().rev().find(|event| event.channel == "import-scan://progress") {
            let (done, total) = (progress.payload["done"].as_u64(), progress.payload["total"].as_u64());
            if let (true, Some(done), Some(total)) = (self.importing, done, total) {
                self.notice = Some(format!("{} {done}/{total}", self.catalog.t("ImportSessions.scanningTitle")).into());
                cx.notify();
            }
        }
    }

    fn reload_sidebar(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        if self.loading {
            // One load at a time; remember that the data moved under it.
            self.reload_wanted = true;
            return;
        }
        self.loading = true;
        let task = cx.spawn(async move |this, cx| {
            let loaded = core.spawn({
                let core = core.clone();
                async move { core.sidebar().await }
            });
            let result = match loaded.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(sidebar) => this.set_sidebar(sidebar, cx),
                    Err(error) => tracing::error!("[native] loading the sidebar failed: {error}"),
                }
                if std::mem::take(&mut this.reload_wanted) {
                    this.reload_sidebar(cx);
                }
                cx.notify();
            });
        });
        self._tasks.push(task);
    }

    /// Show conversation `id`. Before the list has loaded the request is
    /// kept and honoured when it does.
    pub fn open_conversation(&mut self, id: i32, cx: &mut Context<Self>) {
        let summary = self.sidebar.conversations.iter().find(|conversation| conversation.id == id).cloned();
        let (Some(summary), true) = (summary, self.core.is_some()) else {
            self.pending_open = Some(id);
            return;
        };
        self.pending_open = None;
        self.selected = Some(id);
        self.page = Page::Conversations;
        if self.conversation.as_ref().is_some_and(|view| view.read(cx).conversation_id() == Some(id)) {
            cx.notify();
            return;
        }
        // Where the conversation ran: its own record of that, or its folder.
        let folder = self.sidebar.folders.iter().find(|folder| folder.id == summary.folder_id);
        let working_dir = summary.origin_cwd.clone().or_else(|| folder.map(|folder| folder.path.clone()));
        self.wanted = Some(Subject {
            conversation_id: Some(id),
            folder_id: summary.folder_id,
            working_dir,
            agent: summary.agent_type,
            external_id: summary.external_id,
            title: summary.title,
            branch: summary.git_branch,
        });
        self.show_soon(cx);
    }

    /// Start a conversation in `folder` that exists once its first prompt
    /// is sent. `agent` defaults to the folder's own, then to Claude Code.
    pub fn new_conversation(&mut self, folder: i32, agent: Option<AgentType>, cx: &mut Context<Self>) {
        let Some(detail) = self.sidebar.folders.iter().find(|detail| detail.id == folder) else { return };
        self.selected = None;
        self.page = Page::Conversations;
        self.wanted = Some(Subject {
            conversation_id: None,
            folder_id: folder,
            working_dir: Some(detail.path.clone()),
            agent: agent.or(detail.default_agent_type).unwrap_or(AgentType::ClaudeCode),
            external_id: None,
            title: None,
            branch: detail.git_branch.clone(),
        });
        self.show_soon(cx);
    }

    /// Make the wanted conversation's view as soon as this update is over.
    ///
    /// Not left to the next frame: a window that is covered by another gets
    /// no frames, and a new conversation has a session to open whether or
    /// not anyone can see it yet.
    fn show_soon(&mut self, cx: &mut Context<Self>) {
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.show_wanted(window, cx));
            });
        })
        .detach();
        cx.notify();
    }

    /// Put the wanted conversation on screen. The view it replaces is closed
    /// with its session, unless a turn is running in it: then it carries on
    /// out of sight.
    fn show_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(subject), Some(core)) = (self.wanted.take(), self.core.clone()) else { return };
        if let Some(leaving) = self.conversation.take() {
            if leaving.read(cx).is_busy() {
                self.background.push(leaving);
            }
        }
        let running = subject
            .conversation_id
            .and_then(|id| self.background.iter().position(|view| view.read(cx).conversation_id() == Some(id)));
        if let Some(at) = running {
            self.conversation = Some(self.background.remove(at));
            return;
        }
        let choices = if subject.conversation_id.is_none() { core.agents() } else { Vec::new() };
        let catalog = self.catalog.clone();
        let view = cx.new(|cx| ConversationView::new(core, subject, catalog, choices, window, cx));
        cx.subscribe(&view, Self::on_conversation_event).detach();
        self.conversation = Some(view);
    }

    fn on_conversation_event(
        &mut self,
        view: Entity<ConversationView>,
        event: &ConversationEvent,
        cx: &mut Context<Self>,
    ) {
        let visible = self.conversation.as_ref() == Some(&view);
        match event {
            ConversationEvent::Linked(id) if visible => {
                self.selected = Some(*id);
                cx.notify();
            }
            ConversationEvent::Linked(_) => {}
            // Out of sight and done: nothing keeps its session open now.
            ConversationEvent::Settled => self.background.retain(|kept| kept != &view),
        }
    }

    /// What a smoke test asked for, done the way the buttons do it.
    pub fn run_dev_command(&mut self, command: DevCommand, cx: &mut Context<Self>) {
        if !self.launch.dev {
            tracing::warn!("[native] ignored a codeg://dev link: not started with CODEG_NATIVE_DEV=1");
            return;
        }
        tracing::info!("[native] dev command {}", match &command {
            DevCommand::New { .. } => "new",
            DevCommand::Send(_) => "send",
            DevCommand::Permit(_) => "permit",
            DevCommand::Stop => "stop",
            DevCommand::Install => "install",
            DevCommand::Connect => "connect",
            DevCommand::Select { .. } => "select",
            DevCommand::Attach(_) => "attach",
            DevCommand::Bench { .. } => "bench",
        });
        match command {
            DevCommand::New { folder, agent } => {
                let agent = agent.as_deref().and_then(AgentType::from_wire);
                self.new_conversation(folder, agent, cx);
            }
            DevCommand::Send(text) => self.with_conversation(cx, |view, cx| {
                view.submit(text, cx);
            }),
            DevCommand::Permit(wanted) => self.with_conversation(cx, |view, cx| {
                if let Some(option) = view.permission_option(&wanted) {
                    view.answer_permission(option, cx);
                }
            }),
            DevCommand::Stop => self.with_conversation(cx, |view, cx| view.stop(cx)),
            DevCommand::Install => self.with_conversation(cx, |view, cx| view.accept_install(cx)),
            DevCommand::Connect => self.with_conversation(cx, |view, cx| view.connect_now(cx)),
            DevCommand::Attach(path) => self.with_conversation(cx, |view, cx| view.attach_files(vec![path], cx)),
            DevCommand::Bench { messages, seconds } => {
                self.with_conversation(cx, |view, cx| view.bench(messages, seconds, cx))
            }
            DevCommand::Select { id, value } => self.with_conversation(cx, |view, cx| {
                let selector = view.selector_for(id, value);
                view.choose(selector, cx);
            }),
        }
    }

    fn with_conversation(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut ConversationView, &mut Context<ConversationView>),
    ) {
        if let Some(view) = &self.conversation {
            view.update(cx, act);
        }
    }

    fn set_sidebar(&mut self, sidebar: Sidebar, cx: &mut Context<Self>) {
        self.sidebar = sidebar;
        self.rebuild_rows();
        if let Some(id) = self.pending_open {
            self.open_conversation(id, cx);
        }
        // A conversation started here gets its title once its row exists.
        if let Some(view) = &self.conversation {
            let id = view.read(cx).conversation_id();
            if let Some(row) = self.sidebar.conversations.iter().find(|row| Some(row.id) == id) {
                let title = row.title.clone();
                view.update(cx, |view, cx| view.set_title(title, cx));
            }
        }
        tracing::info!(
            "[native] sidebar folders={} conversations={} rows={}",
            self.sidebar.folders.len(),
            self.sidebar.conversations.len(),
            self.rows.len()
        );
    }

    fn rebuild_rows(&mut self) {
        self.rows = flatten(&self.sidebar, &self.collapsed);
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        if self.importing {
            return;
        }
        self.importing = true;
        self.notice = Some(self.t("ImportSessions.scanningTitle"));
        let task = cx.spawn(async move |this, cx| {
            let imported = core.spawn({
                let core = core.clone();
                async move { core.import_local_sessions().await }
            });
            let result = match imported.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                this.importing = false;
                this.notice = Some(this.describe_import(&result));
                tracing::info!("[native] import {result:?}");
                this.reload_sidebar(cx);
                cx.notify();
            });
        });
        self._tasks.push(task);
        cx.notify();
    }

    fn describe_import(&self, result: &Result<ImportSummary, String>) -> SharedString {
        match result {
            Ok(summary) if summary.imported == 0 => self
                .catalog
                .tf("Folder.sidebar.toasts.noNewSessionsFound", &[("skipped", summary.skipped.into())])
                .into(),
            Ok(summary) => format!(
                "{}：{} {}，{} {}",
                self.catalog.t("ImportSessions.doneTitle"),
                self.catalog.t("ImportSessions.doneImported"),
                summary.imported,
                self.catalog.t("ImportSessions.doneCreatedFolders"),
                summary.new_folders,
            )
            .into(),
            Err(error) => self
                .catalog
                .tf("Folder.sidebar.toasts.importFailed", &[("message", error.as_str().into())])
                .into(),
        }
    }

    // ---- preferences ------------------------------------------------------

    fn apply_language(&mut self, settings: SystemLanguageSettings, window: &mut Window, cx: &mut Context<Self>) {
        let locale = match settings.mode {
            LanguageMode::System => Locale::from_environment(),
            LanguageMode::Manual => locale_of(settings.language),
        };
        self.language = settings;
        if locale != self.catalog.locale() {
            self.catalog = Rc::new(Catalog::load(locale));
            for view in self.conversation.iter().chain(&self.background) {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, window, cx));
            }
        }
        cx.notify();
    }

    fn choose_language(&mut self, settings: SystemLanguageSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_language(settings.clone(), window, cx);
        if let Some(core) = self.core.clone() {
            let stored = core.spawn({
                let core = core.clone();
                async move { core.set_language_settings(settings).await }
            });
            self._tasks.push(cx.background_spawn(async move {
                if let Ok(Err(error)) = stored.await {
                    tracing::error!("[native] saving the language failed: {error}");
                }
            }));
        }
    }

    fn apply_appearance(&mut self, appearance: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        self.appearance = appearance;
        match appearance {
            Appearance::System => Theme::sync_system_appearance(Some(window), cx),
            Appearance::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            Appearance::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        cx.notify();
    }

    fn choose_appearance(&mut self, appearance: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_appearance(appearance, window, cx);
        if let Some(core) = self.core.clone() {
            let stored = core.spawn({
                let core = core.clone();
                async move { core.set_appearance(appearance).await }
            });
            self._tasks.push(cx.background_spawn(async move {
                if let Ok(Err(error)) = stored.await {
                    tracing::error!("[native] saving the appearance failed: {error}");
                }
            }));
        }
    }

    // ---- rendering --------------------------------------------------------

    fn on_frame(&mut self, window: &mut Window) {
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            tracing::info!("[native] first frame after {:.0} ms", ms_since_process_start());
        }
        let now = (window.viewport_size(), window.scale_factor(), window.is_maximized());
        if self.logged_geometry != Some(now) {
            self.logged_geometry = Some(now);
            tracing::info!(
                "[native] viewport={}x{} scale={} maximized={}",
                f32::from(now.0.width),
                f32::from(now.0.height),
                now.1,
                now.2
            );
        }
    }

    fn render_rows(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        range
            .filter_map(|index| {
                let row = *self.rows.get(index)?;
                Some(match row {
                    Row::Folder { folder, conversations } => self.folder_row(index, folder, conversations, cx),
                    Row::Conversation(conversation) => self.conversation_row(index, conversation, cx),
                })
            })
            .collect()
    }

    fn folder_row(&self, index: usize, folder: usize, conversations: usize, cx: &mut Context<Self>) -> AnyElement {
        let detail = &self.sidebar.folders[folder];
        let id = detail.id;
        let name: SharedString = detail.alias.clone().unwrap_or_else(|| detail.name.clone()).into();
        let collapsed = self.collapsed.contains(&id);
        let toggle = h_flex()
            .id(("folder", index))
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed.remove(&id) {
                    this.collapsed.insert(id);
                }
                this.rebuild_rows();
                cx.notify();
            }))
            .child(div().w_3().text_xs().text_color(cx.theme().muted_foreground).child(if collapsed { "▸" } else { "▾" }))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name));
        h_flex()
            .h(px(ROW_HEIGHT))
            .w_full()
            .pl_3()
            .pr_1()
            .gap_2()
            .items_center()
            .hover(|style| style.bg(cx.theme().accent))
            .child(toggle)
            .child(div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(conversations.to_string()))
            .child(
                div().id(SharedString::from(format!("new-conversation-{id}"))).test_support().flex_none().child(
                    Button::new(("new-conversation", index))
                        .ghost()
                        .xsmall()
                        .label("+")
                        .tooltip(self.t("Folder.sidebar.newConversation"))
                        .on_click(cx.listener(move |this, _, _, cx| this.new_conversation(id, None, cx))),
                ),
            )
            .into_any_element()
    }

    fn conversation_row(&self, index: usize, conversation: usize, cx: &mut Context<Self>) -> AnyElement {
        let summary = &self.sidebar.conversations[conversation];
        let id = summary.id;
        let selected = self.selected == Some(id);
        let dot = match summary.status.as_str() {
            "in_progress" => cx.theme().primary,
            "pending_review" => cx.theme().warning,
            _ => cx.theme().border,
        };
        h_flex()
            .id(("conversation", index))
            .h(px(ROW_HEIGHT))
            .w_full()
            .pl_7()
            .pr_3()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .when(selected, |row| row.bg(cx.theme().accent))
            .hover(|style| style.bg(cx.theme().accent))
            .on_click(cx.listener(move |this, _, _, cx| this.open_conversation(id, cx)))
            .child(div().flex_none().size_2().rounded_full().bg(dot))
            .child(div().flex_1().min_w_0().truncate().text_sm().child(self.title_of(summary)))
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(short_time(summary.updated_at)),
            )
            .into_any_element()
    }

    fn title_of(&self, summary: &DbConversationSummary) -> SharedString {
        match summary.title.as_deref().map(str::trim).filter(|title| !title.is_empty()) {
            Some(title) => title.to_string().into(),
            None => self.t("ImportSessions.untitled"),
        }
    }

    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let header = h_flex()
            .flex_none()
            .h_10()
            .px_3()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(self.t("Folder.sidebar.title")))
            .child(
                Button::new("import")
                    .ghost()
                    .small()
                    .label(self.t(if self.importing { "Folder.sidebar.importing" } else { "Folder.sidebar.importLocalSessions" }))
                    .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
            );
        let body = if self.rows.is_empty() {
            let hint = match self.status {
                Status::Booting => self.t("SystemSettings.loading"),
                _ => self.t("Folder.sidebar.noConversationsFound"),
            };
            div()
                .flex_1()
                .p_4()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(hint)
                .into_any_element()
        } else {
            uniform_list("sidebar-rows", self.rows.len(), cx.processor(Self::render_rows))
                .track_scroll(&self.scroll)
                .flex_1()
                .into_any_element()
        };
        let footer = h_flex().flex_none().p_2().border_t_1().border_color(cx.theme().border).child(
            Button::new("settings")
                .ghost()
                .small()
                .selected(self.page == Page::Settings)
                .label(self.t("SettingsShell.title"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.page = if this.page == Page::Settings { Page::Conversations } else { Page::Settings };
                    cx.notify();
                })),
        );
        v_flex().size_full().bg(cx.theme().sidebar).child(header).child(body).child(footer)
    }

    fn render_conversation(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.conversation {
            Some(view) => view.clone().into_any_element(),
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child("Codeg"))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.catalog.tf(
                            "Folder.sidebar.conversationCountUnit",
                            &[("count", self.sidebar.conversations.len().into())],
                        )),
                )
                .into_any_element(),
        }
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let section = |title: SharedString| div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title);

        let appearance = [
            (Appearance::System, "AppearanceSettings.system"),
            (Appearance::Light, "AppearanceSettings.light"),
            (Appearance::Dark, "AppearanceSettings.dark"),
        ]
        .map(|(mode, key)| {
            Button::new(key)
                .small()
                .label(self.t(key))
                .when(self.appearance == mode, |button| button.primary())
                .on_click(cx.listener(move |this, _, window, cx| this.choose_appearance(mode, window, cx)))
        });

        let follow_system = Button::new("language-system")
            .small()
            .label(self.t("Language.followSystem"))
            .when(self.language.mode == LanguageMode::System, |button| button.primary())
            .on_click(cx.listener(|this, _, window, cx| {
                let language = this.language.language;
                this.choose_language(SystemLanguageSettings { mode: LanguageMode::System, language }, window, cx);
            }));
        let languages = Locale::ALL.map(|locale| {
            let chosen = self.language.mode == LanguageMode::Manual && locale_of(self.language.language) == locale;
            Button::new(locale.name_key())
                .small()
                .label(self.t(locale.name_key()))
                .when(chosen, |button| button.primary())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.choose_language(
                        SystemLanguageSettings { mode: LanguageMode::Manual, language: app_locale(locale) },
                        window,
                        cx,
                    );
                }))
        });

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(self.t("SettingsShell.title")))
            .child(section(self.t("AppearanceSettings.themeMode")))
            .child(h_flex().gap_2().children(appearance))
            .child(section(self.t("SystemSettings.languageTitle")))
            .child(h_flex().gap_2().flex_wrap().child(follow_system).children(languages))
            .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state: SharedString = match &self.status {
            Status::Booting => self.t("SystemSettings.loading"),
            Status::Failed(error) => error.clone().into(),
            Status::Ready => self
                .catalog
                .tf("Folder.sidebar.conversationCountUnit", &[("count", self.sidebar.conversations.len().into())])
                .into(),
        };
        h_flex()
            .flex_none()
            .h_7()
            .px_3()
            .gap_4()
            .items_center()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(state)
            .children(self.notice.clone())
            .child(div().flex_1())
            .child(self.t(self.catalog.locale().name_key()))
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.on_frame(window);
        self.show_wanted(window, cx);
        let page = match self.page {
            Page::Conversations => self.render_conversation(cx),
            Page::Settings => self.render_settings(cx),
        };
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("main-split")
                        .child(
                            resizable_panel()
                                .size(px(300.))
                                .size_range(px(200.)..px(520.))
                                .child(self.render_sidebar(cx)),
                        )
                        .child(div().size_full().overflow_hidden().child(page).into_any_element()),
                ),
            )
            .child(self.render_status_bar(cx))
    }
}

/// Flatten folders and their conversations into the sidebar's rows: folders
/// by most recently opened, conversations by most recently updated,
/// collapsed folders reduced to their header. A folder with nothing in it
/// still has its header: that is where its first conversation is started.
/// Chat folders are bookkeeping of the chat channels, not places to work in.
fn flatten(sidebar: &Sidebar, collapsed: &HashSet<i32>) -> Vec<Row> {
    let mut by_folder: HashMap<i32, Vec<usize>> = HashMap::new();
    for (index, conversation) in sidebar.conversations.iter().enumerate() {
        by_folder.entry(conversation.folder_id).or_default().push(index);
    }
    let mut folders: Vec<usize> = (0..sidebar.folders.len()).collect();
    folders.sort_by_key(|index| std::cmp::Reverse(sidebar.folders[*index].last_opened_at));

    let mut rows = Vec::new();
    for folder in folders {
        let id = sidebar.folders[folder].id;
        let mut conversations = by_folder.remove(&id).unwrap_or_default();
        if conversations.is_empty() && sidebar.folders[folder].kind == FolderKind::Chat {
            continue;
        }
        conversations.sort_by_key(|index| std::cmp::Reverse(sidebar.conversations[*index].updated_at));
        rows.push(Row::Folder { folder, conversations: conversations.len() });
        if !collapsed.contains(&id) {
            rows.extend(conversations.into_iter().map(Row::Conversation));
        }
    }
    rows
}

fn locale_of(locale: AppLocale) -> Locale {
    match locale {
        AppLocale::En => Locale::En,
        AppLocale::ZhCn => Locale::ZhCn,
        AppLocale::ZhTw => Locale::ZhTw,
        AppLocale::Ja => Locale::Ja,
        AppLocale::Ko => Locale::Ko,
        AppLocale::Es => Locale::Es,
        AppLocale::De => Locale::De,
        AppLocale::Fr => Locale::Fr,
        AppLocale::Pt => Locale::Pt,
        AppLocale::Ar => Locale::Ar,
    }
}

fn app_locale(locale: Locale) -> AppLocale {
    match locale {
        Locale::En => AppLocale::En,
        Locale::ZhCn => AppLocale::ZhCn,
        Locale::ZhTw => AppLocale::ZhTw,
        Locale::Ja => AppLocale::Ja,
        Locale::Ko => AppLocale::Ko,
        Locale::Es => AppLocale::Es,
        Locale::De => AppLocale::De,
        Locale::Fr => AppLocale::Fr,
        Locale::Pt => AppLocale::Pt,
        Locale::Ar => AppLocale::Ar,
    }
}

/// Today as a time, anything older as a date.
fn short_time(at: chrono::DateTime<chrono::Utc>) -> String {
    let local = at.with_timezone(&chrono::Local);
    if local.date_naive() == chrono::Local::now().date_naive() {
        local.format("%H:%M").to_string()
    } else {
        local.format("%m-%d").to_string()
    }
}

/// Milliseconds since the kernel started this process.
pub fn ms_since_process_start() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let start_ticks: f64 = stat
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(19))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0);
    let uptime: f64 = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| text.split_whitespace().next().and_then(|value| value.parse().ok()))
        .unwrap_or(0.0);
    (uptime - start_ticks / 100.0) * 1000.0
}

/// Make colour emoji work (assets/fonts/README.md has the whole story).
///
/// The order matters. Asking gpui for the system's "Noto Color Emoji" by name
/// makes it drop that face from its font database, because the face has no
/// glyph for the letter "m"; the bundled font, registered afterwards under
/// the same name, is then the one the text shaper's emoji fallback finds.
/// This must happen before any text is laid out.
fn install_emoji_font(cx: &mut App) {
    let _ = cx.text_system().resolve_font(&font("Noto Color Emoji"));
    let emoji: &'static [u8] = include_bytes!("../assets/fonts/CodegEmoji.ttf");
    if let Err(error) = cx.text_system().add_fonts(vec![Cow::Borrowed(emoji)]) {
        tracing::warn!("[native] the bundled emoji font did not load: {error}");
    }
}

/// Open the main window and run until it closes. `later_launches` carries
/// the command lines of launches that were handed to this instance. Returns
/// the core, if it came up, so the caller can close what it still holds.
pub fn run(
    launch: Launch,
    runtime: tokio::runtime::Handle,
    later_launches: smol::channel::Receiver<Vec<String>>,
) -> Option<Arc<Core>> {
    let booted = Booted::default();
    let slot = booted.clone();
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        install_emoji_font(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(800.)), cx))),
            titlebar: Some(TitlebarOptions { title: Some("Codeg".into()), ..Default::default() }),
            app_id: Some(APP_ID.into()),
            window_min_size: Some(size(px(720.), px(480.))),
            ..Default::default()
        };
        let (window, shell) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Shell::new(launch, runtime, slot, window, cx))
        })
        .expect("open the main window");
        cx.activate(true);
        // One window: closing it ends the application.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // A second launch brings this window forward, and opens the
        // conversation its `codeg://` link names, if it carries one.
        cx.spawn(async move |cx| {
            while let Ok(args) = later_launches.recv().await {
                tracing::info!("[native] a later launch handed over {} argument(s)", args.len());
                let open = crate::link::conversation_in_args(&args);
                let commands = crate::link::dev_commands_in_args(&args);
                cx.update(|cx| {
                    let _ = window.update(cx, |_, window, _| window.activate_window());
                    shell.update(cx, |shell, cx| {
                        if let Some(id) = open {
                            shell.open_conversation(id, cx);
                        }
                        for command in commands {
                            shell.run_dev_command(command, cx);
                        }
                    });
                });
            }
        })
        .detach();
    });
    let core = booted.lock().ok()?.take();
    core
}

#[cfg(test)]
mod tests {
    use super::{flatten, Row};
    use crate::core::Core;
    use codeg_lib::db::service::{conversation_service, folder_service};
    use codeg_lib::models::AgentType;
    use std::collections::HashSet;

    /// Built through the core itself, so the fixture is whatever the real
    /// tables and queries produce.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_sidebar_lists_folders_with_their_conversations_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::boot(dir.path().join("data")).await.expect("the core boots");
        let conn = &core.state.db.conn;

        let mut folder_ids = Vec::new();
        for name in ["older", "empty", "newer"] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(&path).unwrap();
            folder_ids.push(folder_service::add_folder(conn, path.to_str().unwrap()).await.unwrap().id);
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        let (older, newer) = (folder_ids[0], folder_ids[2]);
        let mut titles = Vec::new();
        for (folder, title) in [(older, "a"), (newer, "b"), (newer, "c")] {
            let row = conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None)
                .await
                .unwrap();
            titles.push((row.id, title));
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }

        let sidebar = core.sidebar().await.expect("the sidebar loads");
        assert_eq!(sidebar.folders.len(), 3);
        assert_eq!(sidebar.conversations.len(), 3);
        let title_at = |row: &Row| match row {
            Row::Conversation(index) => sidebar.conversations[*index].title.clone().unwrap(),
            Row::Folder { folder, conversations } => format!("[{}:{conversations}]", sidebar.folders[*folder].name),
        };

        // The most recently opened folder first, its newest conversation
        // first; the folder with nothing in it keeps its header, which is
        // where a first conversation is started from.
        let rows = flatten(&sidebar, &HashSet::new());
        let shown: Vec<String> = rows.iter().map(title_at).collect();
        assert_eq!(shown, ["[newer:2]", "c", "b", "[empty:0]", "[older:1]", "a"]);

        // A collapsed folder keeps its header and its count.
        let rows = flatten(&sidebar, &HashSet::from([newer]));
        let shown: Vec<String> = rows.iter().map(title_at).collect();
        assert_eq!(shown, ["[newer:2]", "[empty:0]", "[older:1]", "a"]);
    }
}
