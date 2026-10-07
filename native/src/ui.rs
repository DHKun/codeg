//! The main window: the sidebar of folders and conversations, the page
//! beside it, and the status bar.
//!
//! The window opens before the core has booted and fills in when it has, so
//! the first frame does not wait for the database.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use codeg_lib::models::system::{AppLocale, LanguageMode, SystemLanguageSettings};
use codeg_lib::models::DbConversationSummary;
use codeg_lib::web::event_bridge::WebEvent;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Selectable as _, Sizable as _, Theme, ThemeMode};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::{Appearance, Core, ImportSummary, Sidebar};
use crate::i18n::{Catalog, Locale};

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
    catalog: Catalog,
    core: Option<Arc<Core>>,
    status: Status,
    page: Page,
    sidebar: Sidebar,
    rows: Vec<Row>,
    collapsed: HashSet<i32>,
    selected: Option<i32>,
    scroll: UniformListScrollHandle,
    language: SystemLanguageSettings,
    appearance: Appearance,
    notice: Option<SharedString>,
    importing: bool,
    loading: bool,
    reload_wanted: bool,
    first_frame_logged: bool,
    logged_geometry: Option<(Size<Pixels>, f32, bool)>,
    _tasks: Vec<Task<()>>,
}

impl Shell {
    fn new(launch: Launch, runtime: tokio::runtime::Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        Self {
            launch,
            catalog: Catalog::load(Locale::from_environment()),
            core: None,
            status: Status::Booting,
            page: Page::Conversations,
            sidebar: Sidebar::default(),
            rows: Vec::new(),
            collapsed: HashSet::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            language: SystemLanguageSettings::default(),
            appearance: Appearance::System,
            notice: None,
            importing: false,
            loading: false,
            reload_wanted: false,
            first_frame_logged: false,
            logged_geometry: None,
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
                    this.apply_language(language, cx);
                    this.apply_appearance(appearance, window, cx);
                });
            }
        });
        self._tasks.push(load);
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
                    Ok(sidebar) => this.set_sidebar(sidebar),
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

    fn set_sidebar(&mut self, sidebar: Sidebar) {
        self.sidebar = sidebar;
        self.rebuild_rows();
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

    fn apply_language(&mut self, settings: SystemLanguageSettings, cx: &mut Context<Self>) {
        let locale = match settings.mode {
            LanguageMode::System => Locale::from_environment(),
            LanguageMode::Manual => locale_of(settings.language),
        };
        self.language = settings;
        if locale != self.catalog.locale() {
            self.catalog = Catalog::load(locale);
        }
        cx.notify();
    }

    fn choose_language(&mut self, settings: SystemLanguageSettings, cx: &mut Context<Self>) {
        self.apply_language(settings.clone(), cx);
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
        h_flex()
            .id(("folder", index))
            .h(px(ROW_HEIGHT))
            .w_full()
            .px_3()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .hover(|style| style.bg(cx.theme().accent))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed.remove(&id) {
                    this.collapsed.insert(id);
                }
                this.rebuild_rows();
                cx.notify();
            }))
            .child(div().w_3().text_xs().text_color(cx.theme().muted_foreground).child(if collapsed { "▸" } else { "▾" }))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
            .child(div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(conversations.to_string()))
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selected = Some(id);
                this.page = Page::Conversations;
                cx.notify();
            }))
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
        let selected = self.selected.and_then(|id| self.sidebar.conversations.iter().find(|c| c.id == id));
        let Some(summary) = selected else {
            return v_flex()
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
                .into_any_element();
        };
        let line = |label: &str, value: String| {
            h_flex()
                .gap_3()
                .child(div().w_24().flex_none().text_color(cx.theme().muted_foreground).child(label.to_string()))
                .child(div().flex_1().min_w_0().child(value))
        };
        v_flex()
            .size_full()
            .p_6()
            .gap_3()
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(self.title_of(summary)))
            .child(
                v_flex()
                    .gap_1()
                    .text_sm()
                    .child(line("Agent", summary.agent_type.to_string()))
                    .children(summary.model.clone().map(|model| line("Model", model)))
                    .children(summary.git_branch.clone().map(|branch| line("Branch", branch)))
                    .child(line(
                        "",
                        self.catalog.tf("ImportSessions.messageCount", &[("count", summary.message_count.into())]),
                    ))
                    .child(line("", summary.updated_at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())),
            )
            .into_any_element()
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
            .on_click(cx.listener(|this, _, _, cx| {
                let language = this.language.language;
                this.choose_language(SystemLanguageSettings { mode: LanguageMode::System, language }, cx);
            }));
        let languages = Locale::ALL.map(|locale| {
            let chosen = self.language.mode == LanguageMode::Manual && locale_of(self.language.language) == locale;
            Button::new(locale.name_key())
                .small()
                .label(self.t(locale.name_key()))
                .when(chosen, |button| button.primary())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.choose_language(
                        SystemLanguageSettings { mode: LanguageMode::Manual, language: app_locale(locale) },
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
/// by most recently opened, conversations by most recently updated, folders
/// with nothing in them left out, collapsed folders reduced to their header.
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
        let Some(mut conversations) = by_folder.remove(&id) else { continue };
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

/// Open the main window and run until it closes. `on_launch` receives the
/// command lines of later launches that were handed to this instance.
pub fn run(launch: Launch, runtime: tokio::runtime::Handle, later_launches: smol::channel::Receiver<Vec<String>>) {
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
        let (window, _) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| Shell::new(launch, runtime, window, cx))
        })
        .expect("open the main window");
        cx.activate(true);

        // A second launch brings this window forward. (Its arguments will
        // carry `codeg://` links once those are handled.)
        cx.spawn(async move |cx| {
            while let Ok(args) = later_launches.recv().await {
                tracing::info!("[native] a later launch handed over {} argument(s)", args.len());
                cx.update(|cx| {
                    let _ = window.update(cx, |_, window, _| window.activate_window());
                });
            }
        })
        .detach();
    });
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
        // first; the folder with nothing in it does not appear.
        let rows = flatten(&sidebar, &HashSet::new());
        let shown: Vec<String> = rows.iter().map(title_at).collect();
        assert_eq!(shown, ["[newer:2]", "c", "b", "[older:1]", "a"]);

        // A collapsed folder keeps its header and its count.
        let rows = flatten(&sidebar, &HashSet::from([newer]));
        let shown: Vec<String> = rows.iter().map(title_at).collect();
        assert_eq!(shown, ["[newer:2]", "[older:1]", "a"]);
    }
}
