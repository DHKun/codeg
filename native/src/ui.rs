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
use std::time::{Duration, Instant};

use codeg_lib::models::system::{AppLocale, LanguageMode, SystemLanguageSettings};
use codeg_lib::db::entities::folder::FolderKind;
use codeg_lib::models::folder::{FolderDetail, OpenedTab};
use codeg_lib::models::{AgentType, DbConversationSummary};
use codeg_lib::native_api;
use codeg_lib::web::event_bridge::WebEvent;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::command::{Command, CommandGroup, CommandItem, CommandState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::{Notification, NotificationDelivery};
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _, Theme, ThemeMode, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agents::{AgentsView, Progress};
use crate::changes::ChangesView;
use crate::files::FilesView;
use crate::details::DetailsView;
use crate::gitlog::LogView;
use crate::fonts::{self, FontsView};
use crate::keys;
use crate::shell_setting::ShellSettingView;
use crate::tools_setting::{self, ToolsSettingView};
use crate::conversation::{ConversationEvent, ConversationView, Subject};
use crate::tabs::{TabSet, TabSpec};
use crate::terminal::{Exited, TerminalView};
use crate::core::{Appearance, Core, ImportSummary, Sidebar};
use crate::i18n::{Catalog, Locale};
use crate::link::DevCommand;

const APP_ID: &str = "codeg-native";
/// The height of a line of the sidebar, at the interface's usual size; it
/// grows with the interface's font.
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
    /// A `codeg://` link on the command line that names a conversation.
    pub open: Option<String>,
    /// Honour `codeg://dev/…` links (see `link.rs`). Off unless the process
    /// was started with `CODEG_NATIVE_DEV=1`.
    pub dev: bool,
    /// Send desktop notifications. Off unless asked for: a test that opens
    /// this window must not put notifications on the desktop of whoever
    /// runs it.
    pub notify: bool,
    /// Keep the window's size for the next run, and ask before closing
    /// with things running. Off unless asked for: tests and smoke runs
    /// open windows of sizes of their own and close them without ceremony.
    pub keep_window: bool,
    /// Let the agents the application comes knowing be started, installed
    /// and removed. Off unless asked for: those are the agents of whoever's
    /// machine this runs on, and a window a test opens is to start none of
    /// them, whatever the test does. The program itself asks for it.
    pub real_agents: bool,
}

/// What shows a notification: the desktop's, or what a test puts in its place.
pub type Notifier = Rc<dyn Fn(crate::notify::Notice)>;

enum Status {
    Booting,
    Ready,
    Failed(String),
}

/// A part of the settings page: the settings are too many for one page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Appearance,
    Agents,
    Collaboration,
    /// The browser the agents borrow (BrowserSkill).
    Browser,
    Mcp,
    /// What each agent has been taught.
    Skills,
    /// The skills kept in one store and handed to the agents.
    SkillPacks,
    /// Where else an agent's requests can be sent, and with what key.
    Providers,
    /// Each agent's own config file.
    AgentConfig,
    /// The bots through which the application is spoken to from a chat.
    Channels,
    QuickMessages,
    Shortcuts,
    /// Git, and the accounts git servers are signed in to.
    VersionControl,
    System,
    /// The application's data, packed into a file and put back from one.
    Backup,
    Logs,
}

impl Section {
    pub const ALL: [Section; 17] = [
        Section::General,
        Section::Appearance,
        Section::Agents,
        Section::AgentConfig,
        Section::Providers,
        Section::Mcp,
        Section::Skills,
        Section::SkillPacks,
        Section::Collaboration,
        Section::Browser,
        Section::Channels,
        Section::QuickMessages,
        Section::Shortcuts,
        Section::VersionControl,
        Section::System,
        Section::Backup,
        Section::Logs,
    ];

    /// Its name in the catalog's list of the settings' parts, and in links.
    pub fn key(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Appearance => "appearance",
            Section::Agents => "agents",
            Section::Mcp => "mcp",
            Section::Skills => "skills",
            Section::SkillPacks => "skill_packs",
            Section::Providers => "model_providers",
            Section::AgentConfig => "agent_config",
            Section::Collaboration => "collaboration",
            Section::Browser => "browser",
            Section::Channels => "chat_channels",
            Section::QuickMessages => "quick_messages",
            Section::Shortcuts => "shortcuts",
            Section::VersionControl => "version_control",
            Section::System => "system",
            Section::Backup => "backup",
            Section::Logs => "logs",
        }
    }

    /// The catalog's entry for its name in the list of the settings' parts.
    /// The config of the agents is not a part of the web front end's page
    /// (there it is inside each agent's own form), so the list has no name
    /// for it: it goes by the name those forms give it.
    pub fn label(self) -> String {
        match self {
            Section::AgentConfig => "AcpAgentSettings.configManagement".to_string(),
            // Inside "system" on the web front end's page; a part of its own here.
            Section::Backup => "Native.backup.title".to_string(),
            part => format!("SettingsShell.nav.{}", part.key()),
        }
    }

    pub fn parse(key: &str) -> Option<Section> {
        Section::ALL.into_iter().find(|section| section.key() == key)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Conversations,
    Settings,
    /// The sessions the agents keep on this machine, to pick from.
    Import,
    /// What the sessions have cost.
    Usage,
    /// What agents are told to do by a schedule or when asked.
    Automations,
    /// The board of tasks.
    Tasks,
    /// The issues and pull requests of a folder's repository.
    Forge,
}

/// The least a conversation is given of the main area's width when they
/// are laid side by side: below this a line of code no longer reads.
const TILE_MIN_WIDTH: f32 = 380.;

/// The main window the application's keys act on: the one made last.
struct Front(WeakEntity<Shell>, AnyWindowHandle);

impl Global for Front {}

/// The colours new tags are given, in turn.
const TAG_COLOURS: [&str; 8] = ["#3b82f6", "#22c55e", "#f59e0b", "#ef4444", "#a855f7", "#14b8a6", "#ec4899", "#64748b"];

/// A tag's colour as stored (`#rrggbb`), for drawing; grey when it is not one.
fn tag_colour(stored: &str) -> Hsla {
    match u32::from_str_radix(stored.trim_start_matches('#'), 16) {
        Ok(value) if stored.len() == 7 => rgb(value).into(),
        _ => rgb(0x64748b).into(),
    }
}

/// The form a repository is cloned from.
struct Cloning {
    url: Entity<InputState>,
    /// The directory the clone is made in, as a directory of its own.
    parent: PathBuf,
    busy: bool,
    failure: Option<SharedString>,
    /// The form asking who is at the keyboard, when the server would not
    /// hand the repository over without knowing.
    asking: Option<Entity<crate::credentials::CredentialsView>>,
    _asking: Option<Subscription>,
}

/// The name a clone of `url` gets: the last part of the address, without
/// the `.git` it may end in. `None` when the address has no such part.
pub fn repository_name(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let last = url.rsplit(['/', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last).trim();
    (!name.is_empty() && name != "." && name != "..").then(|| name.to_string())
}

/// How many of a folder's files the palette offers.
const PALETTE_FILES: usize = 5000;

/// What choosing a line of the palette does.
#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    /// What its key does: the action goes out as the line is chosen.
    Key,
    Side(Side),
    Import,
    Usage,
    Automations,
    Tasks,
    /// The repository panel.
    Forge,
    /// A new conversation that belongs to no folder.
    Chat,
    Conversation(i32),
    /// A new conversation in this folder.
    NewIn(i32),
    /// Show this file of the front folder.
    File(String),
}

pub struct PaletteLine {
    pub label: SharedString,
    pub key: Option<Box<dyn Action>>,
    pub go: Go,
}

/// A tab being dragged along the tab bar: which one, and what follows the
/// pointer while it is.
#[derive(Clone)]
struct DraggedTab {
    index: usize,
    title: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded_md()
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .child(self.title.clone())
    }
}

/// What this build is: the shell's version, the core's, and the commit it
/// was built at, when the build was told (the install script tells it).
pub fn about() -> String {
    let built = option_env!("CODEG_NATIVE_COMMIT").map(|commit| format!(" · {commit}")).unwrap_or_default();
    format!("Codeg native {} · core {}{built}", env!("CARGO_PKG_VERSION"), codeg_lib::commands::config_sync::APP_VERSION)
}

/// The tips of the welcome page that are true of this shell (the catalog
/// has more, about parts that are not here).
const TIPS: [&str; 7] = ["slashAtMention", "pasteDropFiles", "queueMessage", "forkFromTurn", "taskBoard", "automations", "tokenUsage"];

/// The tip for a day, counted from the start of the year: another each
/// day, and the same all day.
pub fn tip_key(day: u32) -> String {
    format!("Folder.chat.welcomePanel.tips.{}", TIPS[day as usize % TIPS.len()])
}

fn today() -> u32 {
    use chrono::Datelike as _;
    chrono::Local::now().ordinal()
}

/// A catalog string without the marks the web page styles parts of it
/// by (`<highlight>…</highlight>`): what is between them stays.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        match rest[open..].find('>') {
            // Only what looks like a tag: `<name>` or `</name>`.
            Some(close) if rest[open + 1..open + close].trim_start_matches('/').chars().all(|letter| letter.is_ascii_alphanumeric()) && close > 1 => {
                rest = &rest[open + close + 1..];
            }
            _ => {
                out.push('<');
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// How a thing said in passing is meant: a remark, word that something was
/// done, or word that it failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Note,
    Done,
    Failed,
}

/// What stands beside the conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Changes,
    Files,
    Log,
    Details,
}

/// One line of the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// The heading over the pinned conversations.
    Pinned,
    /// The heading over the conversations that belong to no folder.
    Chats,
    Folder { folder: usize, conversations: usize },
    /// A group of folders, by its index among the groups, with how many
    /// folders it has.
    Group { group: usize, folders: usize },
    Conversation(usize),
}

/// A group that is being named in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupNamed {
    /// One that is not there yet; with a folder, that folder goes into it.
    New { folder: Option<i32> },
    /// One there is, given another name.
    Renamed(i32),
}

pub struct Shell {
    launch: Launch,
    catalog: Rc<Catalog>,
    core: Option<Arc<Core>>,
    /// The agents a new conversation is offered: those switched on, in the
    /// user's order. Empty until read; then every agent is offered.
    choices: Vec<AgentType>,
    /// The agents part of the settings page, made when the page is first shown.
    agents: Option<Entity<AgentsView>>,
    /// The part of the settings page that names the shell of new terminals.
    shell_setting: Option<Entity<ShellSettingView>>,
    proxy_view: Option<Entity<crate::proxy::ProxyView>>,
    custom_view: Option<Entity<crate::custom::CustomAgentsView>>,
    accounts_view: Option<Entity<crate::accounts::AccountsView>>,
    /// The part of the settings page that says which of the companion's
    /// tools agents are given.
    tools_setting: Option<Entity<ToolsSettingView>>,
    /// The part of the settings page that chooses the fonts.
    fonts_view: Option<Entity<FontsView>>,
    /// What has the keyboard when nothing inside the window does, so that
    /// the window's keys still work.
    focus: FocusHandle,
    /// The window's size as last kept for the next run.
    window_state: crate::window_state::WindowState,
    /// The window was asked to close with this much still running
    /// (conversations in a turn, terminals): it asks before it goes.
    closing_with: Option<(usize, usize)>,
    /// Shows a notification. `None`: none are shown.
    notifier: Option<Notifier>,
    /// Whether the user wants them (the setting).
    notifications_on: bool,
    /// Asked for in the settings: closing the window leaves the
    /// application in the tray.
    close_to_tray: bool,
    /// Whether the desktop took the tray's item, once it was asked to.
    tray_up: Option<bool>,
    /// Whether the window has the keyboard.
    window_active: bool,
    /// Which conversations were waiting on the user when last looked at,
    /// to tell the moment one starts to.
    waiting: HashSet<EntityId>,
    /// The tab in front changed: its composer is to get the keyboard once
    /// its view is there. (Left with the view that went out of sight, the
    /// keyboard would be nowhere in the window, and the window's keys dead.)
    focus_front: bool,
    /// The list of conversations is put away, the page has the whole window.
    sidebar_hidden: bool,
    /// The panel beside the conversation that was last shown, for the key
    /// that brings it back.
    last_side: Side,
    status: Status,
    page: Page,
    sidebar: Sidebar,
    rows: Vec<Row>,
    collapsed: HashSet<i32>,
    /// The open conversations. A tab's view is made when the tab is first
    /// in front, which takes the window: not every caller that opens a tab
    /// has it, so that happens right after, through `window`.
    tabs: TabSet<Entity<ConversationView>>,
    /// The version of the stored tab set this instance last saw. Saving is
    /// compare-and-set on it, since the core also edits the set (a deleted
    /// conversation loses its tab).
    tabs_version: i64,
    /// The tabs of the last run, until the sidebar has loaded: their titles
    /// and folders come from it.
    restore: Option<Vec<OpenedTab>>,
    sidebar_loaded: bool,
    /// Both the sidebar and the last run's tabs are in: conversations can
    /// be opened. Until then a request to open one is kept.
    started: bool,
    /// A tab whose close button was pressed while a turn runs in it. The
    /// button asks again; a second press closes.
    closing: Option<usize>,
    /// The sidebar's search box, and what is typed in it.
    search: Entity<InputState>,
    query: String,
    /// The conversation being renamed in place, with the box its new title
    /// is typed into.
    renaming: Option<(i32, Entity<InputState>)>,
    renaming_since: Instant,
    /// The conversation whose row asks whether it is really to be deleted.
    deleting: Option<i32>,
    /// The folder whose row is a box to type its alias into.
    aliasing: Option<(i32, Entity<InputState>)>,
    /// Whether the open conversations are laid side by side, all on
    /// screen at once, in place of the one in front.
    tiled: bool,
    /// The action a new chord is being pressed for, on the settings page.
    recording: Option<&'static str>,
    /// What has the keyboard while one is.
    record_focus: FocusHandle,
    /// The groups whose folders are folded away.
    collapsed_groups: HashSet<i32>,
    /// For each row, whether it stands inside a group: such a row is set in.
    inside: Vec<bool>,
    /// A group being named, and the box its name is typed into.
    naming_group: Option<(GroupNamed, Entity<InputState>)>,
    /// The group whose row asks whether it is really to be removed.
    removing_group: Option<i32>,
    /// Only conversations with this tag are listed.
    tag_filter: Option<i32>,
    /// The conversation whose row is a box to type a new tag's name into.
    tagging: Option<(i32, Entity<InputState>)>,
    /// The box to search actions, conversations and files in, while it is up.
    palette: Option<Entity<CommandState>>,
    /// The front folder's files, for it: read when it comes up.
    palette_files: Rc<Vec<String>>,
    /// The panels that can stand beside the conversation, made when first
    /// asked for, and which of them is shown: what changed in its folder,
    /// or the files of its folder.
    changes: Option<Entity<ChangesView>>,
    files: Option<Entity<FilesView>>,
    log: Option<Entity<LogView>>,
    details: Option<Entity<DetailsView>>,
    import_view: Option<Entity<crate::importing::ImportView>>,
    usage_view: Option<Entity<crate::usage::UsageView>>,
    automations_view: Option<Entity<crate::automations::AutomationsView>>,
    forge_view: Option<Entity<crate::forge::ForgeView>>,
    tasks_view: Option<Entity<crate::tasks::TasksView>>,
    /// A task asked for out of a conversation, for the board's form to
    /// start with once the board is up: `(title, description, folder)`.
    task_draft: Option<(String, String, Option<i32>)>,
    /// How many tasks wait for the user.
    tasks_waiting: u64,
    /// The folder the core watches for this window: the one the panel
    /// beside the conversation shows.
    watching: Option<String>,
    /// The part of the settings page that is shown.
    section: Section,
    /// A repository is being asked for, to clone: the form under the
    /// sidebar's header.
    cloning: Option<Cloning>,
    /// The commands kept for a folder, and which folder: `(id, name, command line)`.
    commands: (Option<i32>, Vec<(i32, String, String)>),
    /// A command is being added: the boxes for its name and what it runs.
    adding_command: Option<(Entity<InputState>, Entity<InputState>)>,
    quick_view: Option<Entity<crate::quick::QuickView>>,
    logs_view: Option<Entity<crate::logs::LogsView>>,
    browser_view: Option<Entity<crate::browser::BrowserView>>,
    skills_view: Option<Entity<crate::skills::SkillsView>>,
    packs_view: Option<Entity<crate::packs::PacksView>>,
    providers_view: Option<Entity<crate::providers::ProvidersView>>,
    channels_view: Option<Entity<crate::channels::ChannelsView>>,
    agent_config_view: Option<Entity<crate::agent_config::AgentConfigView>>,
    backup_view: Option<Entity<crate::backup::BackupView>>,
    mcp_view: Option<Entity<crate::mcp::McpView>>,
    side: Option<Side>,
    /// The terminals of the panel under the conversation, the one in
    /// front, and whether the panel is shown.
    terminals: Vec<Entity<TerminalView>>,
    front_terminal: usize,
    terminal_shown: bool,
    /// One save of the tab set at a time, so that an older set can never be
    /// stored after a newer one; a change made meanwhile is saved next.
    saving_tabs: bool,
    save_tabs_again: bool,
    window: AnyWindowHandle,
    /// A conversation asked for before the sidebar had loaded.
    pending_open: Option<i32>,
    /// A link to a conversation, handed over before there was a core to
    /// look it up with.
    pending_link: Option<String>,
    scroll: UniformListScrollHandle,
    language: SystemLanguageSettings,
    appearance: Appearance,
    notice: Option<SharedString>,
    /// The last things said in passing (see [`Shell::say`]), oldest first.
    said: Vec<(Said, SharedString)>,
    /// How the companion's service stood when last asked.
    companion: Option<crate::core::Companion>,
    importing: bool,
    loading: bool,
    reload_wanted: bool,
    first_frame_logged: bool,
    logged_geometry: Option<(Size<Pixels>, f32, bool)>,
    /// Where `run` finds the core after the window has closed.
    booted: Booted,
    _tasks: Vec<Task<()>>,
}

pub type Booted = Arc<std::sync::Mutex<Option<Arc<Core>>>>;

impl Shell {
    /// The window's content. Boots the core on `runtime` and puts it in
    /// `booted` once it is up.
    pub fn new(
        launch: Launch,
        runtime: tokio::runtime::Handle,
        booted: Booted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let data_dir = launch.data_dir.clone();
        // A core that is up already: the window before this one was closed
        // to the tray, and what it started has been running since.
        let running = booted.lock().ok().and_then(|slot| slot.clone());
        let boot = cx.spawn_in(window, async move |this, cx| {
            let booted = match running {
                Some(core) => Ok(core),
                None => match runtime.spawn(Core::boot(data_dir)).await {
                    Ok(result) => result,
                    Err(error) => Err(format!("the core's startup task failed: {error}")),
                },
            };
            let _ = this.update_in(cx, |this, window, cx| this.core_booted(booted, window, cx));
        });
        Self::take_keys(window, cx);
        let window_state = crate::window_state::load(&launch.data_dir);
        // A click on a notification comes back here as the conversation it was about.
        let (clicked, clicks) = smol::channel::unbounded::<i32>();
        let notifier: Option<Notifier> = launch.notify.then(|| {
            Rc::new(move |notice: crate::notify::Notice| crate::notify::send(notice, clicked.clone())) as Notifier
        });
        let on_click = cx.spawn_in(window, async move |this, cx| {
            while let Ok(conversation) = clicks.recv().await {
                let _ = this.update_in(cx, |this, window, cx| {
                    window.activate_window();
                    this.open_conversation(conversation, cx);
                });
            }
        });
        let activation = cx.observe_window_activation(window, |this, window, _| this.window_active = window.is_window_active());
        std::mem::forget(activation);
        // Asked to close with things running, the window asks back first.
        if launch.keep_window {
            let shell = cx.weak_entity();
            window.on_window_should_close(cx, move |_, cx| shell.update(cx, |this, cx| this.may_close(cx)).unwrap_or(true));
        }
        // The system's light or dark setting, until the stored preference is known.
        Theme::sync_system_appearance(Some(window), cx);
        let appearance_watch = cx.observe_window_appearance(window, |this, window, cx| {
            if this.appearance == Appearance::System {
                Theme::sync_system_appearance(Some(window), cx);
            }
        });
        std::mem::forget(appearance_watch);

        let mut tasks = vec![boot, on_click];
        if let Some(seconds) = launch.exit_after {
            tasks.push(cx.spawn(async move |_, cx| {
                cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                cx.update(|cx| cx.quit());
            }));
        }
        let pending_link = launch.open.clone();
        let catalog = Rc::new(Catalog::load(Locale::from_environment()));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Folder.sidebar.searchPlaceholder")));
        cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = search.read(cx).value().to_string();
                this.rebuild_rows();
                cx.notify();
            }
        })
        .detach();
        Self {
            launch,
            catalog,
            core: None,
            status: Status::Booting,
            page: Page::Conversations,
            choices: Vec::new(),
            agents: None,
            shell_setting: None,
            proxy_view: None,
            custom_view: None,
            accounts_view: None,
            tools_setting: None,
            fonts_view: None,
            window_state,
            closing_with: None,
            notifier,
            notifications_on: true,
            close_to_tray: false,
            tray_up: None,
            window_active: true,
            waiting: HashSet::new(),
            focus: cx.focus_handle(),
            focus_front: false,
            sidebar_hidden: false,
            last_side: Side::Files,
            sidebar: Sidebar::default(),
            rows: Vec::new(),
            collapsed: HashSet::new(),
            tabs: TabSet::default(),
            tabs_version: 0,
            restore: None,
            sidebar_loaded: false,
            started: false,
            closing: None,
            search,
            query: String::new(),
            renaming: None,
            renaming_since: Instant::now(),
            deleting: None,
            aliasing: None,
            tiled: false,
            recording: None,
            record_focus: cx.focus_handle(),
            collapsed_groups: HashSet::new(),
            inside: Vec::new(),
            naming_group: None,
            removing_group: None,
            tag_filter: None,
            tagging: None,
            palette: None,
            palette_files: Rc::new(Vec::new()),
            changes: None,
            files: None,
            log: None,
            details: None,
            import_view: None,
            usage_view: None,
            automations_view: None,
            forge_view: None,
            tasks_view: None,
            task_draft: None,
            tasks_waiting: 0,
            watching: None,
            section: Section::General,
            cloning: None,
            commands: (None, Vec::new()),
            adding_command: None,
            quick_view: None,
            logs_view: None,
            browser_view: None,
            skills_view: None,
            packs_view: None,
            providers_view: None,
            channels_view: None,
            agent_config_view: None,
            backup_view: None,
            mcp_view: None,
            side: None,
            terminals: Vec::new(),
            front_terminal: 0,
            terminal_shown: false,
            saving_tabs: false,
            save_tabs_again: false,
            window: window.window_handle(),
            pending_open: None,
            pending_link,
            scroll: UniformListScrollHandle::new(),
            language: SystemLanguageSettings::default(),
            appearance: Appearance::System,
            notice: None,
            said: Vec::new(),
            companion: None,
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
        if self.launch.real_agents {
            core.allow_built_in_agents();
            // The packs of skills the application comes with go into the
            // store under the home directory, when that store is this run's.
            let own = std::env::var_os("CODEG_HOME").map(std::path::PathBuf::from);
            if crate::packs::owns_the_store(own.as_deref(), dirs::home_dir().as_deref()) {
                let packs = core.clone();
                drop(core.spawn(async move {
                    match packs.install_bundled_packs().await {
                        Ok((written, renewed, failed)) => tracing::info!("[native] bundled skills written={written} renewed={renewed} failed={failed}"),
                        Err(error) => tracing::warn!("[native] bundled skills were not written: {error}"),
                    }
                }));
            }
            // What runs behind the chat channels: the ones switched on are
            // connected, and the agents' events are told to them and posted
            // to the webhooks. With none stored, nothing leaves the machine.
            let channels = core.clone();
            drop(core.spawn(async move {
                if let Err(error) = channels.start_channels().await {
                    tracing::warn!("[native] the chat channels were not started: {error}");
                }
            }));
        }
        self.status = Status::Ready;
        self.start_event_pump(&core, cx);

        // The stored preferences, then the data.
        let settings = core.clone();
        let load = cx.spawn_in(window, async move |this, cx| {
            let task = settings.spawn({
                let core = settings.clone();
                async move {
                    let notifications = (core.notifications_enabled().await, core.close_to_tray().await, (core.diff_side_by_side().await, core.shortcuts().await));
                    (core.language_settings().await, core.appearance().await, core.fonts().await, core.opened_tabs().await, notifications)
                }
            });
            if let Ok((language, appearance, chosen, (tabs, version), (notifications, stay, (side_by_side, chords)))) = task.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.notifications_on = notifications;
                    this.close_to_tray = stay;
                    crate::diff::SideBySide::set(side_by_side, cx);
                    keys::apply(chords, cx);
                    this.apply_language(language, window, cx);
                    // In the words of the language just read.
                    this.apply_close_to_tray(cx);
                    fonts::apply(&chosen, cx);
                    this.apply_appearance(appearance, window, cx);
                    this.tabs_version = version;
                    this.restore = Some(tabs);
                    this.start(cx);
                });
            }
        });
        self._tasks.push(load);
        if let Ok(mut booted) = self.booted.lock() {
            *booted = Some(core.clone());
        }
        self.core = Some(core);
        // Once the core is held: reading goes through it.
        self.reload_choices(cx);
        self.count_tasks_waiting(cx);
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
        // Something changed in the folder that is watched: the panel that
        // shows it reads it again. (The core gathers a burst into one event.)
        if self.watching.is_some() && events.iter().any(|event| event.channel == "folder://workspace-state-event") {
            self.sync_side(true, cx);
        }
        // A task was made or changed, or moved on by the engine.
        if events.iter().any(|event| event.channel == "task://changed" || event.channel == RESYNC) {
            if let Some(view) = &self.tasks_view {
                view.update(cx, |view, cx| view.reload(cx));
            }
            self.count_tasks_waiting(cx);
        }
        // An automation was changed, or one of its runs began or ended.
        if events.iter().any(|event| event.channel == "automation://changed" || event.channel == RESYNC) {
            if let Some(view) = &self.automations_view {
                view.update(cx, |view, cx| view.reload(cx));
            }
        }
        // A chat channel was connected, or lost its line.
        if events.iter().any(|event| event.channel == "chat-channel://status") {
            if let Some(view) = &self.channels_view {
                view.update(cx, |view, cx| view.reload(cx));
            }
        }
        // An agent was switched, installed or removed, here or by an install
        // a conversation offered.
        if events.iter().any(|event| event.channel == native_api::AGENTS_UPDATED_EVENT || event.channel == RESYNC) {
            self.reload_choices(cx);
            if let Some(agents) = &self.agents {
                agents.update(cx, |agents, cx| agents.reload(cx));
            }
        }
        if let Some(agents) = &self.agents {
            for event in events.iter().filter(|event| event.channel == native_api::AGENT_INSTALL_EVENT) {
                if let Some((task, progress)) = Progress::parse(&event.payload) {
                    agents.update(cx, |agents, cx| agents.on_progress(&task, progress, cx));
                }
            }
        }
        if let Some(progress) = events.iter().rev().find(|event| event.channel == "import-scan://progress") {
            let (done, total) = (progress.payload["done"].as_u64(), progress.payload["total"].as_u64());
            if let (true, Some(done), Some(total)) = (self.importing, done, total) {
                self.notice = Some(format!("{} {done}/{total}", self.catalog.t("ImportSessions.scanningTitle")).into());
                cx.notify();
            }
        }
    }

    /// Read again which agents a new conversation is offered.
    fn reload_choices(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.agent_choices().await }
            });
            if let Ok(choices) = read.await {
                let _ = this.update(cx, |this, _| this.choices = choices);
            }
        })
        .detach();
    }

    // ---- closing ------------------------------------------------------------

    /// How much is running that closing would end: conversations in the
    /// middle of a turn of their own, and terminals. Where the application
    /// stays when its window closes, no turn ends with the window: the
    /// sessions are left at work, to be joined again from the next one.
    pub fn running(&self, cx: &App) -> (usize, usize) {
        let turns = match stays_in_tray(cx) {
            true => 0,
            false => self.tabs.tabs().iter().filter_map(|tab| tab.content.as_ref()).filter(|view| view.read(cx).ends_a_turn_with_it()).count(),
        };
        (turns, self.terminals.len())
    }

    /// The window is about to go while the application stays: the
    /// conversations that are in the middle of a turn let go of their
    /// sessions without closing them.
    fn leave_turns_running(&mut self, cx: &mut Context<Self>) {
        for view in self.tabs.tabs().iter().filter_map(|tab| tab.content.clone()) {
            view.update(cx, |view, _| view.leave_running());
        }
    }

    /// Whether the window may close now. With nothing running, yes. With
    /// something running, not yet: it asks, and closes when told to.
    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let running = self.running(cx);
        if running == (0, 0) {
            // Nothing to ask about. Where the application stays, the turns
            // that are running stay with it.
            if stays_in_tray(cx) {
                self.leave_turns_running(cx);
            }
            return true;
        }
        self.closing_with = Some(running);
        cx.notify();
        false
    }

    /// What the window is asking about before it closes, if it is asking.
    pub fn asks_before_closing(&self) -> Option<(usize, usize)> {
        self.closing_with
    }

    /// The answer to that: close after all, or stay.
    pub fn answer_closing(&mut self, close: bool, cx: &mut Context<Self>) {
        self.closing_with = None;
        if close {
            if stays_in_tray(cx) {
                // The window goes and its terminals with it; the application
                // stays, and so do the turns that are running.
                self.leave_turns_running(cx);
                // A terminal's shell is ended by being told to, not by its view going.
                for terminal in self.terminals.drain(..) {
                    terminal.update(cx, |terminal, _| terminal.end());
                }
                let window = self.window;
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                });
            } else {
                cx.quit();
            }
        }
        cx.notify();
    }

    // ---- starting at login ---------------------------------------------------

    /// Whether the application is started when the user logs in, and
    /// whether that can be changed from this run (it can from one started
    /// through its installed launcher).
    pub fn autostart(&self) -> (bool, bool) {
        (crate::autostart::is_on(), crate::autostart::launcher().is_some())
    }

    pub fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(launcher) = crate::autostart::launcher() else { return };
        if let Err(error) = crate::autostart::set(on, &launcher) {
            let said = self.catalog.tf("SystemSettings.autostartSaveFailed", &[("message", error.to_string().as_str().into())]);
            self.say(Said::Failed, said, cx);
        }
        cx.notify();
    }

    // ---- staying in the tray ------------------------------------------------

    /// Whether closing the window is set to leave the application in the tray.
    pub fn closes_to_tray(&self) -> bool {
        self.close_to_tray
    }

    /// Whether the desktop took the tray's item: `None` until it was asked to.
    pub fn tray_is_up(&self) -> Option<bool> {
        self.tray_up
    }

    /// Have closing the window leave the application in the tray, or end it.
    pub fn set_close_to_tray(&mut self, stay: bool, cx: &mut Context<Self>) {
        self.close_to_tray = stay;
        if let Some(core) = self.core.clone() {
            let writer = core.clone();
            let stored = core.in_order(async move { writer.set_close_to_tray(stay).await });
            self._tasks.push(cx.background_spawn(async move {
                if let Ok(Err(error)) = stored.await {
                    tracing::error!("[native] saving what closing the window does failed: {error}");
                }
            }));
        }
        self.apply_close_to_tray(cx);
        cx.notify();
    }

    /// Tell whoever runs the application what closing the window is to do.
    fn apply_close_to_tray(&mut self, cx: &mut Context<Self>) {
        let (stay, open, quit) = (self.close_to_tray, self.t("Browser.status.ownedWindowShow").to_string(), self.t("CloseRequestDialog.exit").to_string());
        if !stay {
            self.tray_up = None;
        }
        cx.defer(move |cx| set_close_to_tray(stay, open, quit, cx));
    }

    fn render_closing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (turns, terminals) = self.closing_with?;
        let theme = cx.theme();
        let mut about = Vec::new();
        if turns > 0 {
            about.push(format!("{} × {turns}", self.t("Folder.chat.reasoning.thinking")));
        }
        if terminals > 0 {
            about.push(self.catalog.tf("CloseRequestDialog.runningTerminals", &[("count", terminals.into())]));
        }
        Some(
            h_flex()
                .flex_none()
                .px_4()
                .py_2()
                .gap_3()
                .items_center()
                .border_b_1()
                .border_color(theme.warning)
                .bg(theme.warning.opacity(0.12))
                .child(div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(self.t("CloseRequestDialog.confirmExitTitle")))
                .child(div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(about.join("  ·  ")))
                .child(
                    div().id("closing-stay").test_support().child(
                        Button::new("closing-stay-button")
                            .small()
                            .label(self.t("CloseRequestDialog.cancel"))
                            .on_click(cx.listener(|this, _, _, cx| this.answer_closing(false, cx))),
                    ),
                )
                .child(
                    div().id("closing-go").test_support().child(
                        Button::new("closing-go-button")
                            .danger()
                            .small()
                            .label(self.t("CloseRequestDialog.exit"))
                            .on_click(cx.listener(|this, _, _, cx| this.answer_closing(true, cx))),
                    ),
                )
                .into_any_element(),
        )
    }

    // ---- notifications ------------------------------------------------------

    /// Put what shows notifications in place of the desktop's (for tests).
    pub fn set_notifier(&mut self, notifier: Option<Notifier>) {
        self.notifier = notifier;
    }

    pub fn notifications_on(&self) -> bool {
        self.notifications_on
    }

    /// Send desktop notifications, or stop sending them.
    pub fn set_notifications(&mut self, on: bool, cx: &mut Context<Self>) {
        self.notifications_on = on;
        if let Some(core) = self.core.clone() {
            let writer = core.clone();
            let stored = core.in_order(async move { writer.set_notifications_enabled(on).await });
            self._tasks.push(cx.background_spawn(async move {
                if let Ok(Err(error)) = stored.await {
                    tracing::error!("[native] saving the notification setting failed: {error}");
                }
            }));
        }
        cx.notify();
    }

    /// One notification that says they work.
    pub fn send_test_notification(&mut self) {
        if let Some(notifier) = &self.notifier {
            notifier(crate::notify::Notice {
                conversation: None,
                title: self.catalog.t("DesktopNotificationSettings.testTitle"),
                body: self.catalog.t("DesktopNotificationSettings.testBody"),
            });
        }
    }

    /// Tell the user a conversation finished or waits on them, unless they
    /// are looking at it.
    fn tell_user(&mut self, view: &Entity<ConversationView>, why: crate::notify::Why, cx: &mut Context<Self>) {
        let Some(notifier) = self.notifier.clone() else { return };
        let on_screen = self.page == Page::Conversations && self.front_conversation().as_ref() == Some(view);
        if !crate::notify::due(self.notifications_on, self.window_active, on_screen) {
            return;
        }
        let (conversation, title, agent) = {
            let view = view.read(cx);
            (view.conversation_id(), view.title().to_string(), view.agent().to_string())
        };
        let key = match why {
            crate::notify::Why::Done => "Folder.chat.acpConnections.notificationTurnComplete",
            crate::notify::Why::Waits => "Folder.chat.acpConnections.notificationQuestion",
        };
        // What kind and that it went, never what it said.
        tracing::info!("[native] notification why={why:?}");
        notifier(crate::notify::Notice {
            conversation,
            title: if title.trim().is_empty() { "Codeg".into() } else { title },
            body: self.catalog.tf(key, &[("agent", agent.as_str().into())]),
        });
    }

    // ---- the window's keys -------------------------------------------------

    /// Put the list of conversations away, or bring it back.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_hidden = !self.sidebar_hidden;
        cx.notify();
    }

    pub fn is_sidebar_hidden(&self) -> bool {
        self.sidebar_hidden
    }

    /// Bring back the panel beside the conversation that was last shown,
    /// or put away the one that is.
    pub fn toggle_side_panel(&mut self, cx: &mut Context<Self>) {
        match self.side.unwrap_or(self.last_side) {
            Side::Changes => self.toggle_changes(cx),
            Side::Files => self.toggle_files(cx),
            Side::Log => self.toggle_log(cx),
            Side::Details => self.toggle_details(cx),
        }
    }

    /// Which panel stands beside the conversation.
    pub fn side_panel(&self) -> Option<Side> {
        self.side
    }

    /// A new conversation where the one in front is, or in the folder
    /// opened last when none is.
    pub fn new_conversation_here(&mut self, cx: &mut Context<Self>) {
        let front = self.tabs.active_tab().map(|tab| tab.spec.folder_id);
        let on_the_list = |folder: &&codeg_lib::models::folder::FolderDetail| folder.kind != FolderKind::Chat && !self.sidebar.closed.contains(&folder.id);
        let recent = self.sidebar.folders.iter().filter(on_the_list).max_by_key(|folder| folder.last_opened_at);
        if let Some(folder) = front.or(recent.map(|folder| folder.id)) {
            self.new_conversation(folder, None, cx);
        }
    }

    /// The tab after the one in front, or before it, coming round at the ends.
    pub fn step_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.tabs.len() as isize;
        if let Some(front) = self.tabs.active().filter(|_| count > 1) {
            self.activate_tab((front as isize + by).rem_euclid(count) as usize, cx);
        }
    }

    /// The tab at this place, counted from one; nothing when there is none.
    pub fn switch_tab(&mut self, place: usize, cx: &mut Context<Self>) {
        if place >= 1 && place <= self.tabs.len() {
            self.activate_tab(place - 1, cx);
        }
    }

    pub fn front_tab(&self) -> Option<usize> {
        self.tabs.active()
    }

    /// Put the keyboard in the box that searches the conversations.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_hidden = false;
        self.page = Page::Conversations;
        self.search.update(cx, |search, cx| search.focus(window, cx));
        cx.notify();
    }

    /// Have the application hand the window's keys to the main window.
    ///
    /// Handled by the application, not by an element of the window: see
    /// `keys.rs`. The handlers are set up once; which window they act on is
    /// whichever was made last.
    fn take_keys(window: &mut Window, cx: &mut Context<Self>) {
        let first = !cx.has_global::<Front>();
        cx.set_global(Front(cx.weak_entity(), window.window_handle()));
        if !first {
            return;
        }
        keys::bind(cx);
        fn on<A: Action>(cx: &mut App, act: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + Clone + 'static) {
            cx.on_action(move |_: &A, cx| {
                let Some((shell, window)) = cx.try_global::<Front>().map(|front| (front.0.clone(), front.1)) else { return };
                let act = act.clone();
                // Once the key has been dealt with: the window is busy with it now.
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        let _ = shell.update(cx, |shell, cx| act(shell, window, cx));
                    });
                });
            });
        }
        on::<keys::FocusSearch>(cx, |this, window, cx| this.focus_search(window, cx));
        on::<keys::ToggleSidebar>(cx, |this, _, cx| this.toggle_sidebar(cx));
        on::<keys::ToggleTerminal>(cx, |this, _, cx| this.toggle_terminal(cx));
        on::<keys::NewTerminal>(cx, |this, _, cx| this.new_terminal(None, cx));
        on::<keys::CloseTerminal>(cx, |this, _, cx| {
            let front = this.front_terminal;
            this.close_terminal(front, cx);
        });
        on::<keys::ToggleSidePanel>(cx, |this, _, cx| this.toggle_side_panel(cx));
        on::<keys::NewConversation>(cx, |this, _, cx| this.new_conversation_here(cx));
        on::<keys::OpenFolder>(cx, |this, _, cx| this.choose_folder(cx));
        on::<keys::OpenSettings>(cx, |this, _, cx| this.toggle_settings(cx));
        on::<keys::CloseTab>(cx, |this, _, cx| {
            if let Some(front) = this.tabs.active().filter(|_| this.page == Page::Conversations) {
                this.close_tab(front, cx);
            }
        });
        on::<keys::NextTab>(cx, |this, _, cx| this.step_tab(1, cx));
        on::<keys::PreviousTab>(cx, |this, _, cx| this.step_tab(-1, cx));
        on::<keys::SwitchTab1>(cx, |this, _, cx| this.switch_tab(1, cx));
        on::<keys::SwitchTab2>(cx, |this, _, cx| this.switch_tab(2, cx));
        on::<keys::SwitchTab3>(cx, |this, _, cx| this.switch_tab(3, cx));
        on::<keys::SwitchTab4>(cx, |this, _, cx| this.switch_tab(4, cx));
        on::<keys::SwitchTab5>(cx, |this, _, cx| this.switch_tab(5, cx));
        on::<keys::SwitchTab6>(cx, |this, _, cx| this.switch_tab(6, cx));
        on::<keys::SwitchTab7>(cx, |this, _, cx| this.switch_tab(7, cx));
        on::<keys::SwitchTab8>(cx, |this, _, cx| this.switch_tab(8, cx));
        on::<keys::SwitchTab9>(cx, |this, _, cx| this.switch_tab(9, cx));
        on::<keys::ZoomIn>(cx, |this, _, cx| this.zoom(Some(1.), cx));
        on::<keys::ZoomOut>(cx, |this, _, cx| this.zoom(Some(-1.), cx));
        on::<keys::ZoomReset>(cx, |this, _, cx| this.zoom(None, cx));
        on::<keys::ReopenTab>(cx, |this, _, cx| this.reopen_tab(cx));
        on::<keys::OpenPalette>(cx, |this, window, cx| this.toggle_palette(window, cx));
        on::<keys::PreviousPrompt>(cx, |this, _, cx| this.with_conversation(cx, |view, cx| {
            view.jump(-1, cx);
        }));
        on::<keys::NextPrompt>(cx, |this, _, cx| this.with_conversation(cx, |view, cx| {
            view.jump(1, cx);
        }));
    }

    /// The whole interface larger or smaller, or back to its own size.
    fn zoom(&mut self, by: Option<f32>, cx: &mut Context<Self>) {
        if let Some(core) = self.core.clone() {
            fonts::zoom(&core, cx, by);
        }
    }

    /// Show the settings page, or go back to the conversations.
    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.page = if self.page == Page::Settings { Page::Conversations } else { Page::Settings };
        if self.page == Page::Settings && self.agents.is_none() {
            if let Some(core) = self.core.clone() {
                let catalog = self.catalog.clone();
                self.agents = Some(cx.new(|cx| AgentsView::new(core.clone(), catalog.clone(), cx)));
                self.logs_view = Some(cx.new(|cx| crate::logs::LogsView::new(core.clone(), catalog.clone(), cx)));
                self.browser_view = Some(cx.new(|cx| crate::browser::BrowserView::new(core.clone(), catalog.clone(), cx)));
                self.tools_setting = Some(cx.new(|cx| ToolsSettingView::new(core, catalog, cx)));
            }
        }
        if self.page == Page::Settings && self.shell_setting.is_none() {
            // Making it takes the window (it has a box to type in).
            let (window, core, catalog) = (self.window, self.core.clone(), self.catalog.clone());
            let (skilled, folders) = (self.skilled_agents(), self.folder_paths());
            cx.spawn(async move |this, cx| {
                let Some(core) = core else { return };
                let _ = window.update(cx, |_, window, cx| {
                    let view = cx.new(|cx| ShellSettingView::new(core.clone(), catalog.clone(), window, cx));
                    let packs_view = cx.new(|cx| crate::packs::PacksView::new(core.clone(), catalog.clone(), skilled.clone(), window, cx));
                    let providers_view = cx.new(|cx| crate::providers::ProvidersView::new(core.clone(), catalog.clone(), window, cx));
                    let channels_view = cx.new(|cx| crate::channels::ChannelsView::new(core.clone(), catalog.clone(), window, cx));
                    let agent_config_view = cx.new(|cx| crate::agent_config::AgentConfigView::new(core.clone(), catalog.clone(), skilled.clone(), window, cx));
                    let backup_view = cx.new(|cx| crate::backup::BackupView::new(core.clone(), catalog.clone(), window, cx));
                    let skills_view = cx.new(|cx| crate::skills::SkillsView::new(core.clone(), catalog.clone(), skilled, folders, window, cx));
                    let proxy_view = cx.new(|cx| crate::proxy::ProxyView::new(core.clone(), catalog.clone(), window, cx));
                    let custom_view = cx.new(|cx| crate::custom::CustomAgentsView::new(core.clone(), catalog.clone(), window, cx));
                    let accounts_view = cx.new(|cx| crate::accounts::AccountsView::new(core.clone(), catalog.clone(), window, cx));
                    let quick_view = cx.new(|cx| crate::quick::QuickView::new(core.clone(), catalog.clone(), window, cx));
                    let mcp_view = cx.new(|cx| crate::mcp::McpView::new(core.clone(), catalog.clone(), window, cx));
                    let fonts_view = cx.new(|cx| FontsView::new(core, catalog, window, cx));
                    let _ = this.update(cx, |this, cx| {
                        this.shell_setting = Some(view);
                        this.proxy_view = Some(proxy_view);
                        // Asked for while it was being made: now it can be read.
                        if this.section == Section::Agents {
                            custom_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.custom_view = Some(custom_view);
                        if this.section == Section::VersionControl {
                            accounts_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.accounts_view = Some(accounts_view);
                        this.quick_view = Some(quick_view);
                        // Asked for while it was being made: now it can be read.
                        if this.section == Section::Mcp {
                            mcp_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.mcp_view = Some(mcp_view);
                        if this.section == Section::Skills {
                            skills_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.skills_view = Some(skills_view);
                        if this.section == Section::SkillPacks {
                            packs_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.packs_view = Some(packs_view);
                        if this.section == Section::Providers {
                            providers_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.providers_view = Some(providers_view);
                        if this.section == Section::Channels {
                            channels_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.channels_view = Some(channels_view);
                        // An agent's interactive setup (Hermes's) wants a terminal.
                        cx.subscribe(&agent_config_view, |this, _, crate::agent_forms::RunInTerminal(command), cx| this.run_in_terminal(command.clone(), cx)).detach();
                        this.agent_config_view = Some(agent_config_view);
                        if this.section == Section::Backup {
                            backup_view.update(cx, |view, cx| view.show(cx));
                        }
                        this.backup_view = Some(backup_view);
                        this.fonts_view = Some(fonts_view);
                        cx.notify();
                    });
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub fn agents_view(&self) -> Option<Entity<AgentsView>> {
        self.agents.clone()
    }

    pub fn proxy_view(&self) -> Option<Entity<crate::proxy::ProxyView>> {
        self.proxy_view.clone()
    }

    pub fn custom_agents_view(&self) -> Option<Entity<crate::custom::CustomAgentsView>> {
        self.custom_view.clone()
    }

    pub fn accounts_view(&self) -> Option<Entity<crate::accounts::AccountsView>> {
        self.accounts_view.clone()
    }

    pub fn shell_setting_view(&self) -> Option<Entity<ShellSettingView>> {
        self.shell_setting.clone()
    }

    pub fn tools_setting_view(&self) -> Option<Entity<ToolsSettingView>> {
        self.tools_setting.clone()
    }

    pub fn terminal_views(&self) -> &[Entity<TerminalView>] {
        &self.terminals
    }

    /// The conversations the list holds: all but those of agents that were
    /// handed work, which are reached from the tool call that started them.
    pub fn listed_conversations(&self) -> Vec<i32> {
        self.sidebar
            .conversations
            .iter()
            .filter(|conversation| conversation.parent_id.is_none() && !self.sidebar.closed.contains(&conversation.folder_id))
            .map(|conversation| conversation.id)
            .collect()
    }

    pub fn fonts_view(&self) -> Option<Entity<FontsView>> {
        self.fonts_view.clone()
    }

    pub fn agent_choices(&self) -> &[AgentType] {
        &self.choices
    }

    /// Read the list again from the store.
    pub fn reload_sidebar(&mut self, cx: &mut Context<Self>) {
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

    /// Show conversation `id`, in its tab if it has one, else in a new one.
    /// Before the list has loaded the request is kept and honoured when it
    /// does.
    pub fn open_conversation(&mut self, id: i32, cx: &mut Context<Self>) {
        let summary = self.sidebar.conversations.iter().find(|conversation| conversation.id == id);
        let (Some(summary), true) = (summary, self.started) else {
            self.pending_open = Some(id);
            return;
        };
        self.pending_open = None;
        self.page = Page::Conversations;
        self.tabs.open(TabSpec {
            folder_id: summary.folder_id,
            conversation_id: Some(id),
            agent: summary.agent_type,
            pinned: false,
        });
        self.tabs_changed(cx);
    }

    /// Start a conversation in `folder` that exists once its first prompt
    /// is sent. `agent` defaults to the folder's own, then to Claude Code.
    pub fn new_conversation(&mut self, folder: i32, agent: Option<AgentType>, cx: &mut Context<Self>) {
        let Some(detail) = self.sidebar.folders.iter().find(|detail| detail.id == folder).filter(|_| self.started) else {
            return;
        };
        self.page = Page::Conversations;
        self.tabs.open(TabSpec {
            folder_id: folder,
            conversation_id: None,
            agent: agent.or(detail.default_agent_type).unwrap_or(AgentType::ClaudeCode),
            pinned: false,
        });
        self.tabs_changed(cx);
    }

    pub fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        self.page = Page::Conversations;
        self.tabs.activate(index);
        self.tabs_changed(cx);
    }

    /// Whether the open conversations are laid side by side.
    pub fn is_tiled(&self) -> bool {
        self.tiled
    }

    /// Lay the open conversations side by side, each with its own box to
    /// type in; or go back to showing the one in front.
    pub fn set_tiled(&mut self, tiled: bool, cx: &mut Context<Self>) {
        if self.tiled == tiled {
            return;
        }
        self.tiled = tiled;
        self.page = Page::Conversations;
        // Those that were never in front have no view yet.
        self.fill_front_tab_soon(cx);
        cx.notify();
    }

    /// Close a tab, and with it its session. A tab with a turn running
    /// asks first: the first call only arms it, the second closes.
    pub fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        // (A session the tab only joined goes on without it: nothing to ask.)
        let busy = self.tabs.tabs().get(index).and_then(|tab| tab.content.as_ref()).is_some_and(|view| view.read(cx).ends_a_turn_with_it());
        if busy && self.closing != Some(index) {
            self.closing = Some(index);
            cx.notify();
            return;
        }
        // Dropped here: the view closes its session as it goes.
        self.tabs.close(index);
        self.tabs_changed(cx);
    }

    // ---- the palette --------------------------------------------------------

    /// Bring up the box that searches actions, conversations and the front
    /// folder's files; or put it away.
    pub fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus_front = true;
            cx.notify();
            return;
        }
        if !self.started {
            return;
        }
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        self.palette = Some(state);
        // The files of the folder in front, read as it comes up.
        self.palette_files = Rc::new(Vec::new());
        if let (Some(core), Some(root)) = (self.core.clone(), self.front_directory()) {
            let read = core.spawn({
                let core = core.clone();
                async move { core.workspace_files(root).await.unwrap_or_default() }
            });
            cx.spawn(async move |this, cx| {
                let files: Vec<String> = read.await.unwrap_or_default().into_iter().filter(|path| !path.ends_with('/')).take(PALETTE_FILES).collect();
                let _ = this.update(cx, |this, cx| {
                    if this.palette.is_some() {
                        this.palette_files = Rc::new(files);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub fn palette_is_up(&self) -> bool {
        self.palette.is_some()
    }

    /// What the palette offers, section by section: its heading, and for
    /// each line what it says, the key that does the same (if one does),
    /// and what choosing it does.
    pub fn palette_sections(&self) -> Vec<(SharedString, Vec<PaletteLine>)> {
        let line = |label: SharedString, key: Option<Box<dyn Action>>, go: Go| PaletteLine { label, key, go };
        let key = |name: &str, action: Box<dyn Action>| line(self.t(name), Some(action), Go::Key);
        let mut actions = vec![
            key("Folder.sidebar.newConversation", Box::new(keys::NewConversation)),
            key("Folder.sidebar.openFolder", Box::new(keys::OpenFolder)),
            key("SettingsShell.title", Box::new(keys::OpenSettings)),
            key("Folder.chat.terminal.title", Box::new(keys::ToggleTerminal)),
            key("ShortcutSettings.actions.reopen_last_closed_tab.title", Box::new(keys::ReopenTab)),
        ];
        actions.extend([
            line(self.t("Folder.auxPanel.tabs.changes"), None, Go::Side(Side::Changes)),
            line(self.t("Folder.auxPanel.tabs.files"), None, Go::Side(Side::Files)),
            line(self.t("Folder.auxPanel.tabs.commits"), None, Go::Side(Side::Log)),
            line(self.t("Folder.sessionDetails.menuLabel"), None, Go::Side(Side::Details)),
            line(self.t("Folder.conversationCard.importLocalSessions"), None, Go::Import),
            line(self.t("TokenUsage.title"), None, Go::Usage),
            line(self.t("Automations.title"), None, Go::Automations),
            line(self.t("Tasks.title"), None, Go::Tasks),
            line(self.t("Forge.title"), None, Go::Forge),
            line(self.t("Folder.sidebar.newChatAction"), None, Go::Chat),
        ]);
        let folders = self
            .sidebar
            .folders
            .iter()
            .filter(|folder| folder.kind != FolderKind::Chat && !self.sidebar.closed.contains(&folder.id))
            .map(|folder| {
                let name = folder.alias.clone().unwrap_or_else(|| folder.name.clone());
                line(format!("{} · {name}", self.t("Folder.conversationCard.newConversation")).into(), None, Go::NewIn(folder.id))
            })
            .collect();
        let mut conversations: Vec<&DbConversationSummary> = self
            .sidebar
            .conversations
            .iter()
            .filter(|conversation| conversation.parent_id.is_none() && !self.sidebar.closed.contains(&conversation.folder_id))
            .collect();
        conversations.sort_by_key(|conversation| std::cmp::Reverse(conversation.updated_at));
        let conversations = conversations.into_iter().map(|conversation| line(self.title_of(conversation), None, Go::Conversation(conversation.id))).collect();
        let files = self.palette_files.iter().map(|path| line(path.clone().into(), None, Go::File(path.clone()))).collect();
        vec![
            (self.t("Folder.statusBar.quickActions.title"), actions),
            (self.t("Folder.search.tabConversations"), conversations),
            (self.t("Folder.sidebar.newConversation"), folders),
            (self.t("Folder.search.tabFiles"), files),
        ]
    }

    /// Do what the palette's line at this place does, and put the palette away.
    pub fn palette_choose(&mut self, section: usize, row: usize, cx: &mut Context<Self>) {
        let go = self.palette_sections().into_iter().nth(section).and_then(|(_, lines)| lines.into_iter().nth(row)).map(|line| line.go);
        self.palette = None;
        self.focus_front = true;
        match go {
            // The key's own action was sent as the line was chosen.
            Some(Go::Key) | None => {}
            Some(Go::Side(side)) => {
                self.page = Page::Conversations;
                if self.side != Some(side) {
                    match side {
                        Side::Changes => self.toggle_changes(cx),
                        Side::Files => self.toggle_files(cx),
                        Side::Log => self.toggle_log(cx),
                        Side::Details => self.toggle_details(cx),
                    }
                }
            }
            Some(Go::Import) => self.toggle_import_page(cx),
            Some(Go::Chat) => self.new_chat(None, cx),
            Some(Go::Usage) => {
                if self.page != Page::Usage {
                    self.toggle_usage_page(cx);
                }
            }
            Some(Go::Automations) => {
                if self.page != Page::Automations {
                    self.toggle_automations_page(cx);
                }
            }
            Some(Go::Tasks) => {
                if self.page != Page::Tasks {
                    self.toggle_tasks_page(cx);
                }
            }
            Some(Go::Forge) => {
                if self.page != Page::Forge {
                    self.toggle_forge_page(cx);
                }
            }
            Some(Go::Conversation(id)) => self.open_conversation(id, cx),
            Some(Go::NewIn(folder)) => self.new_conversation(folder, None, cx),
            Some(Go::File(path)) => self.show_file(path, cx),
        }
        cx.notify();
    }

    /// Show a file of the front folder (named from the folder's root) in
    /// the files panel, bringing the panel up for it.
    pub fn show_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.page = Page::Conversations;
        if self.side != Some(Side::Files) {
            self.toggle_files(cx);
        }
        // Once the panel is there and looking at the folder.
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(panel) = this.files_panel() {
                        panel.update(cx, |panel, cx| panel.open(&path, cx));
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Show a file named by its whole path: in the files panel when it is
    /// in the front folder, and with whatever the desktop opens it with
    /// when it is somewhere else.
    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let inside = self.front_directory().and_then(|root| path.strip_prefix(&root).ok().map(|inside| inside.to_string_lossy().into_owned()));
        match inside {
            Some(inside) => self.show_file(inside, cx),
            None => cx.open_with_system(&path),
        }
    }

    fn render_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.palette.clone()?;
        let shell = cx.entity().downgrade();
        let (chosen, cancelled) = (shell.clone(), shell.clone());
        let mut palette = Command::new(&state)
            .placeholder(self.t("Folder.search.dialogTitle"))
            .max_h(px(420.))
            .empty({
                let nothing = self.t("Folder.search.noResults");
                move |_, _, cx| div().p_4().text_sm().text_color(cx.theme().muted_foreground).child(nothing.clone())
            })
            .on_confirm(move |at, _, cx| {
                let _ = chosen.update(cx, |this, cx| this.palette_choose(at.section, at.row, cx));
            })
            .on_cancel(move |_, cx| {
                let _ = cancelled.update(cx, |this, cx| {
                    this.palette = None;
                    this.focus_front = true;
                    cx.notify();
                });
            });
        for (heading, lines) in self.palette_sections() {
            let items = lines.into_iter().map(|line| {
                let item = CommandItem::new().label(line.label);
                match line.key {
                    Some(action) => item.action(action),
                    None => item,
                }
            });
            palette = palette.group(CommandGroup::new().label(heading).items(items));
        }
        Some(
            div()
                .id("palette-ground")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .justify_center()
                .items_start()
                .pt_16()
                .bg(cx.theme().background.opacity(0.4))
                // A press beside it puts it away.
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.palette = None;
                    this.focus_front = true;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("palette")
                        .w(px(620.))
                        .max_w_full()
                        .rounded_lg()
                        .bg(cx.theme().popover)
                        .shadow_lg()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(palette),
                )
                .into_any_element(),
        )
    }

    /// Close every tab but this one, or with `None` every tab. One in
    /// which something is under way stays: closing it would cut that off,
    /// and it has its own button to ask with.
    pub fn close_tabs_but(&mut self, keep: Option<usize>, cx: &mut Context<Self>) {
        for index in (0..self.tabs.len()).rev() {
            let busy = self.tabs.tabs()[index].content.as_ref().is_some_and(|view| view.read(cx).ends_a_turn_with_it());
            if Some(index) != keep && !busy {
                self.tabs.close(index);
            }
        }
        self.tabs_changed(cx);
    }

    /// Bring back the tab closed last whose conversation is still there.
    pub fn reopen_tab(&mut self, cx: &mut Context<Self>) {
        while let Some(spec) = self.tabs.take_closed() {
            let listed = |id: &i32| self.sidebar.conversations.iter().any(|conversation| conversation.id == *id);
            if let Some(id) = spec.conversation_id.filter(listed).filter(|_| !self.sidebar.closed.contains(&spec.folder_id)) {
                self.open_conversation(id, cx);
                return;
            }
        }
    }

    /// Put the tab at `from` where the one at `to` is.
    pub fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.tabs.move_to(from, to);
        self.tabs_changed(cx);
    }

    /// After the set of tabs or the one in front changed: give the front
    /// tab its view, tell every view whether it is in front, and store the
    /// set.
    fn tabs_changed(&mut self, cx: &mut Context<Self>) {
        self.closing = None;
        self.focus_front = true;
        self.fill_front_tab_soon(cx);
        self.save_tabs(cx);
        self.sync_side(false, cx);
        self.sync_commands(false, cx);
        cx.notify();
    }

    /// Make the front tab's view as soon as this update is over.
    ///
    /// Not left to the next frame: a window that is covered by another gets
    /// no frames, and a new conversation has a session to open whether or
    /// not anyone can see it yet.
    fn fill_front_tab_soon(&mut self, cx: &mut Context<Self>) {
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.fill_front_tab(window, cx));
            });
        })
        .detach();
    }

    fn fill_front_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(front), Some(core)) = (self.tabs.active(), self.core.clone()) else { return };
        // The one in front; and, laid side by side, every one of them.
        let wanted: Vec<usize> = match self.tiled {
            true => (0..self.tabs.len()).collect(),
            false => vec![front],
        };
        let mut gone = Vec::new();
        for index in wanted {
            if self.tabs.tabs()[index].content.is_some() {
                continue;
            }
            cx.notify();
            let spec = self.tabs.tabs()[index].spec.clone();
            let Some(subject) = self.subject_of(&spec) else {
                // Its conversation or folder is gone.
                gone.push(index);
                continue;
            };
            // Before the settings were read, every agent is offered.
            let choices = match (subject.conversation_id, self.choices.is_empty()) {
                (Some(_), _) => Vec::new(),
                (None, true) => core.agents(),
                (None, false) => self.choices.clone(),
            };
            let catalog = self.catalog.clone();
            let view = cx.new(|cx| ConversationView::new(core.clone(), subject, catalog, choices, window, cx));
            cx.subscribe(&view, Self::on_conversation_event).detach();
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.content = Some(view);
            }
        }
        if !gone.is_empty() {
            for index in gone.into_iter().rev() {
                self.tabs.close(index);
            }
            self.tabs_changed(cx);
            return;
        }
        let Some(front) = self.tabs.active() else { return };
        for (index, tab) in self.tabs.tabs().iter().enumerate() {
            if let Some(view) = &tab.content {
                // On screen: the one in front, or all of them side by side.
                view.update(cx, |view, _| view.set_visible(self.tiled || index == front));
            }
        }
        if std::mem::take(&mut self.focus_front) {
            match self.tabs.tabs().get(front).and_then(|tab| tab.content.clone()) {
                Some(view) => view.update(cx, |view, cx| view.focus(window, cx)),
                None => window.focus(&self.focus, cx),
            }
        }
    }

    /// What a tab's view is to be about, from what the sidebar knows.
    fn subject_of(&self, spec: &TabSpec) -> Option<Subject> {
        let folder = self.sidebar.folders.iter().find(|folder| folder.id == spec.folder_id);
        match spec.conversation_id {
            Some(id) => {
                let summary = self.sidebar.conversations.iter().find(|conversation| conversation.id == id)?;
                Some(Subject {
                    conversation_id: Some(id),
                    folder_id: summary.folder_id,
                    // Where the conversation ran: its own record of that, or its folder.
                    working_dir: summary.origin_cwd.clone().or_else(|| folder.map(|folder| folder.path.clone())),
                    agent: summary.agent_type,
                    external_id: summary.external_id.clone(),
                    title: summary.title.clone(),
                    branch: summary.git_branch.clone(),
                })
            }
            None => {
                let folder = folder?;
                Some(Subject {
                    conversation_id: None,
                    folder_id: folder.id,
                    working_dir: Some(folder.path.clone()),
                    agent: spec.agent,
                    external_id: None,
                    title: None,
                    branch: folder.git_branch.clone(),
                })
            }
        }
    }

    /// Once both the sidebar and the tabs of the last run have loaded:
    /// bring those tabs back, then open what was asked for in the meantime.
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.started || !self.sidebar_loaded {
            return;
        }
        let Some(stored) = self.restore.take() else { return };
        self.started = true;
        // The quick messages, for every composer to offer.
        if let Some(core) = self.core.clone() {
            crate::quick::load(core, cx);
        }
        // The listener was told to start as the core came up, and may be a
        // moment in doing so: asked once it has had that moment.
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            let _ = this.update(cx, |this, cx| this.refresh_companion(cx));
        });
        self._tasks.push(task);
        self.tabs = TabSet::from_opened(stored);
        self.drop_tabs_of_gone_conversations();
        tracing::info!("[native] restored {} tab(s)", self.tabs.len());
        match self.pending_open {
            Some(id) => self.open_conversation(id, cx),
            None => {
                self.fill_front_tab_soon(cx);
                cx.notify();
            }
        }
        if let Some(link) = self.pending_link.take() {
            self.open_link(link, cx);
        }
    }

    /// Show the conversation a `codeg://` link names. Which one that is the
    /// database says, so a link that comes before the core is up is kept
    /// until it is. A link to a conversation that is not there changes
    /// nothing: the window has been brought forward, and that is all.
    pub fn open_link(&mut self, link: String, cx: &mut Context<Self>) {
        let (Some(core), true) = (self.core.clone(), self.started) else {
            self.pending_link = Some(link);
            return;
        };
        let task = cx.spawn(async move |this, cx| {
            let looked_up = core.spawn({
                let core = core.clone();
                async move { core.conversation_of_link(&link).await }
            });
            match looked_up.await.ok().flatten() {
                Some(id) => {
                    let _ = this.update(cx, |this, cx| this.open_conversation(id, cx));
                }
                None => tracing::info!("[native] a link named a conversation that is not here"),
            }
        });
        self._tasks.push(task);
    }

    fn drop_tabs_of_gone_conversations(&mut self) -> bool {
        let known: HashSet<i32> = self.sidebar.conversations.iter().map(|conversation| conversation.id).collect();
        !self.tabs.retain_conversations(|id| known.contains(&id)).is_empty()
    }

    /// Store the tab set. The core refuses a save made against an older
    /// version of the set than it holds; then its version is taken and the
    /// save made again, once.
    fn save_tabs(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        // Not before the last run's tabs are back: that would store an empty set over them.
        if !self.started {
            return;
        }
        if self.saving_tabs {
            self.save_tabs_again = true;
            return;
        }
        self.saving_tabs = true;
        let (items, version) = (self.tabs.to_opened(), self.tabs_version);
        cx.spawn(async move |this, cx| {
            let mut version = version;
            // Tried again when the core holds a newer version of the set
            // (it is taken and the save repeated), and when the database
            // refuses: a tab for a conversation that was created this
            // instant can arrive before the row it points at is visible.
            let mut failure = None;
            for attempt in 0..6 {
                if attempt > 0 {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                }
                let saved = core.spawn({
                    let (core, items) = (core.clone(), items.clone());
                    async move { core.save_tabs(items, version).await }
                });
                match saved.await {
                    Ok(Ok((accepted, current))) => {
                        version = current;
                        failure = None;
                        if accepted {
                            break;
                        }
                    }
                    Ok(Err(error)) => failure = Some(error),
                    Err(_) => break,
                }
            }
            if let Some(error) = failure {
                tracing::warn!("[native] the tabs were not saved: {error}");
            }
            let _ = this.update(cx, |this, cx| {
                this.tabs_version = version;
                this.saving_tabs = false;
                if std::mem::take(&mut this.save_tabs_again) {
                    this.save_tabs(cx);
                }
            });
        })
        .detach();
    }

    /// Turn a conversation's row into a box holding its title, to type a
    /// new one into. Enter keeps it; leaving the box does not.
    pub fn begin_rename(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(summary) = self.sidebar.conversations.iter().find(|conversation| conversation.id == id) else { return };
        let title = summary.title.clone().unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.subscribe(&input, move |this, input, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                let title = input.read(cx).value().to_string();
                this.rename_conversation(id, title, cx);
            }
            // Clicking elsewhere gives the rename up. Not in the first
            // moments, though: the menu the rename was chosen from hands
            // the focus about as it closes.
            InputEvent::Blur => {
                let settled = this.renaming_since.elapsed() > Duration::from_millis(300);
                if settled && this.renaming.as_ref().is_some_and(|(renamed, _)| *renamed == id) {
                    this.renaming = None;
                    cx.notify();
                }
            }
            _ => {}
        })
        .detach();
        self.deleting = None;
        self.renaming = Some((id, input));
        self.renaming_since = Instant::now();
        cx.notify();
    }

    /// Give a conversation a new title. An empty one changes nothing.
    pub fn rename_conversation(&mut self, id: i32, title: String, cx: &mut Context<Self>) {
        self.renaming = None;
        let title = title.trim().to_string();
        if !title.is_empty() {
            self.change(cx, move |core| async move { core.rename_conversation(id, title).await });
        }
        cx.notify();
    }

    pub fn pin_conversation(&mut self, id: i32, pinned: bool, cx: &mut Context<Self>) {
        self.change(cx, move |core| async move { core.pin_conversation(id, pinned).await });
    }

    /// Have a conversation's row ask whether it is really to be deleted.
    pub fn ask_delete(&mut self, id: i32, cx: &mut Context<Self>) {
        self.renaming = None;
        self.deleting = Some(id);
        cx.notify();
    }

    /// Delete a conversation. Its tab goes with it, and so the session in it.
    pub fn delete_conversation(&mut self, id: i32, cx: &mut Context<Self>) {
        self.deleting = None;
        if let Some(index) = self.tabs.of_conversation(id) {
            self.tabs.close(index);
            self.tabs_changed(cx);
        }
        self.change(cx, move |core| async move { core.delete_conversation(id).await });
        cx.notify();
    }

    /// Run a change to what is stored, and read the list again after it:
    /// not every change is told by an event of the core's.
    fn change<F>(&mut self, cx: &mut Context<Self>, call: impl FnOnce(Arc<Core>) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        self.change_and_say(None, cx, call);
    }

    /// The same, with something to say once it is done.
    fn change_and_say<F>(&mut self, done_word: Option<SharedString>, cx: &mut Context<Self>, call: impl FnOnce(Arc<Core>) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(core) = self.core.clone() else { return };
        let done = core.spawn(call(core.clone()));
        cx.spawn(async move |this, cx| {
            let failure = match done.await {
                Ok(Ok(())) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(word) = done_word {
                            this.say(Said::Done, word, cx);
                        }
                        this.reload_sidebar(cx);
                    });
                    return;
                }
                Ok(Err(error)) => error,
                Err(error) => error.to_string(),
            };
            tracing::warn!("[native] a change to what is stored failed: {failure}");
            let _ = this.update(cx, |this, cx| this.say(Said::Failed, failure, cx));
        })
        .detach();
    }

    // ---- the companion's service ------------------------------------------

    /// How the companion's service stood when last asked.
    pub fn companion(&self) -> Option<&crate::core::Companion> {
        self.companion.as_ref()
    }

    /// Ask how the companion's service stands.
    pub fn refresh_companion(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        cx.spawn(async move |this, cx| {
            let asked = core.spawn({
                let core = core.clone();
                async move { core.companion().await }
            });
            let Ok(status) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.companion.as_ref() != Some(&status) {
                    tracing::info!("[native] companion service {:?} sessions={}", status.state, status.sessions);
                    this.companion = Some(status);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Start the listener again, and say how that went.
    pub fn start_companion(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        cx.spawn(async move |this, cx| {
            let started = core.spawn({
                let core = core.clone();
                async move { core.start_companion().await }
            });
            let result = started.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.say(Said::Failed, this.catalog.tf("Folder.statusBar.mcp.actionFailed", &[("message", error.as_str().into())]), cx);
                }
                this.refresh_companion(cx);
            });
        })
        .detach();
    }

    /// The lines of the companion's menu: what it is and how it stands,
    /// then what is known of it.
    pub fn companion_lines(&self) -> Vec<String> {
        use crate::core::CompanionState;
        let t = |key: &str| self.catalog.t(&format!("Folder.statusBar.mcp.{key}"));
        let Some(status) = &self.companion else {
            return vec![format!("{} · {}", t("title"), t("state.unknown"))];
        };
        let key = match status.state {
            CompanionState::Running => "running",
            CompanionState::Stopped => "stopped",
            CompanionState::Disabled => "disabled",
            CompanionState::Missing => "unavailable",
        };
        let mut lines = vec![format!("{} · {}", t("title"), t(&format!("state.{key}"))), t(&format!("hint.{key}")).to_string()];
        if !status.socket.is_empty() {
            lines.push(format!("{}  {}", t("socketPath"), status.socket));
        }
        lines.push(format!("{}  {}", t("binary"), status.program.clone().unwrap_or_else(|| t("binaryMissing").to_string())));
        lines.push(format!("{}  {}", t("sessions"), status.sessions));
        lines.push(format!("{}  {}", t("activeDelegations"), status.delegations));
        lines.push(format!("{}  {}", t("depthLimit"), status.depth_limit));
        if let Some(error) = &status.last_error {
            lines.push(self.catalog.tf("Folder.statusBar.mcp.lastError", &[("message", error.as_str().into())]));
        }
        lines
    }

    // ---- things said in passing -------------------------------------------

    /// Say something over the corner of the window, where it stays a few
    /// seconds and goes: that a thing was done, or that it failed and why.
    /// What has to be acted on is not said this way.
    pub fn say(&mut self, kind: Said, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text: SharedString = text.into();
        tracing::info!("[native] said kind={kind:?}");
        self.said.push((kind, text.clone()));
        if self.said.len() > Self::SAID_KEPT {
            self.said.remove(0);
        }
        // Once this update is over: the window is not to be had inside it.
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let note = match kind {
                    Said::Note => Notification::info(text),
                    Said::Done => Notification::success(text),
                    Said::Failed => Notification::error(text),
                };
                // Over the sidebar's list, clear of the buttons at its foot and
                // no wider than it: the corner with the least to press under it
                // (the top right has the conversation's buttons, the bottom
                // right the one that sends). Set on the theme, which is where
                // the toolkit keeps it; only when it is not so already, since
                // touching the theme draws everything again.
                let place = &Theme::global(cx).notification;
                if (place.margins.bottom, place.margins.left, place.width) != (Self::SAID_OVER, Self::SAID_IN, Self::SAID_WIDE) {
                    let place = &mut Theme::global_mut(cx).notification;
                    (place.margins.bottom, place.margins.left, place.width) = (Self::SAID_OVER, Self::SAID_IN, Self::SAID_WIDE);
                }
                // In the window only: what the desktop is told is told on purpose (`notify.rs`).
                window.push_notification(note.delivery(NotificationDelivery::InApp).placement(Anchor::BottomLeft), cx);
            });
        });
        cx.notify();
    }

    const SAID_KEPT: usize = 20;
    /// How far over the window's lower edge a thing said stands: over the
    /// status bar and the buttons at the sidebar's foot.
    const SAID_OVER: Pixels = px(84.);
    const SAID_IN: Pixels = px(10.);
    /// As wide as fits in the sidebar at the width it starts with.
    const SAID_WIDE: Pixels = px(280.);

    /// What was said in passing, oldest first (the last few).
    pub fn said(&self) -> Vec<(Said, String)> {
        self.said.iter().map(|(kind, text)| (*kind, text.to_string())).collect()
    }

    // ---- folders -----------------------------------------------------------

    /// Turn a folder's row into a box holding its alias, to type another
    /// into. Enter keeps it (an empty one takes the alias away); leaving
    /// the box does not.
    pub fn begin_alias(&mut self, folder: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.sidebar.folders.iter().find(|detail| detail.id == folder) else { return };
        let (alias, placeholder) = (detail.alias.clone().unwrap_or_default(), self.t("Folder.sidebar.folderHeaderMenu.setAliasPlaceholder"));
        let input = cx.new(|cx| InputState::new(window, cx).default_value(alias).placeholder(placeholder));
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.subscribe(&input, move |this, input, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                let alias = input.read(cx).value().to_string();
                this.set_alias(folder, alias, cx);
            }
            // As with a conversation's title: not in the first moments,
            // while the menu hands the focus about as it closes.
            InputEvent::Blur => {
                let settled = this.renaming_since.elapsed() > Duration::from_millis(300);
                if settled && this.aliasing.as_ref().is_some_and(|(aliased, _)| *aliased == folder) {
                    this.aliasing = None;
                    cx.notify();
                }
            }
            _ => {}
        })
        .detach();
        self.aliasing = Some((folder, input));
        self.renaming_since = Instant::now();
        cx.notify();
    }

    /// Give a folder an alias, or with an empty one take it away.
    pub fn set_alias(&mut self, folder: i32, alias: String, cx: &mut Context<Self>) {
        self.aliasing = None;
        let alias = Some(alias.trim().to_string()).filter(|alias| !alias.is_empty());
        self.change(cx, move |core| async move { core.set_folder_alias(folder, alias).await });
        cx.notify();
    }

    // ---- the keys ----------------------------------------------------------

    /// The action a new chord is being pressed for, if one is.
    pub fn recording(&self) -> Option<&'static str> {
        self.recording
    }

    /// Wait for a chord for the action `id`: the next one pressed is its.
    /// Asked again for the same action, the waiting is given up.
    pub fn record_shortcut(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording == Some(id) {
            self.recording = None;
        } else {
            self.recording = Some(id);
            window.focus(&self.record_focus, cx);
        }
        cx.notify();
    }

    /// A key came down while a chord was waited for: Escape gives up; a
    /// chord that is free is the action's from now on; one that is not is
    /// said to be taken, or unfit, and the waiting goes on.
    fn key_recorded(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        let Some(id) = self.recording else { return };
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.recording = None;
            cx.notify();
            return;
        }
        let chosen = keys::chosen(cx);
        match keys::free_for(id, &keystroke.unparse(), &chosen) {
            Ok(chord) => {
                self.recording = None;
                self.set_shortcut(id, Some(chord), cx);
            }
            Err(keys::Taken::Unfit) => self.say(Said::Failed, self.t("ShortcutSettings.toasts.invalid"), cx),
            Err(keys::Taken::By(name)) => {
                let said = self.catalog.tf("ShortcutSettings.toasts.conflict", &[("title", self.t(name).as_ref().into())]);
                self.say(Said::Failed, said, cx);
            }
        }
        cx.notify();
    }

    /// Give an action a chord in place of what it has, or with `None` its
    /// defaults back; bound at once, and stored.
    pub fn set_shortcut(&mut self, id: &'static str, chord: Option<String>, cx: &mut Context<Self>) {
        let mut chosen = keys::chosen(cx);
        let word = if chord.is_some() { "ShortcutSettings.toasts.updated" } else { "ShortcutSettings.toasts.reset" };
        match chord {
            Some(chord) => chosen.insert(id.to_string(), vec![chord]),
            None => chosen.remove(id),
        };
        self.store_shortcuts(chosen, word, cx);
    }

    /// Every action back to the chords it came with.
    pub fn reset_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        self.store_shortcuts(keys::Chosen::new(), "ShortcutSettings.toasts.reset", cx);
    }

    fn store_shortcuts(&mut self, chosen: keys::Chosen, word: &'static str, cx: &mut Context<Self>) {
        keys::apply(chosen.clone(), cx);
        if let Some(core) = self.core.clone() {
            let stored = core.clone();
            drop(core.in_order(async move { stored.set_shortcuts(&chosen).await }));
        }
        self.say(Said::Done, self.t(word), cx);
        cx.notify();
    }

    // ---- the arrangement of the list: groups, order, colours ----------------

    /// Show a box for a group's name: a new group's (with a folder, that
    /// folder goes into it once it is made), or one there is, to rename it.
    /// Enter keeps the name; leaving the box does not.
    pub fn begin_group_name(&mut self, named: GroupNamed, window: &mut Window, cx: &mut Context<Self>) {
        let now = match named {
            GroupNamed::Renamed(id) => self.sidebar.groups.iter().find(|group| group.id == id).map(|group| group.name.clone()).unwrap_or_default(),
            GroupNamed::New { .. } => String::new(),
        };
        let placeholder = self.t("Folder.sidebar.folderGroup.namePlaceholder");
        let input = cx.new(|cx| InputState::new(window, cx).default_value(now).placeholder(placeholder));
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.subscribe(&input, move |this, input, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                let name = input.read(cx).value().to_string();
                this.name_group(name, cx);
            }
            // As with a folder's alias: not while the menu that led here
            // hands the focus about as it closes.
            InputEvent::Blur => {
                let settled = this.renaming_since.elapsed() > Duration::from_millis(300);
                if settled && this.naming_group.as_ref().is_some_and(|(of, _)| *of == named) {
                    this.naming_group = None;
                    this.rebuild_rows();
                    cx.notify();
                }
            }
            _ => {}
        })
        .detach();
        self.naming_group = Some((named, input));
        self.removing_group = None;
        self.renaming_since = Instant::now();
        cx.notify();
    }

    /// The group that is being named, if one is.
    pub fn naming_group(&self) -> Option<GroupNamed> {
        self.naming_group.as_ref().map(|(named, _)| *named)
    }

    /// Keep the name typed for the group being named: make the group (and
    /// put the folder it was made for into it), or rename the one there is.
    /// An empty name is the core's to refuse, and what it says is said.
    pub fn name_group(&mut self, name: String, cx: &mut Context<Self>) {
        let Some((named, _)) = self.naming_group.take() else { return };
        match named {
            GroupNamed::Renamed(id) => {
                let failed = "Folder.sidebar.toasts.updateGroupFailed";
                self.arrange(failed, cx, move |core| async move { core.update_folder_group(id, Some(name), None).await });
            }
            GroupNamed::New { folder } => {
                let failed = "Folder.sidebar.toasts.createGroupFailed";
                self.arrange(failed, cx, move |core| async move {
                    let group = core.create_folder_group(name).await?;
                    match folder {
                        Some(folder) => core.set_folder_group(folder, Some(group)).await,
                        None => Ok(()),
                    }
                });
            }
        }
        cx.notify();
    }

    /// Put a folder in a group, or with `None` outside any.
    pub fn move_to_group(&mut self, folder: i32, group: Option<i32>, cx: &mut Context<Self>) {
        let failed = "Folder.sidebar.toasts.moveToGroupFailed";
        self.arrange(failed, cx, move |core| async move { core.set_folder_group(folder, group).await });
    }

    /// The colour a folder's name is drawn in (`inherit` for none of its own).
    pub fn set_folder_colour(&mut self, folder: i32, colour: &'static str, cx: &mut Context<Self>) {
        let failed = "Folder.sidebar.toasts.changeFolderColorFailed";
        self.arrange(failed, cx, move |core| async move { core.set_folder_colour(folder, colour.to_string()).await });
    }

    pub fn set_group_colour(&mut self, group: i32, colour: &'static str, cx: &mut Context<Self>) {
        let failed = "Folder.sidebar.toasts.updateGroupFailed";
        self.arrange(failed, cx, move |core| async move { core.update_folder_group(group, None, Some(colour.to_string())).await });
    }

    /// Ask, on the group's row, whether it is really to be removed.
    pub fn ask_to_remove_group(&mut self, group: i32, cx: &mut Context<Self>) {
        self.removing_group = Some(group);
        self.naming_group = None;
        cx.notify();
    }

    pub fn keep_group(&mut self, cx: &mut Context<Self>) {
        self.removing_group = None;
        cx.notify();
    }

    /// Remove a group that was asked about. Its folders stay, outside any group.
    pub fn remove_group(&mut self, group: i32, cx: &mut Context<Self>) {
        if self.removing_group.take() != Some(group) {
            return;
        }
        self.collapsed_groups.remove(&group);
        let failed = "Folder.sidebar.toasts.deleteGroupFailed";
        self.arrange(failed, cx, move |core| async move { core.delete_folder_group(group).await });
        cx.notify();
    }

    /// Fold a group's folders away, or show them again.
    pub fn toggle_group(&mut self, group: i32, cx: &mut Context<Self>) {
        if !self.collapsed_groups.remove(&group) {
            self.collapsed_groups.insert(group);
        }
        self.rebuild_rows();
        cx.notify();
    }

    /// Move a folder or a group one place up or down among what it stands
    /// with, and have the core write the whole order down.
    pub fn move_in_list(&mut self, what: crate::groups::Moved, earlier: bool, cx: &mut Context<Self>) {
        let on_the_list = self.on_the_list();
        let top = crate::groups::arrange(&self.sidebar.folders, &self.sidebar.groups, |folder| on_the_list.contains(&folder.id));
        let Some(moved) = crate::groups::moved(&top, &self.sidebar.folders, &self.sidebar.groups, what, earlier) else { return };
        let entries = crate::groups::entries(&moved, &self.sidebar.folders, &self.sidebar.groups);
        let failed = "Folder.sidebar.toasts.moveToGroupFailed";
        self.arrange(failed, cx, move |core| async move { core.arrange_folders(entries).await });
    }

    /// The folders that have a row in the list: not the hidden ones behind
    /// conversations that belong to no folder, nor the ones taken off it.
    fn on_the_list(&self) -> HashSet<i32> {
        self.sidebar.folders.iter().filter(|folder| folder.kind != FolderKind::Chat && !self.sidebar.closed.contains(&folder.id)).map(|folder| folder.id).collect()
    }

    /// Change the list's arrangement through the core and read the list
    /// again; when the core refuses, say why, in the catalog's words (by
    /// their key) for what was being done.
    fn arrange<F>(&mut self, failed: &'static str, cx: &mut Context<Self>, change: impl FnOnce(Arc<Core>) -> F + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(core) = self.core.clone() else { return };
        let changed = core.spawn(change(core.clone()));
        cx.spawn(async move |this, cx| {
            let changed = changed.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = changed {
                    // The catalog's words for it end in a place for the reason.
                    let said = this.catalog.tf(failed, &[("message", error.as_str().into())]);
                    this.say(Said::Failed, said, cx);
                }
                this.reload_sidebar(cx);
            });
        })
        .detach();
    }

    /// The agent new conversations in the folder start with; `None` leaves
    /// it to the default.
    pub fn set_default_agent(&mut self, folder: i32, agent: Option<AgentType>, cx: &mut Context<Self>) {
        self.change(cx, move |core| async move { core.set_folder_default_agent(folder, agent).await });
    }

    /// Take a folder off the list, and its tabs with it. Its conversations
    /// are kept: they are back when the folder is opened again. Not while
    /// one of them is working, which closing its tab would cut off.
    pub fn remove_folder(&mut self, folder: i32, cx: &mut Context<Self>) {
        let of_folder: Vec<usize> =
            self.tabs.tabs().iter().enumerate().filter(|(_, tab)| tab.spec.folder_id == folder).map(|(index, _)| index).collect();
        let busy = of_folder.iter().any(|index| self.tabs.tabs()[*index].content.as_ref().is_some_and(|view| view.read(cx).ends_a_turn_with_it()));
        if busy {
            self.say(Said::Note, self.t("Folder.chat.messageList.forkBusy"), cx);
            return;
        }
        for index in of_folder.into_iter().rev() {
            self.tabs.close(index);
        }
        self.tabs_changed(cx);
        let name = self.sidebar.folders.iter().find(|detail| detail.id == folder).map(|detail| detail.alias.clone().unwrap_or_else(|| detail.name.clone()));
        let word = name.map(|name| self.catalog.tf("Folder.sidebar.toasts.folderRemoved", &[("name", name.as_str().into())]).into());
        self.change_and_say(word, cx, move |core| async move { core.remove_folder(folder).await });
        cx.notify();
    }

    /// Open a file or directory in Visual Studio Code; why not is said.
    pub fn open_in_code(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        let opened = core.spawn({
            let core = core.clone();
            async move { core.open_in_code(path).await }
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Err(error)) = opened.await {
                let _ = this.update(cx, |this, cx| this.say(Said::Failed, format!("{}: {error}", this.t("Folder.fileTreeTab.toasts.openInCodeFailed")), cx));
            }
        })
        .detach();
    }

    // ---- a folder's commands ----------------------------------------------

    /// The commands kept for the folder in front: `(name, command line)`.
    pub fn folder_commands(&self) -> Vec<(String, String)> {
        self.commands.1.iter().map(|(_, name, command)| (name.clone(), command.clone())).collect()
    }

    /// Read the commands of the folder in front, when it is another folder
    /// than the one they were last read for, or when told they changed.
    fn sync_commands(&mut self, changed: bool, cx: &mut Context<Self>) {
        let folder = self.tabs.active_tab().map(|tab| tab.spec.folder_id);
        if folder == self.commands.0 && !changed {
            return;
        }
        self.commands = (folder, Vec::new());
        let (Some(core), Some(folder)) = (self.core.clone(), folder) else {
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.folder_commands(folder).await }
            });
            let Ok(Ok(commands)) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.commands.0 == Some(folder) {
                    tracing::info!("[native] folder commands={}", commands.len());
                    this.commands.1 = commands;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Run a command in a terminal of its own, started in the home
    /// directory: an agent's interactive setup, which wants one.
    pub fn run_in_terminal(&mut self, command: String, cx: &mut Context<Self>) {
        let home = dirs::home_dir().map(|home| home.to_string_lossy().to_string()).unwrap_or_else(|| "/".into());
        let before = self.terminals.len();
        self.new_terminal_in(home, None, cx);
        if self.terminals.len() > before {
            if let Some(terminal) = self.terminals.last() {
                terminal.update(cx, |terminal, _| terminal.type_text(&format!("{command}\r")));
            }
        }
    }

    /// Run one of the folder's commands: in a terminal of its own, started
    /// in the folder.
    pub fn run_command(&mut self, index: usize, cx: &mut Context<Self>) {
        self.run_command_in(index, None, cx);
    }

    /// The same, in a shell other than the user's own when one is named.
    pub fn run_command_in(&mut self, index: usize, shell: Option<String>, cx: &mut Context<Self>) {
        let Some((_, _, command)) = self.commands.1.get(index).cloned() else { return };
        let Some(directory) = self.front_directory() else { return };
        let before = self.terminals.len();
        self.new_terminal_in(directory, shell, cx);
        if self.terminals.len() > before {
            if let Some(terminal) = self.terminals.last() {
                // Typed, as from the keyboard: the shell reads it when it is up.
                terminal.update(cx, |terminal, _| terminal.type_text(&format!("{command}\r")));
            }
        }
    }

    /// Show the boxes a command is added with, or put them away.
    pub fn toggle_adding_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding_command.take().is_some() || self.commands.0.is_none() {
            cx.notify();
            return;
        }
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(self.t("Folder.commandDropdown.manageDialog.nameLabel")));
        let command = cx.new(|cx| InputState::new(window, cx).placeholder(self.t("Folder.commandDropdown.manageDialog.commandLabel")));
        name.update(cx, |state, cx| state.focus(window, cx));
        cx.subscribe(&command, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.add_command(cx);
            }
        })
        .detach();
        self.adding_command = Some((name, command));
        cx.notify();
    }

    pub fn is_adding_command(&self) -> bool {
        self.adding_command.is_some()
    }

    /// Keep what the boxes hold as a command of the folder in front. A
    /// command with nothing to run is not kept; one with no name is named
    /// after what it runs.
    pub fn add_command(&mut self, cx: &mut Context<Self>) {
        let (Some((name, command)), Some(folder), Some(core)) = (self.adding_command.take(), self.commands.0, self.core.clone()) else { return };
        let (name, command) = (name.read(cx).value().trim().to_string(), command.read(cx).value().trim().to_string());
        if command.is_empty() {
            cx.notify();
            return;
        }
        let name = if name.is_empty() { command.clone() } else { name };
        self.change_commands(cx, move || async move { core.add_folder_command(folder, name, command).await });
    }

    /// Forget one of the folder's commands.
    pub fn delete_command(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some((id, ..)), Some(core)) = (self.commands.1.get(index).cloned(), self.core.clone()) else { return };
        self.change_commands(cx, move || async move { core.delete_folder_command(id).await });
    }

    fn change_commands<F>(&mut self, cx: &mut Context<Self>, run: impl FnOnce() -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(core) = self.core.clone() else { return };
        let done = core.spawn(run());
        cx.spawn(async move |this, cx| {
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.say(Said::Failed, format!("{}: {error}", this.t("Folder.commandDropdown.manageDialog.saveFailed")), cx);
                }
                this.sync_commands(true, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The companion's service in the status bar: a dot for how it
    /// stands, and a menu with what is known of it.
    fn render_companion(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::core::CompanionState;
        let theme = cx.theme();
        let colour = match self.companion.as_ref().map(|status| status.state) {
            Some(CompanionState::Running) => theme.success,
            Some(CompanionState::Stopped) => theme.danger,
            Some(CompanionState::Missing) => theme.warning,
            Some(CompanionState::Disabled) | None => theme.muted_foreground,
        };
        let shell = cx.entity().downgrade();
        let lines = self.companion_lines();
        let can_start = self.companion.as_ref().is_some_and(|status| status.state == CompanionState::Stopped && status.can_start);
        let (start, refresh, settings) =
            (self.t("Folder.statusBar.mcp.start"), self.t("Folder.statusBar.mcp.refresh"), self.t("Folder.statusBar.mcp.openSettings"));
        h_flex()
            .id("companion")
            .test_support()
            .items_center()
            .gap_1()
            // Asked again as the mouse comes over it, so that the menu says how it is now.
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if *over {
                    this.refresh_companion(cx);
                }
            }))
            .child(div().flex_none().size_1p5().rounded_full().bg(colour))
            .child(Button::new("companion-button").ghost().xsmall().label("codeg-mcp").dropdown_menu(move |mut menu, _, _| {
                for line in &lines {
                    menu = menu.label(line.clone());
                }
                menu = menu.separator();
                if can_start {
                    let shell = shell.clone();
                    menu = menu.item(PopupMenuItem::new(start.clone()).on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |this, cx| this.start_companion(cx));
                    }));
                }
                let to_refresh = shell.clone();
                menu = menu.item(PopupMenuItem::new(refresh.clone()).on_click(move |_, _, cx| {
                    let _ = to_refresh.update(cx, |this, cx| this.refresh_companion(cx));
                }));
                let to_settings = shell.clone();
                menu.item(PopupMenuItem::new(settings.clone()).on_click(move |_, _, cx| {
                    let _ = to_settings.update(cx, |this, cx| this.show_settings(Section::Collaboration, cx));
                }))
            }))
    }

    /// Over the status bar while a command is being added.
    fn render_adding_command(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, command) = self.adding_command.as_ref()?;
        Some(
            h_flex()
                .flex_none()
                .px_3()
                .py_1()
                .gap_2()
                .items_center()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(self.t("Folder.commandDropdown.addCommand")))
                .child(div().id("command-name").test_support().w_40().child(Input::new(name).small()))
                .child(div().id("command-line").test_support().flex_1().min_w_0().child(Input::new(command).small()))
                .child(div().id("command-save").test_support().child(
                    Button::new("command-save-button")
                        .primary()
                        .xsmall()
                        .label(self.t("Folder.conversationCard.save"))
                        .on_click(cx.listener(|this, _, _, cx| this.add_command(cx))),
                ))
                .child(Button::new("command-cancel").ghost().xsmall().label(self.t("Folder.conversationCard.cancel")).on_click(cx.listener(|this, _, _, cx| {
                    this.adding_command = None;
                    cx.notify();
                })))
                .into_any_element(),
        )
    }

    /// Start a conversation that belongs to no folder, with `agent` or the
    /// first of those offered, and show it.
    pub fn new_chat(&mut self, agent: Option<AgentType>, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        let agent = agent.or(self.choices.first().copied()).unwrap_or(AgentType::ClaudeCode);
        cx.spawn(async move |this, cx| {
            let made = core.spawn({
                let core = core.clone();
                async move { core.new_chat(agent).await }
            });
            let result = made.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| match result {
                Ok(id) => {
                    // Shown once the list has its row.
                    this.pending_open = Some(id);
                    this.reload_sidebar(cx);
                }
                Err(error) => this.say(Said::Failed, error, cx),
            });
        })
        .detach();
    }

    /// The tags there are: `(id, name)`, in their own order.
    pub fn tags(&self) -> Vec<(i32, String)> {
        self.sidebar.tags.iter().map(|tag| (tag.id, tag.name.clone())).collect()
    }

    /// The tag only whose conversations are listed, if the list is narrowed to one.
    pub fn tag_filter(&self) -> Option<i32> {
        self.tag_filter
    }

    /// List only the conversations with this tag; asked for the tag that
    /// is in force already, or for none, list them all again.
    pub fn filter_by_tag(&mut self, tag: Option<i32>, cx: &mut Context<Self>) {
        self.tag_filter = tag.filter(|tag| self.tag_filter != Some(*tag));
        self.rebuild_rows();
        cx.notify();
    }

    /// Give a conversation a tag, or take it off it.
    pub fn set_tag(&mut self, conversation: i32, tag: i32, on: bool, cx: &mut Context<Self>) {
        self.change(cx, move |core| async move { core.set_tag(conversation, tag, on).await });
    }

    /// Turn a conversation's row into a box for the name of a new tag,
    /// which the conversation is then given. Enter makes it; leaving the
    /// box does not.
    pub fn begin_tag(&mut self, conversation: i32, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(self.t("ConversationTags.form.createTitle")));
        input.update(cx, |state, cx| state.focus(window, cx));
        cx.subscribe(&input, move |this, input, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => {
                let name = input.read(cx).value().to_string();
                this.create_tag(conversation, name, cx);
            }
            InputEvent::Blur => {
                let settled = this.renaming_since.elapsed() > Duration::from_millis(300);
                if settled && this.tagging.as_ref().is_some_and(|(tagged, _)| *tagged == conversation) {
                    this.tagging = None;
                    cx.notify();
                }
            }
            _ => {}
        })
        .detach();
        self.renaming = None;
        self.deleting = None;
        self.tagging = Some((conversation, input));
        self.renaming_since = Instant::now();
        cx.notify();
    }

    /// Make a tag of this name and give it to the conversation. A name
    /// that is taken gives the conversation the tag that has it.
    pub fn create_tag(&mut self, conversation: i32, name: String, cx: &mut Context<Self>) {
        self.tagging = None;
        let name = name.trim().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        if let Some(existing) = self.sidebar.tags.iter().find(|tag| tag.name == name && tag.folder.is_none()).map(|tag| tag.id) {
            self.set_tag(conversation, existing, true, cx);
            return;
        }
        // The next colour round the wheel.
        let colour = TAG_COLOURS[self.sidebar.tags.len() % TAG_COLOURS.len()].to_string();
        self.change(cx, move |core| async move {
            let tag = core.create_tag(name, colour).await?;
            core.set_tag(conversation, tag, true).await
        });
        cx.notify();
    }

    /// Delete a tag: it comes off every conversation that has it.
    pub fn delete_tag(&mut self, tag: i32, cx: &mut Context<Self>) {
        if self.tag_filter == Some(tag) {
            self.tag_filter = None;
        }
        self.change(cx, move |core| async move { core.delete_tag(tag).await });
    }

    /// Under the search box, once there are tags: one chip to a tag, to
    /// list only what has it.
    fn render_tags(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.sidebar.tags.is_empty() {
            return None;
        }
        let delete = self.t("Folder.conversationCard.delete");
        let shell = cx.entity().downgrade();
        let chips = self.sidebar.tags.iter().enumerate().map(|(index, tag)| {
            let (id, on) = (tag.id, self.tag_filter == Some(tag.id));
            let (delete, shell) = (delete.clone(), shell.clone());
            h_flex()
                .id(("tag", index))
                .test_support()
                .flex_none()
                .px_2()
                .gap_1()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(if on { cx.theme().primary } else { cx.theme().border })
                .when(on, |chip| chip.bg(cx.theme().accent))
                .text_xs()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.filter_by_tag(Some(id), cx)))
                .child(div().size_2().rounded_full().bg(tag_colour(&tag.colour)))
                .child(tag.name.clone())
                .context_menu(move |menu, _, _| {
                    let shell = shell.clone();
                    menu.item(PopupMenuItem::new(delete.clone()).on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |this, cx| this.delete_tag(id, cx));
                    }))
                })
        });
        Some(h_flex().id("tags").flex_none().px_2().pb_1().gap_1().flex_wrap().children(chips).into_any_element())
    }

    /// Say that a conversation is done with, or that it is not after all.
    pub fn set_conversation_done(&mut self, id: i32, done: bool, cx: &mut Context<Self>) {
        let status = if done { "completed" } else { "pending_review" };
        self.change(cx, move |core| async move { core.set_conversation_status(id, status).await });
    }

    /// Ask for a directory and add it to the folders.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.open_folder(path, cx));
                }
            }
        })
        .detach();
    }

    /// Show the form a repository is cloned from, or put it away.
    pub fn toggle_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloning.take().is_some() {
            cx.notify();
            return;
        }
        let url = cx.new(|cx| InputState::new(window, cx).placeholder(self.t("Folder.cloneDialog.repositoryUrlPlaceholder")));
        url.update(cx, |state, cx| state.focus(window, cx));
        // Beside the folder worked in last; failing that, at home.
        let beside = self.sidebar.folders.iter().filter(|folder| folder.kind != FolderKind::Chat).max_by_key(|folder| folder.last_opened_at);
        let parent = beside
            .and_then(|folder| std::path::Path::new(&folder.path).parent().map(std::path::Path::to_path_buf))
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"));
        self.cloning = Some(Cloning { url, parent, busy: false, failure: None, asking: None, _asking: None });
        cx.notify();
    }

    pub fn is_cloning(&self) -> bool {
        self.cloning.is_some()
    }

    /// The directory the clone will be made in, and the one it will be:
    /// the second only once the address names a repository.
    pub fn clone_target(&self, cx: &App) -> Option<(PathBuf, Option<PathBuf>)> {
        let cloning = self.cloning.as_ref()?;
        let name = repository_name(&cloning.url.read(cx).value());
        Some((cloning.parent.clone(), name.map(|name| cloning.parent.join(name))))
    }

    /// Make the clone somewhere else.
    pub fn set_clone_parent(&mut self, parent: PathBuf, cx: &mut Context<Self>) {
        if let Some(cloning) = self.cloning.as_mut() {
            cloning.parent = parent;
            cx.notify();
        }
    }

    fn choose_clone_parent(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.set_clone_parent(path, cx));
                }
            }
        })
        .detach();
    }

    /// Clone what the form names, and add the clone to the folders.
    pub fn clone_repository(&mut self, cx: &mut Context<Self>) {
        self.clone_as(None, false, cx);
    }

    /// The form asking who is at the keyboard for a clone, while one is up.
    pub fn clone_asking(&self) -> Option<Entity<crate::credentials::CredentialsView>> {
        self.cloning.as_ref().and_then(|cloning| cloning.asking.clone())
    }

    /// The same, with a name and password for this once (kept as an account
    /// afterwards if `keep` is set and the server took them). A server that
    /// will not hand the repository over without knowing who is asking gets
    /// a form put under the address, and what the form gives comes back
    /// through here.
    fn clone_as(&mut self, credentials: Option<crate::credentials::Credentials>, keep: bool, cx: &mut Context<Self>) {
        use crate::credentials::{CredentialsEvent, CredentialsView, Refused};
        let Some(core) = self.core.clone() else { return };
        let Some((_, Some(target))) = self.clone_target(cx) else { return };
        let Some(cloning) = self.cloning.as_mut().filter(|cloning| !cloning.busy) else { return };
        let url = cloning.url.read(cx).value().trim().to_string();
        cloning.busy = true;
        cloning.failure = None;
        let tried = credentials.is_some() || cloning.asking.is_some();
        let into = target.to_string_lossy().into_owned();
        let (window, catalog) = (self.window, self.catalog.clone());
        cx.spawn(async move |this, cx| {
            let cloned = core.spawn({
                let (core, url, credentials) = (core.clone(), url.clone(), credentials.clone());
                async move { core.git_clone(url, into, credentials).await }
            });
            let result = cloned.await.unwrap_or_else(|error| Err(Refused::plainly(error.to_string())));
            // Credentials are wanting, nobody has been asked, and it is a
            // server a password is any use on: the form.
            let server = match &result {
                Err(refused) if refused.wants_credentials && !tried => crate::credentials::server_of(&url),
                _ => None,
            };
            if let Some(server) = server {
                let _ = window.update(cx, |_, window, cx| {
                    let form = cx.new(|cx| CredentialsView::new(core.clone(), catalog.clone(), server, window, cx));
                    let _ = this.update(cx, |this, cx| {
                        let asking = cx.subscribe(&form, |this, form, event: &CredentialsEvent, cx| match event {
                            CredentialsEvent::Entered { credentials, keep } => {
                                form.update(cx, |form, cx| form.wait(cx));
                                this.clone_as(credentials.clone(), *keep, cx);
                            }
                            CredentialsEvent::Cancelled => {
                                if let Some(cloning) = this.cloning.as_mut() {
                                    cloning.asking = None;
                                    cloning._asking = None;
                                }
                                cx.notify();
                            }
                        });
                        if let Some(cloning) = this.cloning.as_mut() {
                            cloning.busy = false;
                            cloning.asking = Some(form);
                            cloning._asking = Some(asking);
                        }
                        cx.notify();
                    });
                });
                return;
            }
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    tracing::info!("[native] repository cloned");
                    // The name and password worked and are to be kept: as an
                    // account for that server, from which later calls take them.
                    if let (true, Some(given), Some(server)) = (keep, credentials, crate::credentials::server_of(&url)) {
                        drop(core.spawn({
                            let core = core.clone();
                            async move {
                                let kept = core.add_account(crate::accounts::Kind::Plain, server, given.username, given.password).await;
                                tracing::info!("[native] credentials kept as an account: {}", kept.is_ok());
                            }
                        }));
                    }
                    this.cloning = None;
                    this.open_folder(target, cx);
                }
                Err(refused) => {
                    if let Some(cloning) = this.cloning.as_mut() {
                        cloning.busy = false;
                        match (&cloning.asking, refused.wants_credentials) {
                            // Still not who the server wants: the form says so, and stays.
                            (Some(form), true) => form.update(cx, |form, cx| form.refuse(cx)),
                            _ => {
                                cloning.asking = None;
                                cloning._asking = None;
                                cloning.failure = Some(refused.said.into());
                            }
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn render_clone(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cloning = self.cloning.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let target = repository_name(&cloning.url.read(cx).value()).map(|name| cloning.parent.join(name));
        let path = self.catalog.tf(
            "Folder.cloneDialog.clonePath",
            &[("path", target.as_ref().unwrap_or(&cloning.parent).to_string_lossy().as_ref().into())],
        );
        Some(
            v_flex()
                .flex_none()
                .p_2()
                .gap_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(div().id("clone-url").test_support().child(Input::new(&cloning.url).small()))
                .child(div().text_xs().text_color(muted).child(path))
                .children(cloning.failure.clone().map(|why| div().text_xs().text_color(cx.theme().danger).child(crate::conversation::clip(&why, 6))))
                .children(cloning.asking.clone())
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("clone-browse")
                                .ghost()
                                .xsmall()
                                .label(self.t("Folder.cloneDialog.browseDirectory"))
                                .on_click(cx.listener(|this, _, _, cx| this.choose_clone_parent(cx))),
                        )
                        .child(div().flex_1())
                        .child(Button::new("clone-cancel").ghost().xsmall().label(self.t("Folder.cloneDialog.cancel")).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.cloning = None;
                                cx.notify();
                            },
                        )))
                        .child(
                            div().id("clone-go").test_support().child(
                                Button::new("clone-go-button")
                                    .primary()
                                    .xsmall()
                                    .label(self.t("Folder.cloneDialog.clone"))
                                    .loading(cloning.busy)
                                    .disabled(cloning.busy || target.is_none())
                                    .on_click(cx.listener(|this, _, _, cx| this.clone_repository(cx))),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Add the directory at `path` to the folders. Its row appears at the
    /// top of the list, with the "+" that starts a conversation in it.
    pub fn open_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        // The core keeps whatever path it is given: one that is no directory
        // would stand in the list with nothing behind it.
        let Some(path) = path.to_str().filter(|_| path.is_dir()).map(str::to_string) else {
            self.say(Said::Failed, format!("{}: {}", self.t("Folder.sidebar.toasts.openFolderFailed"), path.display()), cx);
            return;
        };
        let name = std::path::Path::new(&path).file_name().map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
        cx.spawn(async move |this, cx| {
            let opened = core.spawn({
                let core = core.clone();
                async move { core.open_folder(path).await }
            });
            let result = match opened.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(id) => {
                        // Shown open, whatever it was before.
                        this.collapsed.remove(&id);
                        this.say(Said::Done, this.catalog.tf("Folder.sidebar.toasts.folderOpened", &[("name", name.as_str().into())]), cx);
                        this.reload_sidebar(cx);
                    }
                    Err(error) => {
                        tracing::warn!("[native] the folder was not opened: {error}");
                        this.say(Said::Failed, format!("{}: {error}", this.t("Folder.sidebar.toasts.openFolderFailed")), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- the panel beside the conversation ---------------------------------

    /// The directory the conversation in front works in.
    fn front_directory(&self) -> Option<String> {
        let folder = self.tabs.active_tab()?.spec.folder_id;
        self.sidebar.folders.iter().find(|detail| detail.id == folder).map(|detail| detail.path.clone())
    }

    /// Show or hide the panel of what changed in the front conversation's folder.
    pub fn toggle_changes(&mut self, cx: &mut Context<Self>) {
        self.side = (self.side != Some(Side::Changes)).then_some(Side::Changes);
        self.last_side = Side::Changes;
        if self.side.is_some() && self.changes.is_none() {
            // Making the panel takes the window (it has a box to type in).
            let (window, core, catalog) = (self.window, self.core.clone(), self.catalog.clone());
            cx.spawn(async move |this, cx| {
                let Some(core) = core else { return };
                let _ = window.update(cx, |_, window, cx| {
                    let panel = cx.new(|cx| ChangesView::new(core, catalog, window, cx));
                    let _ = this.update(cx, |this, cx| {
                        this.changes = Some(panel);
                        this.sync_side(true, cx);
                        cx.notify();
                    });
                });
            })
            .detach();
        } else {
            self.sync_side(true, cx);
        }
        cx.notify();
    }

    /// Show or hide the panel of the files in the front conversation's
    /// folder. It takes the place of the changes panel, and gives it back.
    pub fn toggle_files(&mut self, cx: &mut Context<Self>) {
        self.side = (self.side != Some(Side::Files)).then_some(Side::Files);
        self.last_side = Side::Files;
        if self.side.is_some() && self.files.is_none() {
            // Making the panel takes the window (it has an editor in it).
            let (window, core, catalog) = (self.window, self.core.clone(), self.catalog.clone());
            cx.spawn(async move |this, cx| {
                let Some(core) = core else { return };
                let _ = window.update(cx, |_, window, cx| {
                    let panel = cx.new(|cx| FilesView::new(core, catalog, window, cx));
                    let _ = this.update(cx, |this, cx| {
                        // What its lines' menus ask for that the panel cannot do itself.
                        cx.subscribe(&panel, |this, _, event: &crate::files::FilesEvent, cx| match event {
                            crate::files::FilesEvent::Terminal(place) => this.new_terminal_in(place.clone(), None, cx),
                            crate::files::FilesEvent::Code(place) => this.open_in_code(place.clone(), cx),
                        })
                        .detach();
                        this.files = Some(panel);
                        this.sync_side(true, cx);
                        cx.notify();
                    });
                });
            })
            .detach();
        } else {
            self.sync_side(true, cx);
        }
        cx.notify();
    }

    pub fn files_panel(&self) -> Option<Entity<FilesView>> {
        self.files.clone().filter(|_| self.side == Some(Side::Files))
    }

    /// Show or hide the commits of the branch the front conversation's
    /// folder has checked out. It takes the place of the other panels.
    pub fn toggle_log(&mut self, cx: &mut Context<Self>) {
        self.side = (self.side != Some(Side::Log)).then_some(Side::Log);
        self.last_side = Side::Log;
        if self.side.is_some() && self.log.is_none() {
            let Some(core) = self.core.clone() else { return };
            let catalog = self.catalog.clone();
            self.log = Some(cx.new(|_| LogView::new(core, catalog)));
        }
        self.sync_side(true, cx);
        cx.notify();
    }

    pub fn log_panel(&self) -> Option<Entity<LogView>> {
        self.log.clone().filter(|_| self.side == Some(Side::Log))
    }

    /// Show or hide what is known about the conversation in front.
    pub fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.side = (self.side != Some(Side::Details)).then_some(Side::Details);
        self.last_side = Side::Details;
        if self.side.is_some() && self.details.is_none() {
            let Some(core) = self.core.clone() else { return };
            let catalog = self.catalog.clone();
            self.details = Some(cx.new(|_| DetailsView::new(core, catalog)));
        }
        self.sync_side(true, cx);
        cx.notify();
    }

    pub fn details_panel(&self) -> Option<Entity<DetailsView>> {
        self.details.clone().filter(|_| self.side == Some(Side::Details))
    }

    /// The conversation in front as the details panel shows it: its row,
    /// and its folder's.
    fn front_shown(&self) -> Option<crate::details::Shown> {
        let tab = self.tabs.active_tab()?;
        let row = self.sidebar.conversations.iter().find(|row| Some(row.id) == tab.spec.conversation_id)?;
        let folder = self.sidebar.folders.iter().find(|folder| folder.id == row.folder_id);
        Some(crate::details::Shown {
            id: row.id,
            title: row.title.clone(),
            external_id: row.external_id.clone(),
            agent: row.agent_type.to_string(),
            model: row.model.clone(),
            status: row.status.to_string(),
            branch: row.git_branch.clone(),
            folder: folder.map(|folder| folder.alias.clone().unwrap_or_else(|| folder.name.clone())).unwrap_or_default(),
            path: folder.map(|folder| folder.path.clone()).unwrap_or_default(),
            parent: row.parent_id,
            messages: row.message_count,
            created: Some(row.created_at),
            updated: Some(row.updated_at),
        })
    }

    /// Point the panel that is shown at the folder in front, and have it
    /// look again when `refresh` says something may have changed there. The
    /// one that is not shown is left as it is until it is shown.
    fn sync_side(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.sync_watch(cx);
        let directory = self.front_directory();
        match self.side {
            Some(Side::Changes) => {
                let Some(panel) = self.changes.clone() else { return };
                let folder = self.tabs.active_tab().map(|tab| tab.spec.folder_id);
                panel.update(cx, |panel, cx| {
                    let same = panel.root() == directory.as_deref();
                    panel.set_root(directory, folder, cx);
                    if same && refresh {
                        panel.refresh(cx);
                    }
                });
            }
            Some(Side::Files) => {
                let Some(panel) = self.files.clone() else { return };
                panel.update(cx, |panel, cx| {
                    let same = panel.root() == directory.as_deref();
                    panel.set_root(directory, cx);
                    if same && refresh {
                        panel.refresh(cx);
                    }
                });
            }
            Some(Side::Log) => {
                let Some(panel) = self.log.clone() else { return };
                panel.update(cx, |panel, cx| {
                    let same = panel.root() == directory.as_deref();
                    panel.set_root(directory, cx);
                    if same && refresh {
                        panel.refresh(cx);
                    }
                });
            }
            Some(Side::Details) => {
                let Some(panel) = self.details.clone() else { return };
                let shown = self.front_shown();
                panel.update(cx, |panel, cx| panel.set(shown, refresh, cx));
            }
            None => {}
        }
    }

    /// Have the core watch the folder a panel is showing, and no other:
    /// what an agent (or anything else) changes on disk then shows in the
    /// panel as it happens, not only when a turn ends.
    fn sync_watch(&mut self, cx: &mut Context<Self>) {
        let wanted = match self.side {
            Some(Side::Changes | Side::Files | Side::Log) => self.front_directory(),
            Some(Side::Details) | None => None,
        };
        if wanted == self.watching {
            return;
        }
        let Some(core) = self.core.clone() else { return };
        let was = std::mem::replace(&mut self.watching, wanted.clone());
        tracing::info!("[native] watching a folder: {}", wanted.is_some());
        // One after the other, in the order asked: see `Core::in_order`.
        cx.background_spawn(core.in_order({
            let core = core.clone();
            async move {
                if let Some(was) = was {
                    core.unwatch(was).await;
                }
                if let Some(wanted) = wanted {
                    if let Err(error) = core.watch(wanted).await {
                        tracing::warn!("[native] the folder is not watched: {error}");
                    }
                }
            }
        }))
        .detach();
    }

    /// The folder the core watches for this window, when it watches one.
    pub fn watching(&self) -> Option<&str> {
        self.watching.as_deref()
    }

    // ---- terminals ---------------------------------------------------------

    /// Show the terminal panel, starting a shell if none is running; or hide it.
    pub fn toggle_terminal(&mut self, cx: &mut Context<Self>) {
        if self.terminal_shown {
            self.terminal_shown = false;
        } else if self.terminals.is_empty() {
            self.new_terminal(None, cx);
        } else {
            self.terminal_shown = true;
            self.focus_terminal_soon(cx);
        }
        cx.notify();
    }

    /// Start a shell where the conversation in front works (failing that,
    /// in the first folder, then in the home directory). `shell` overrides
    /// the one the core would choose.
    pub fn new_terminal(&mut self, shell: Option<String>, cx: &mut Context<Self>) {
        let folder = self.tabs.active_tab().map(|tab| tab.spec.folder_id);
        let working_dir = self
            .sidebar
            .folders
            .iter()
            .find(|detail| Some(detail.id) == folder)
            .or(self.sidebar.folders.first())
            .map(|detail| detail.path.clone())
            .or_else(|| std::env::var("HOME").ok())
            .unwrap_or_else(|| "/".to_string());
        self.new_terminal_in(working_dir, shell, cx);
    }

    /// A terminal whose shell starts in `working_dir`.
    pub fn new_terminal_in(&mut self, working_dir: String, shell: Option<String>, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        let mut failure = None;
        let view = cx.new(|cx| match TerminalView::open(core.clone(), working_dir.clone(), shell.clone(), cx) {
            Ok(view) => view,
            Err(error) => {
                failure = Some(error.clone());
                TerminalView::failed(core.clone(), error, cx)
            }
        });
        if let Some(error) = failure {
            tracing::warn!("[native] no terminal: {error}");
            self.say(Said::Failed, error, cx);
            return;
        }
        // A shell that ends takes its tab with it.
        cx.subscribe(&view, |this, view, _: &Exited, cx| this.close_terminal_view(&view, cx)).detach();
        // A file named on its screen and clicked is shown.
        cx.subscribe(&view, |this, _, event: &crate::terminal::OpenFile, cx| this.open_path(event.path.clone(), cx)).detach();
        self.terminals.push(view);
        self.front_terminal = self.terminals.len() - 1;
        self.terminal_shown = true;
        self.focus_terminal_soon(cx);
        cx.notify();
    }

    pub fn close_terminal(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.terminals.len() {
            return;
        }
        let closed = self.terminals.remove(index);
        closed.update(cx, |terminal, _| terminal.end());
        self.front_terminal = self.front_terminal.min(self.terminals.len().saturating_sub(1));
        if self.terminals.is_empty() {
            self.terminal_shown = false;
        }
        cx.notify();
    }

    fn close_terminal_view(&mut self, view: &Entity<TerminalView>, cx: &mut Context<Self>) {
        if let Some(index) = self.terminals.iter().position(|terminal| terminal == view) {
            self.close_terminal(index, cx);
        }
    }

    /// Give the terminal in front the keyboard, once this update is over.
    fn focus_terminal_soon(&mut self, cx: &mut Context<Self>) {
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let front = this.read_with(cx, |this, _| this.terminals.get(this.front_terminal).cloned()).ok().flatten();
                if let Some(terminal) = front {
                    let focus = terminal.read(cx).focus_handle();
                    window.focus(&focus, cx);
                }
            });
        })
        .detach();
    }

    fn render_terminal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.terminals.iter().enumerate().map(|(index, terminal)| {
            let is_front = index == self.front_terminal;
            h_flex()
                .flex_none()
                .h_full()
                .pl_3()
                .pr_1()
                .gap_1()
                .items_center()
                .border_r_1()
                .border_color(cx.theme().border)
                .when(!is_front, |tab| tab.text_color(cx.theme().muted_foreground))
                .child(
                    div()
                        .id(SharedString::from(format!("terminal-tab-{index}")))
                        .test_support()
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.front_terminal = index;
                            this.focus_terminal_soon(cx);
                            cx.notify();
                        }))
                        .child(terminal.read(cx).title()),
                )
                .child(
                    div().id(SharedString::from(format!("terminal-close-{index}"))).test_support().child(
                        Button::new(("terminal-close", index))
                            .ghost()
                            .xsmall()
                            .label("×")
                            .on_click(cx.listener(move |this, _, _, cx| this.close_terminal(index, cx))),
                    ),
                )
        });
        let header = h_flex()
            .flex_none()
            .h_8()
            .w_full()
            .items_center()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .children(tabs)
            .child(
                div().id("terminal-new").test_support().px_1().child(
                    Button::new("terminal-new").ghost().xsmall().label("+").on_click(cx.listener(|this, _, _, cx| this.new_terminal(None, cx))),
                ),
            )
            .child(div().flex_1())
            .child(
                div().px_1().child(
                    Button::new("terminal-hide")
                        .ghost()
                        .xsmall()
                        .label("▾")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx))),
                ),
            );
        v_flex()
            .size_full()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(header)
            .child(div().flex_1().min_h_0().children(self.terminals.get(self.front_terminal).cloned()))
    }

    /// Whether the list and the last run's tabs are in: conversations can be opened.
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// The conversations the tabs are for, in order; `None` for one that
    /// has not had its first prompt.
    pub fn open_tabs(&self) -> Vec<Option<i32>> {
        self.tabs.tabs().iter().map(|tab| tab.spec.conversation_id).collect()
    }

    /// The view of the conversation in front, once it has one.
    pub fn front_conversation(&self) -> Option<Entity<ConversationView>> {
        self.tabs.active_tab()?.content.clone()
    }

    /// Whether the list has the folder of this id.
    pub fn has_folder(&self, id: i32) -> bool {
        self.sidebar.folders.iter().any(|folder| folder.id == id)
    }

    /// Whether the tab set as it is now has been stored.
    pub fn tabs_are_saved(&self) -> bool {
        !self.saving_tabs && !self.save_tabs_again
    }

    /// The conversation in front, if it has a row yet.
    pub fn selected(&self) -> Option<i32> {
        self.tabs.active_tab()?.spec.conversation_id
    }

    fn on_conversation_event(
        &mut self,
        view: Entity<ConversationView>,
        event: &ConversationEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            ConversationEvent::Linked(id) => {
                if let Some(index) = self.tabs.of_content(&view) {
                    self.tabs.link(index, *id);
                    self.save_tabs(cx);
                }
            }
            // A turn is over: the agent may have changed files.
            ConversationEvent::Settled => {
                self.sync_side(true, cx);
                self.tell_user(&view, crate::notify::Why::Done, cx);
            }
            ConversationEvent::Changed => {
                // The moment it starts to wait on the user, not every change while it does.
                let waits = view.read(cx).needs_attention();
                let did = self.waiting.contains(&view.entity_id());
                if waits && !did {
                    self.waiting.insert(view.entity_id());
                    self.tell_user(&view, crate::notify::Why::Waits, cx);
                } else if !waits {
                    self.waiting.remove(&view.entity_id());
                }
            }
            ConversationEvent::Open(id) => self.open_conversation(*id, cx),
            // Its row has another title now, and there is a row more.
            ConversationEvent::Forked(_) => self.reload_sidebar(cx),
            ConversationEvent::MakeTask(index) => {
                if let Some(crate::conversation::Item::Assistant { markdown }) = view.read(cx).transcript().get(*index) {
                    self.new_task_from(markdown.to_string(), cx);
                }
            }
        }
        // The tab shows whether its conversation is working or waiting.
        cx.notify();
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
            DevCommand::Rename { .. } => "rename",
            DevCommand::Pin { .. } => "pin",
            DevCommand::Delete(_) => "delete",
            DevCommand::Search(_) => "search",
            DevCommand::Answer { .. } => "answer",
            DevCommand::Tools { .. } => "tools",
            DevCommand::Compose(_) => "compose",
            DevCommand::Mention(_) => "mention",
            DevCommand::Settings(_) => "settings",
            DevCommand::Font { .. } => "font",
            DevCommand::Changes => "changes",
            DevCommand::Remotes => "remotes",
            DevCommand::Fetch => "fetch",
            DevCommand::DiffLayout => "diff-layout",
            DevCommand::Tile => "tile",
            DevCommand::Skill { .. } => "skill",
            DevCommand::Pack { .. } => "pack",
            DevCommand::Provider { .. } => "provider",
            DevCommand::Channel { .. } => "channel",
            DevCommand::AgentConfig { .. } => "agent-config",
            DevCommand::Account { .. } => "account",
            DevCommand::Forge { .. } => "forge",
            DevCommand::Group { .. } => "group",
            DevCommand::Automations { .. } => "automations",
            DevCommand::Tasks { .. } => "tasks",
            DevCommand::Files => "files",
            DevCommand::Fork => "fork",
            DevCommand::StopTask(_) => "stop-task",
            DevCommand::DragAcross(_) => "drag-across",
            DevCommand::Quote => "quote",
            DevCommand::TerminalSelect { .. } => "terminal-select",
            DevCommand::Palette(_) => "palette",
            DevCommand::FileEdit => "file-edit",
            DevCommand::FileRender => "file-render",
            DevCommand::Log => "log",
            DevCommand::Details => "details",
            DevCommand::FolderCommand { .. } => "command",
            DevCommand::Say { .. } => "say",
            DevCommand::Usage(_) => "usage",
            DevCommand::Commit { .. } => "commit",
            DevCommand::File(_) => "file",
            DevCommand::OpenFolder(_) => "open-folder",
            DevCommand::Terminal(_) => "terminal",
            DevCommand::CloseTerminal(_) => "close-terminal",
            DevCommand::Type(_) => "type",
            DevCommand::Tab(_) => "tab",
            DevCommand::CloseTab(_) => "close-tab",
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
            DevCommand::Rename { id, title } => self.rename_conversation(id, title, cx),
            DevCommand::Pin { id, on } => self.pin_conversation(id, on, cx),
            DevCommand::Delete(id) => self.delete_conversation(id, cx),
            DevCommand::Search(text) => {
                // Setting the box's text from here is not typing: the list
                // is told directly.
                self.query = text.clone();
                self.rebuild_rows();
                let (window, search) = (self.window, self.search.clone());
                cx.spawn(async move |_, cx| {
                    let _ = window.update(cx, |_, window, cx| search.update(cx, |state, cx| state.set_value(text, window, cx)));
                })
                .detach();
                cx.notify();
            }
            DevCommand::Answer { option, confirm, skip } => self.with_conversation(cx, |view, cx| {
                if let Some(label) = option {
                    view.pick_option(&label, cx);
                }
                if confirm {
                    view.confirm_options(cx);
                }
                if skip {
                    view.decline_question(cx);
                }
            }),
            DevCommand::Tools { group, on } => {
                if let (Some(view), Some(group)) = (&self.tools_setting, tools_setting::Group::parse(&group)) {
                    view.update(cx, |view, cx| view.set_group(group, on, cx));
                }
            }
            DevCommand::Compose(text) => {
                let (window, view) = (self.window, self.front_conversation());
                cx.spawn(async move |_, cx| {
                    let Some(view) = view else { return };
                    let _ = window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.compose(text, window, cx)));
                })
                .detach();
            }
            DevCommand::DragAcross(back) => {
                let (window, view) = (self.window, self.front_conversation());
                cx.spawn(async move |_, cx| {
                    let Some(view) = view else { return };
                    let _ = window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.drag_across_answer(back, window, cx)));
                })
                .detach();
            }
            DevCommand::Quote => {
                let (window, view) = (self.window, self.front_conversation());
                cx.spawn(async move |_, cx| {
                    let Some(view) = view else { return };
                    let _ = window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.quote_selection(window, cx)));
                })
                .detach();
            }
            DevCommand::FileEdit => {
                if let Some(panel) = self.files_panel() {
                    panel.update(cx, |panel, cx| panel.begin_edit(cx));
                }
            }
            DevCommand::FileRender => {
                if let Some(panel) = self.files_panel() {
                    panel.update(cx, |panel, cx| panel.toggle_rendered(cx));
                }
            }
            DevCommand::Palette(query) => {
                let window = self.window;
                cx.spawn(async move |this, cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.toggle_palette(window, cx);
                            if let (Some(state), Some(query)) = (this.palette.clone(), query) {
                                state.update(cx, |state, cx| state.set_query(query, window, cx));
                            }
                        });
                    });
                })
                .detach();
            }
            DevCommand::TerminalSelect { row, from, to } => {
                let (window, terminal) = (self.window, self.terminals.get(self.front_terminal).cloned());
                cx.spawn(async move |_, cx| {
                    let Some(terminal) = terminal else { return };
                    let _ = window.update(cx, |_, window, cx| terminal.update(cx, |terminal, cx| terminal.drag_along(row, from, to, window, cx)));
                })
                .detach();
            }
            DevCommand::Mention(index) => {
                let (window, view) = (self.window, self.front_conversation());
                cx.spawn(async move |_, cx| {
                    let Some(view) = view else { return };
                    let _ = window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.pick_mention(index, window, cx)));
                })
                .detach();
            }
            DevCommand::Settings(None) => self.toggle_settings(cx),
            DevCommand::Settings(Some(section)) => match Section::parse(&section) {
                Some(section) => self.show_settings(section, cx),
                None => tracing::warn!("[native] no such part of the settings"),
            },
            DevCommand::Font { slot, family, size } => {
                let (window, view) = (self.window, self.fonts_view.clone());
                cx.spawn(async move |_, cx| {
                    let (Some(view), Some(slot)) = (view, fonts::Slot::parse(&slot)) else { return };
                    let _ = window.update(cx, |_, window, cx| {
                        view.update(cx, |view, cx| {
                            if let Some(family) = family {
                                view.set_family(slot, Some(family), window, cx);
                            }
                            if size.is_some() {
                                view.set_size(slot, size, cx);
                            }
                        })
                    });
                })
                .detach();
            }
            DevCommand::Changes => self.toggle_changes(cx),
            DevCommand::Remotes => {
                if let Some(changes) = &self.changes {
                    changes.update(cx, |changes, cx| changes.manage_remotes(true, cx));
                }
            }
            DevCommand::Fetch => {
                if let Some(changes) = &self.changes {
                    changes.update(cx, |changes, cx| changes.fetch(cx));
                }
            }
            DevCommand::Tile => {
                let tiled = !self.tiled;
                self.set_tiled(tiled, cx);
            }
            DevCommand::DiffLayout => {
                let side_by_side = !crate::diff::SideBySide::get(cx);
                if let Some(changes) = &self.changes {
                    changes.update(cx, |changes, cx| changes.set_side_by_side(side_by_side, cx));
                }
            }
            DevCommand::Group { name, folder, colour } => {
                let folder = folder.and_then(|named| self.sidebar.folders.iter().find(|detail| detail.name == named).map(|detail| detail.id));
                // One by that name already: the folder joins it.
                let there = self.sidebar.groups.iter().find(|group| group.name == name).map(|group| group.id);
                self.arrange("Folder.sidebar.toasts.createGroupFailed", cx, move |core| async move {
                    let group = match there {
                        Some(group) => group,
                        None => core.create_folder_group(name).await?,
                    };
                    if let Some(colour) = colour {
                        core.update_folder_group(group, None, Some(colour)).await?;
                    }
                    match folder {
                        Some(folder) => core.set_folder_group(folder, Some(group)).await,
                        None => Ok(()),
                    }
                });
            }
            DevCommand::Account { kind, server, token } => {
                use crate::accounts::Kind;
                let kind = match kind.as_str() {
                    "github" => Kind::GitHub,
                    "gitlab" => Kind::GitLab,
                    "gitea" => Kind::Gitea,
                    _ => Kind::Plain,
                };
                if let Some(core) = self.core.clone() {
                    let adding = core.clone();
                    drop(core.spawn(async move {
                        // Whether it was taken, and nothing of what was given.
                        tracing::info!("[native] dev account stored={}", adding.add_account(kind, server, String::new(), token).await.is_ok());
                    }));
                }
            }
            DevCommand::Forge { folder, tab, state, open, files, task, settings } => {
                if self.page != Page::Forge {
                    self.toggle_forge_page(cx);
                } else if let Some(view) = self.forge_view.clone() {
                    let folder = folder.and_then(|name| self.sidebar.folders.iter().find(|detail| detail.name == name).map(|detail| detail.id));
                    view.update(cx, |view, cx| {
                        if let Some(folder) = folder {
                            view.choose_folder(folder, cx);
                        }
                        match tab.as_deref() {
                            Some("prs") => view.set_tab(codeg_lib::forge::ForgeTab::Prs, cx),
                            Some("issues") => view.set_tab(codeg_lib::forge::ForgeTab::Issues, cx),
                            _ => {}
                        }
                        if let Some(which) = state.and_then(|key| crate::forge::Which::ALL.into_iter().find(|which| which.key() == key)) {
                            view.set_which(which, cx);
                        }
                        if let Some(number) = open {
                            view.open(number, cx);
                        }
                        if let Some(at) = files {
                            match view.files().get(at).map(|file| file.path.clone()) {
                                Some(path) => view.toggle_file(path, cx),
                                None => view.show_files(true, cx),
                            }
                        }
                    });
                    if task {
                        let _ = self.window.update(cx, |_, window, cx| view.update(cx, |view, cx| view.begin_task(window, cx)));
                    }
                    if settings {
                        view.update(cx, |view, cx| view.open_settings(cx));
                    }
                }
            }
            DevCommand::AgentConfig { agent } => {
                if let Some(view) = &self.agent_config_view {
                    view.update(cx, |view, cx| {
                        if let Some(agent) = view.agents().into_iter().find(|known| known.as_wire() == agent.as_str()) {
                            view.choose(agent, cx);
                        }
                    });
                }
            }
            DevCommand::Channel { tab, make, connect, log, hook, new } => {
                if let (Some((name, address, token)), Some(core)) = (make, self.core.clone()) {
                    // A stand-in's address: what a channel made by hand never has.
                    let view = self.channels_view.clone();
                    cx.spawn(async move |_, cx| {
                        let made = core.spawn({
                            let core = core.clone();
                            let draft = crate::channels::Draft { name, place: crate::channels::Place::Weixin { address }, daily: None };
                            async move { core.add_channel(draft, Some(token)).await }
                        });
                        let made = made.await.unwrap_or_else(|error| Err(error.to_string()));
                        tracing::info!("[native] dev: chat channel made={}", made.is_ok());
                        if let Some(view) = view {
                            view.update(cx, |view, cx| view.reload(cx));
                        }
                    })
                    .detach();
                }
                if let Some(view) = self.channels_view.clone() {
                    let _ = self.window.update(cx, |_, window, cx| {
                        view.update(cx, |view, cx| {
                            if let Some(tab) = tab.as_deref().and_then(crate::channels::Tab::parse) {
                                view.set_tab(tab, cx);
                            }
                            if new {
                                view.draft(window, cx);
                            }
                            if let Some(id) = connect {
                                view.connect(id, cx);
                            }
                            if let Some(id) = log {
                                view.toggle_log(id, cx);
                            }
                            if let Some(address) = hook {
                                view.add_hook(address, cx);
                            }
                        });
                    });
                }
            }
            DevCommand::Provider { bind, edit } => {
                if let Some(view) = self.providers_view.clone() {
                    let _ = self.window.update(cx, |_, window, cx| {
                        view.update(cx, |view, cx| {
                            if let Some(id) = bind {
                                view.toggle_bound(id, cx);
                            }
                            if let Some(id) = edit {
                                view.edit(id, window, cx);
                            }
                        });
                    });
                }
            }
            DevCommand::Pack { pack, pick, give } => {
                if let Some(view) = &self.packs_view {
                    view.update(cx, |view, cx| {
                        if let Some(pack) = pack.and_then(|key| crate::packs::Pack::ALL.into_iter().find(|pack| pack.key() == key)) {
                            view.choose_pack(pack, cx);
                        }
                        if let Some(id) = pick.and_then(|at| view.listed(cx).get(at).map(|skill| skill.id.clone())) {
                            view.select(id, cx);
                        }
                        if let Some(agent) = give.and_then(|wire| view.agents().into_iter().find(|agent| agent.as_wire() == wire.as_str())) {
                            view.toggle(agent, cx);
                        }
                    });
                }
            }
            DevCommand::Skill { agent, pick } => {
                if let Some(view) = &self.skills_view {
                    view.update(cx, |view, cx| {
                        if let Some(agent) = agent.and_then(|wire| view.agents().into_iter().find(|agent| agent.as_wire() == wire.as_str())) {
                            view.choose_agent(agent, cx);
                        }
                        if let Some((scope, id)) = pick.and_then(|at| view.listed(cx).get(at).map(|skill| (skill.scope, skill.id.clone()))) {
                            view.select(scope, id, cx);
                        }
                    });
                }
            }
            DevCommand::Tasks { start: true, .. } => {
                if let Some(view) = self.tasks_page() {
                    view.update(cx, |view, cx| view.start_first(cx));
                }
            }
            DevCommand::Tasks { settings: true, .. } => {
                if let Some(view) = self.tasks_page() {
                    view.update(cx, |view, cx| view.open_settings(None, None, cx));
                }
            }
            DevCommand::Tasks { list: true, .. } => {
                if let Some(view) = self.tasks_page() {
                    view.update(cx, |view, cx| {
                        let as_list = !view.is_list();
                        view.set_list(as_list, cx);
                    });
                }
            }
            DevCommand::Tasks { make: Some((title, prompt)), folder: Some(folder), agent, .. } => {
                let agent = agent.or_else(|| self.choices.first().map(|agent| agent.as_wire().into_owned()));
                if let Some(core) = self.core.clone() {
                    // A tokio task goes on by itself: nothing to hold.
                    drop(core.spawn({
                        let core = core.clone();
                        async move {
                            if let Err(error) = core.save_task(None, folder, title, prompt, agent, None).await {
                                tracing::warn!("[native] the task was not made: {error}");
                            }
                        }
                    }));
                }
            }
            DevCommand::Tasks { .. } => self.toggle_tasks_page(cx),
            DevCommand::Automations { run: true, .. } => {
                if let Some(view) = self.automations_page() {
                    view.update(cx, |view, cx| {
                        if let Some(id) = view.selected() {
                            view.run_now(id, cx);
                        }
                    });
                }
            }
            DevCommand::Automations { make: Some((name, prompt)), folder, agent, cron, .. } => {
                let agent = agent.or_else(|| self.choices.first().map(|agent| agent.as_wire().into_owned())).unwrap_or_default();
                if let Some(core) = self.core.clone() {
                    let wanted = crate::automations::Wanted { name, prompt, agent, folder, cron, own_worktree: false, enabled: true };
                    // A tokio task goes on by itself: nothing to hold.
                    drop(core.spawn({
                        let core = core.clone();
                        async move {
                            if let Err(error) = core.save_automation(None, wanted).await {
                                tracing::warn!("[native] the automation was not made: {error}");
                            }
                        }
                    }));
                }
            }
            DevCommand::Automations { .. } => self.toggle_automations_page(cx),
            DevCommand::Files => self.toggle_files(cx),
            DevCommand::Fork => self.with_conversation(cx, |view, cx| view.fork(None, cx)),
            DevCommand::StopTask(index) => self.with_conversation(cx, |view, cx| {
                if let Some((task, _)) = view.background_tasks().into_iter().nth(index) {
                    view.stop_task(task, cx);
                }
            }),
            DevCommand::Log => self.toggle_log(cx),
            DevCommand::Details => self.toggle_details(cx),
            DevCommand::Usage(None) => self.toggle_usage_page(cx),
            DevCommand::Usage(Some(what)) => {
                if let Some(page) = self.usage_page() {
                    page.update(cx, |page, cx| match what.as_str() {
                        "count" => page.count(cx),
                        "all" => page.set_range(crate::usage::Range::All, cx),
                        days => {
                            if let Ok(days) = days.parse() {
                                page.set_range(crate::usage::Range::Days(days), cx);
                            }
                        }
                    });
                }
            }
            DevCommand::Commit { index, file } => {
                if let Some(panel) = self.log_panel() {
                    panel.update(cx, |panel, cx| match file.and_then(|file| panel.files().get(file).map(|file| file.path.clone())) {
                        Some(path) => panel.pick(path, cx),
                        None => panel.open(index, cx),
                    });
                }
            }
            DevCommand::File(path) => {
                if let Some(panel) = self.files_panel() {
                    panel.update(cx, |panel, cx| panel.pick(&path, cx));
                }
            }
            DevCommand::OpenFolder(path) => self.open_folder(path, cx),
            DevCommand::Say { failed, text } => self.say(if failed { Said::Failed } else { Said::Done }, text, cx),
            DevCommand::FolderCommand { run: Some(index), shell, .. } => self.run_command_in(index, shell, cx),
            DevCommand::FolderCommand { name, line: Some(line), .. } => {
                if let (Some(folder), Some(core)) = (self.commands.0, self.core.clone()) {
                    let name = name.unwrap_or_else(|| line.clone());
                    self.change_commands(cx, move || async move { core.add_folder_command(folder, name, line).await });
                }
            }
            DevCommand::FolderCommand { .. } => {
                let window = self.window;
                cx.spawn(async move |this, cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.toggle_adding_command(window, cx));
                    });
                })
                .detach();
            }
            DevCommand::Terminal(None) => self.toggle_terminal(cx),
            DevCommand::Terminal(shell) => self.new_terminal(shell, cx),
            DevCommand::CloseTerminal(index) => self.close_terminal(index, cx),
            DevCommand::Type(text) => {
                if let Some(terminal) = self.terminals.get(self.front_terminal) {
                    terminal.update(cx, |terminal, _| terminal.type_text(&text));
                }
            }
            DevCommand::Tab(index) => self.activate_tab(index, cx),
            DevCommand::CloseTab(index) => self.close_tab(index, cx),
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
        if let Some(view) = self.tabs.active_tab().and_then(|tab| tab.content.clone()) {
            view.update(cx, act);
        }
    }

    fn set_sidebar(&mut self, sidebar: Sidebar, cx: &mut Context<Self>) {
        self.sidebar = sidebar;
        self.sidebar_loaded = true;
        self.rebuild_rows();
        if !self.started {
            self.start(cx);
        } else {
            if let Some(id) = self.pending_open {
                self.open_conversation(id, cx);
            }
            // The folders an automation or a task can be made for are these.
            if let Some(view) = &self.automations_view {
                let folders = self.folder_names();
                view.update(cx, |view, cx| view.set_folders(folders, cx));
            }
            if let Some(view) = &self.tasks_view {
                let folders = self.project_folders();
                view.update(cx, |view, cx| view.set_folders(folders, cx));
            }
            // A conversation deleted elsewhere loses its tab.
            if self.drop_tabs_of_gone_conversations() {
                self.tabs_changed(cx);
            }
        }
        // A conversation started here gets its title once its row exists.
        for tab in self.tabs.tabs() {
            let (Some(view), Some(id)) = (&tab.content, tab.spec.conversation_id) else { continue };
            if let Some(row) = self.sidebar.conversations.iter().find(|row| row.id == id) {
                let title = row.title.clone();
                view.update(cx, |view, cx| view.set_title(title, cx));
            }
        }
        // What the details panel shows of the row in front may have changed.
        if self.side == Some(Side::Details) {
            self.sync_side(false, cx);
        }
        tracing::info!(
            "[native] sidebar folders={} conversations={} rows={}",
            self.sidebar.folders.len(),
            self.sidebar.conversations.len(),
            self.rows.len()
        );
    }

    fn rebuild_rows(&mut self) {
        (self.rows, self.inside) = arranged(&self.sidebar, &self.collapsed, &self.collapsed_groups, &self.query, self.tag_filter).into_iter().unzip();
    }

    /// Show the page that lists what the agents keep on this machine, to
    /// pick what is brought in; or go back to the conversations. Showing it
    /// looks through the agents' session files, each time.
    pub fn toggle_import_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Import {
            self.page = Page::Conversations;
            self.import_view = None;
            self.focus_front = true;
            cx.notify();
            return;
        }
        let Some(core) = self.core.clone() else { return };
        let catalog = self.catalog.clone();
        let view = cx.new(|cx| crate::importing::ImportView::new(core, catalog, cx));
        cx.subscribe(&view, |this, _, event: &crate::importing::ImportEvent, cx| match event {
            crate::importing::ImportEvent::Imported => this.reload_sidebar(cx),
            crate::importing::ImportEvent::Closed => {
                if this.page == Page::Import {
                    this.toggle_import_page(cx);
                }
            }
        })
        .detach();
        self.import_view = Some(view);
        self.page = Page::Import;
        cx.notify();
    }

    /// Show the page of what the sessions have cost, or go back to the
    /// conversations.
    pub fn toggle_usage_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Usage {
            self.page = Page::Conversations;
            self.usage_view = None;
            self.focus_front = true;
            cx.notify();
            return;
        }
        let Some(core) = self.core.clone() else { return };
        let catalog = self.catalog.clone();
        let view = cx.new(|cx| crate::usage::UsageView::new(core, catalog, cx));
        cx.subscribe(&view, |this, _, event: &crate::usage::UsageEvent, cx| match event {
            crate::usage::UsageEvent::Open(id) => {
                this.open_conversation(*id, cx);
                // A conversation the list does not have yet is opened when
                // it does: until then this page stays.
                if this.page != Page::Usage {
                    this.usage_view = None;
                }
            }
            crate::usage::UsageEvent::Closed => {
                if this.page == Page::Usage {
                    this.toggle_usage_page(cx);
                }
            }
        })
        .detach();
        self.usage_view = Some(view);
        self.page = Page::Usage;
        cx.notify();
    }

    pub fn usage_page(&self) -> Option<Entity<crate::usage::UsageView>> {
        self.usage_view.clone().filter(|_| self.page == Page::Usage)
    }

    /// The folders in the list, each by the name it is shown under.
    fn folder_names(&self) -> Vec<(i32, SharedString)> {
        let open = self.sidebar.folders.iter().filter(|detail| !self.sidebar.closed.contains(&detail.id));
        open.map(|detail| (detail.id, detail.alias.clone().unwrap_or_else(|| detail.name.clone()).into())).collect()
    }

    /// The folders the repository panel and the board of tasks offer: the
    /// projects that are open. Not a conversation's own folder (it has no
    /// remote, and nothing to make a worktree of), and not a worktree of
    /// another (the core makes tasks of projects only, and a worktree's
    /// repository is its project's).
    fn project_folders(&self) -> Vec<(i32, SharedString)> {
        let open = self.sidebar.folders.iter().filter(|detail| !self.sidebar.closed.contains(&detail.id) && detail.kind != FolderKind::Chat && detail.parent_id.is_none());
        open.map(|detail| (detail.id, detail.alias.clone().unwrap_or_else(|| detail.name.clone()).into())).collect()
    }

    /// Show the repository panel, or go back to the conversations. It
    /// starts on the folder of the conversation in front, where there is one.
    pub fn toggle_forge_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Forge {
            self.page = Page::Conversations;
            self.forge_view = None;
            self.focus_front = true;
            cx.notify();
            return;
        }
        let Some(core) = self.core.clone() else { return };
        self.page = Page::Forge;
        // Making it takes the window (it has boxes to type in).
        let (window, catalog, folders) = (self.window, self.catalog.clone(), self.project_folders());
        let front = self.tabs.active_tab().map(|tab| tab.spec.folder_id);
        let agents: Vec<(String, SharedString)> = self.choices.iter().map(|agent| (agent.as_wire().into_owned(), agent.to_string().into())).collect();
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let view = cx.new(|cx| crate::forge::ForgeView::new(core, catalog, folders, front, agents, window, cx));
                let _ = this.update(cx, |this, cx| {
                    cx.subscribe(&view, |this, _, event: &crate::forge::ForgeEvent, cx| match event {
                        crate::forge::ForgeEvent::Closed => {
                            if this.page == Page::Forge {
                                this.toggle_forge_page(cx);
                            }
                        }
                        // Where accounts on git servers are added.
                        crate::forge::ForgeEvent::Accounts => {
                            this.forge_view = None;
                            this.show_settings(Section::VersionControl, cx);
                        }
                        // The board the task that was made waits on.
                        crate::forge::ForgeEvent::Tasks => {
                            this.forge_view = None;
                            this.toggle_tasks_page(cx);
                        }
                    })
                    .detach();
                    // Gone back from meanwhile: not shown after all.
                    if this.page == Page::Forge {
                        this.forge_view = Some(view);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn forge_page(&self) -> Option<Entity<crate::forge::ForgeView>> {
        self.forge_view.clone().filter(|_| self.page == Page::Forge)
    }

    /// Show the page of automations, or go back to the conversations.
    pub fn toggle_automations_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Automations {
            self.page = Page::Conversations;
            self.automations_view = None;
            self.focus_front = true;
            cx.notify();
            return;
        }
        let Some(core) = self.core.clone() else { return };
        self.page = Page::Automations;
        // Making it takes the window (it has boxes to type in).
        let (window, catalog, folders) = (self.window, self.catalog.clone(), self.folder_names());
        let agents: Vec<(String, SharedString)> = self.choices.iter().map(|agent| (agent.as_wire().into_owned(), agent.to_string().into())).collect();
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let view = cx.new(|cx| crate::automations::AutomationsView::new(core, catalog, agents, folders, window, cx));
                let _ = this.update(cx, |this, cx| {
                    cx.subscribe(&view, |this, _, event: &crate::automations::AutomationsEvent, cx| match event {
                        crate::automations::AutomationsEvent::Open(id) => {
                            this.open_conversation(*id, cx);
                            // A conversation the list does not have yet is
                            // opened when it does: until then this page stays.
                            if this.page != Page::Automations {
                                this.automations_view = None;
                            }
                        }
                        crate::automations::AutomationsEvent::Closed => {
                            if this.page == Page::Automations {
                                this.toggle_automations_page(cx);
                            }
                        }
                    })
                    .detach();
                    // Gone back from meanwhile: not shown after all.
                    if this.page == Page::Automations {
                        this.automations_view = Some(view);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Which page the main area shows, by name.
    pub fn page_name(&self) -> &'static str {
        match self.page {
            Page::Conversations => "conversations",
            Page::Settings => "settings",
            Page::Import => "import",
            Page::Usage => "usage",
            Page::Automations => "automations",
            Page::Forge => "forge",
            Page::Tasks => "tasks",
        }
    }

    /// How many tasks wait for the user (up for review, waiting for an
    /// answer, failed).
    pub fn tasks_waiting(&self) -> u64 {
        self.tasks_waiting
    }

    fn count_tasks_waiting(&mut self, cx: &mut Context<Self>) {
        let Some(core) = self.core.clone() else { return };
        cx.spawn(async move |this, cx| {
            let counted = core.spawn({
                let core = core.clone();
                async move { core.tasks_waiting().await }
            });
            let Ok(waiting) = counted.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.tasks_waiting != waiting {
                    this.tasks_waiting = waiting;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Bring the board up with its form open on a new task made out of
    /// `text`, for the folder the conversation in front is in.
    pub fn new_task_from(&mut self, text: String, cx: &mut Context<Self>) {
        let folder = self.tabs.active_tab().map(|tab| tab.spec.folder_id);
        let draft = (crate::tasks::title_of(&text), text, folder);
        match self.tasks_page() {
            // Up already: the form is opened in it.
            Some(view) => {
                let window = self.window;
                cx.spawn(async move |_, cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        view.update(cx, |view, cx| view.open_form_with(draft.0, draft.1, draft.2, window, cx));
                    });
                })
                .detach();
            }
            None => {
                self.task_draft = Some(draft);
                if self.page == Page::Tasks {
                    // Being made: it takes the draft as it comes up.
                    return;
                }
                self.toggle_tasks_page(cx);
            }
        }
    }

    /// Show the board of tasks, or go back to the conversations.
    pub fn toggle_tasks_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Tasks {
            self.page = Page::Conversations;
            self.tasks_view = None;
            self.focus_front = true;
            cx.notify();
            return;
        }
        let Some(core) = self.core.clone() else { return };
        self.page = Page::Tasks;
        // Making it takes the window (it has boxes to type in).
        let (window, catalog, folders) = (self.window, self.catalog.clone(), self.project_folders());
        let agents: Vec<(String, SharedString)> = self.choices.iter().map(|agent| (agent.as_wire().into_owned(), agent.to_string().into())).collect();
        cx.spawn(async move |this, cx| {
            let _ = window.update(cx, |_, window, cx| {
                let view = cx.new(|cx| crate::tasks::TasksView::new(core, catalog, agents, folders, window, cx));
                let _ = this.update(cx, |this, cx| {
                    cx.subscribe(&view, |this, _, event: &crate::tasks::TasksEvent, cx| match event {
                        crate::tasks::TasksEvent::Open(id) => {
                            this.open_conversation(*id, cx);
                            // A conversation the list does not have yet is
                            // opened when it does: until then this page stays.
                            if this.page != Page::Tasks {
                                this.tasks_view = None;
                            }
                        }
                        crate::tasks::TasksEvent::Closed => {
                            if this.page == Page::Tasks {
                                this.toggle_tasks_page(cx);
                            }
                        }
                    })
                    .detach();
                    // Gone back from meanwhile: not shown after all.
                    if this.page == Page::Tasks {
                        // Asked for out of a conversation: its form starts with that.
                        if let Some((title, prompt, folder)) = this.task_draft.take() {
                            view.update(cx, |view, cx| view.open_form_with(title, prompt, folder, window, cx));
                        }
                        this.tasks_view = Some(view);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    pub fn tasks_page(&self) -> Option<Entity<crate::tasks::TasksView>> {
        self.tasks_view.clone().filter(|_| self.page == Page::Tasks)
    }

    pub fn automations_page(&self) -> Option<Entity<crate::automations::AutomationsView>> {
        self.automations_view.clone().filter(|_| self.page == Page::Automations)
    }

    pub fn import_page(&self) -> Option<Entity<crate::importing::ImportView>> {
        self.import_view.clone().filter(|_| self.page == Page::Import)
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
                // The line that said how far it was has nothing left to say.
                this.notice = None;
                this.say(if result.is_ok() { Said::Done } else { Said::Failed }, this.describe_import(&result), cx);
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
            let placeholder = self.catalog.t("Folder.sidebar.searchPlaceholder");
            self.search.update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
            for view in self.tabs.tabs().iter().filter_map(|tab| tab.content.clone()) {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, window, cx));
            }
            if let Some(panel) = &self.changes {
                let catalog = self.catalog.clone();
                panel.update(cx, |panel, cx| panel.set_catalog(catalog, cx));
            }
            if let Some(panel) = &self.files {
                let catalog = self.catalog.clone();
                panel.update(cx, |panel, cx| panel.set_catalog(catalog, cx));
            }
            if let Some(panel) = &self.log {
                let catalog = self.catalog.clone();
                panel.update(cx, |panel, cx| panel.set_catalog(catalog, cx));
            }
            if let Some(panel) = &self.details {
                let catalog = self.catalog.clone();
                panel.update(cx, |panel, cx| panel.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.import_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.usage_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.automations_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.forge_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.tasks_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.quick_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.logs_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.mcp_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.browser_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.skills_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.packs_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.providers_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.channels_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.agent_config_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.backup_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(agents) = &self.agents {
                let catalog = self.catalog.clone();
                agents.update(cx, |agents, cx| agents.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.shell_setting {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.proxy_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.custom_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.accounts_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.fonts_view {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
            if let Some(view) = &self.tools_setting {
                let catalog = self.catalog.clone();
                view.update(cx, |view, cx| view.set_catalog(catalog, cx));
            }
        }
        cx.notify();
    }

    fn choose_language(&mut self, settings: SystemLanguageSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_language(settings.clone(), window, cx);
        if let Some(core) = self.core.clone() {
            let stored = core.in_order({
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
        // A theme may name fonts of its own: the user's choice goes over them.
        let chosen = fonts::current(cx);
        if chosen != fonts::Fonts::default() {
            fonts::apply(&chosen, cx);
        }
        cx.notify();
    }

    fn choose_appearance(&mut self, appearance: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_appearance(appearance, window, cx);
        if let Some(core) = self.core.clone() {
            let stored = core.in_order({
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
            // Kept for the next run. (A handful of small writes while the
            // window is being dragged to size; nothing waits on them.)
            let seen = self.window_state.seen((f32::from(now.0.width), f32::from(now.0.height)), now.2);
            if seen != self.window_state && self.launch.keep_window {
                self.window_state = seen;
                let data_dir = self.launch.data_dir.clone();
                std::thread::spawn(move || {
                    if let Err(error) = crate::window_state::save(&data_dir, seen) {
                        tracing::warn!("[native] the window's size was not kept: {error}");
                    }
                });
            }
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
                    Row::Pinned => div()
                        .h(rems(ROW_HEIGHT / 16.))
                        .w_full()
                        .px_3()
                        .flex()
                        .items_center()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(self.t("Folder.sidebar.sectionPinned"))
                        .into_any_element(),
                    Row::Chats => h_flex()
                        .h(rems(ROW_HEIGHT / 16.))
                        .w_full()
                        .pl_3()
                        .pr_1()
                        .items_center()
                        .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(self.t("Folder.sidebar.sectionChats")))
                        .child(
                            div().id("new-chat").test_support().flex_none().child(
                                Button::new("new-chat-button")
                                    .ghost()
                                    .xsmall()
                                    .label("+")
                                    .tooltip(self.t("Folder.sidebar.newChatAction"))
                                    .on_click(cx.listener(|this, _, _, cx| this.new_chat(None, cx))),
                            ),
                        )
                        .into_any_element(),
                    Row::Folder { folder, conversations } => self.folder_row(index, folder, conversations, cx),
                    Row::Group { group, folders } => self.group_row(index, group, folders, cx),
                    Row::Conversation(conversation) => self.conversation_row(index, conversation, cx),
                })
            })
            .collect()
    }

    fn folder_row(&self, index: usize, folder: usize, conversations: usize, cx: &mut Context<Self>) -> AnyElement {
        let detail = &self.sidebar.folders[folder];
        let id = detail.id;
        // With an alias, the alias and then its own name.
        let name: SharedString = match &detail.alias {
            Some(alias) => format!("{alias} [{}]", detail.name).into(),
            None => detail.name.clone().into(),
        };
        let collapsed = self.collapsed.contains(&id);
        // Being given an alias: the row is a box to type it in.
        if let Some((_, input)) = self.aliasing.as_ref().filter(|(aliased, _)| *aliased == id) {
            return h_flex()
                .h(rems(ROW_HEIGHT / 16.))
                .w_full()
                .px_3()
                .items_center()
                .child(div().flex_1().min_w_0().child(Input::new(input).small()))
                .into_any_element();
        }
        let (path, default_agent) = (detail.path.clone(), detail.default_agent_type);
        let open_in = |where_: &str| -> SharedString { format!("{} · {}", self.t("Folder.fileTreeTab.openIn"), self.t(where_)).into() };
        let labels = [
            self.t("Folder.conversationCard.newConversation"),
            self.t("Folder.sidebar.folderHeaderMenu.setAlias"),
            self.t("Folder.sidebar.folderHeaderMenu.setDefaultAgent"),
            self.t("Folder.sidebar.folderHeaderMenu.defaultAgentNone"),
            self.t("Folder.fileTreeTab.copyPath"),
            open_in("Folder.fileTreeTab.openInFileManager"),
            self.t("Folder.sidebar.folderHeaderMenu.removeFromWorkspace"),
            open_in("Folder.fileTreeTab.openInTerminal"),
            open_in("Folder.fileTreeTab.openInCode"),
        ];
        // How the list is arranged: the group, the colour, the place.
        let arranging = [
            self.t("Folder.sidebar.folderGroup.moveToGroup"),
            self.t("Folder.sidebar.folderGroup.removeFromGroup"),
            self.t("Folder.sidebar.folderGroup.newGroupAndMove"),
            self.t("Folder.sidebar.folderHeaderMenu.changeColor"),
            self.t("Folder.sidebar.folderHeaderMenu.useThemeColor"),
            self.t("Folder.sidebar.sectionOrderMoveUp"),
            self.t("Folder.sidebar.sectionOrderMoveDown"),
        ];
        let groups: Vec<(i32, SharedString)> = self.sidebar.groups.iter().map(|group| (group.id, group.name.clone().into())).collect();
        let in_group = detail.group_id.filter(|id| groups.iter().any(|(group, _)| group == id));
        let colour = detail.color.clone();
        let tint = crate::groups::colour_of(&detail.color, cx.theme().mode.is_dark()).map(rgb);
        // A worktree stands under its repository and has no place of its own to move from.
        let (inside, is_worktree) = (self.inside.get(index).copied().unwrap_or(false), detail.parent_id.is_some());
        let (shell, agents) = (cx.entity().downgrade(), self.choices.clone());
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
            .when(is_worktree, |row| row.child(div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child("↳")))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).when_some(tint, |name, tint| name.text_color(tint)).child(name));
        h_flex()
            .id(("folder-row", index))
            .h(rems(ROW_HEIGHT / 16.))
            .w_full()
            .when(inside, |row| row.pl_6())
            .when(!inside, |row| row.pl_3())
            .pr_1()
            .gap_2()
            .items_center()
            .hover(|style| style.bg(cx.theme().accent))
            .context_menu(move |menu, window, cx| {
                let [new, alias, default, none, copy, reveal, remove, terminal, code] = labels.clone();
                let [to_group, no_group, new_group, change_colour, no_colour, up, down] = arranging.clone();
                let (grouping, colouring, moving_up, moving_down) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
                let (groups, colour) = (groups.clone(), colour.clone());
                let on = |act: fn(&mut Shell, i32, &mut Context<Shell>)| {
                    let shell = shell.clone();
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = shell.update(cx, |this, cx| act(this, id, cx));
                    }
                };
                let (to_alias, to_agents, agents, path, shown) = (shell.clone(), shell.clone(), agents.clone(), path.clone(), path.clone());
                let (to_terminal, to_code, for_terminal, for_code) = (shell.clone(), shell.clone(), path.clone(), path.clone());
                menu.item(PopupMenuItem::new(new).on_click(on(|this, id, cx| this.new_conversation(id, None, cx))))
                    .item(PopupMenuItem::new(alias).on_click(move |_, window, cx| {
                        // Once the menu has closed: it takes the focus back as it goes.
                        let shell = to_alias.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |this, cx| this.begin_alias(id, window, cx));
                        });
                    }))
                    .submenu(default, window, cx, move |mut menu, _, _| {
                        let choose = |agent: Option<AgentType>| {
                            let shell = to_agents.clone();
                            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                let _ = shell.update(cx, |this, cx| this.set_default_agent(id, agent, cx));
                            }
                        };
                        menu = menu.item(PopupMenuItem::new(none.clone()).checked(default_agent.is_none()).on_click(choose(None)));
                        for agent in &agents {
                            let item = PopupMenuItem::new(agent.to_string()).checked(default_agent == Some(*agent));
                            menu = menu.item(item.on_click(choose(Some(*agent))));
                        }
                        menu
                    })
                    .separator()
                    .submenu(to_group, window, cx, move |mut menu, _, _| {
                        let put = |group: Option<i32>| {
                            let shell = grouping.clone();
                            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                let _ = shell.update(cx, |this, cx| this.move_to_group(id, group, cx));
                            }
                        };
                        for (group, name) in &groups {
                            menu = menu.item(PopupMenuItem::new(name.clone()).checked(in_group == Some(*group)).on_click(put(Some(*group))));
                        }
                        if !groups.is_empty() {
                            menu = menu.separator();
                        }
                        let naming = grouping.clone();
                        menu.item(PopupMenuItem::new(no_group.clone()).checked(in_group.is_none()).on_click(put(None))).item(PopupMenuItem::new(new_group.clone()).on_click(
                            move |_, window, cx| {
                                // Once the menu has closed: it takes the focus back as it goes.
                                let shell = naming.clone();
                                window.defer(cx, move |window, cx| {
                                    let _ = shell.update(cx, |this, cx| this.begin_group_name(GroupNamed::New { folder: Some(id) }, window, cx));
                                });
                            },
                        ))
                    })
                    .submenu(change_colour, window, cx, move |mut menu, _, _| {
                        let paint = |to: &'static str| {
                            let shell = colouring.clone();
                            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                let _ = shell.update(cx, |this, cx| this.set_folder_colour(id, to, cx));
                            }
                        };
                        menu = menu.item(PopupMenuItem::new(no_colour.clone()).checked(crate::groups::colour_of(&colour, false).is_none()).on_click(paint(crate::groups::INHERIT)));
                        for (name, _, _) in crate::groups::COLOURS {
                            menu = menu.item(PopupMenuItem::new(name).checked(colour == name).on_click(paint(name)));
                        }
                        menu
                    })
                    .when(!is_worktree, |menu| {
                        menu.item(PopupMenuItem::new(up).on_click(move |_, _, cx| {
                            let _ = moving_up.update(cx, |this, cx| this.move_in_list(crate::groups::Moved::Folder(id), true, cx));
                        }))
                        .item(PopupMenuItem::new(down).on_click(move |_, _, cx| {
                            let _ = moving_down.update(cx, |this, cx| this.move_in_list(crate::groups::Moved::Folder(id), false, cx));
                        }))
                    })
                    .separator()
                    .item(PopupMenuItem::new(copy).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(path.clone()))))
                    .item(PopupMenuItem::new(reveal).on_click(move |_, _, cx| cx.reveal_path(std::path::Path::new(&shown))))
                    .item(PopupMenuItem::new(terminal).on_click(move |_, _, cx| {
                        let _ = to_terminal.update(cx, |this, cx| this.new_terminal_in(for_terminal.clone(), None, cx));
                    }))
                    .item(PopupMenuItem::new(code).on_click(move |_, _, cx| {
                        let _ = to_code.update(cx, |this, cx| this.open_in_code(for_code.clone(), cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new(remove).on_click(on(|this, id, cx| this.remove_folder(id, cx))))
            })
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

    /// The header of a group of folders: its name in its colour and how
    /// many folders it has; a click folds them away. While it is being
    /// renamed the row is a box for the name, and while it is asked about
    /// it says what removing it would do.
    fn group_row(&self, index: usize, group: usize, folders: usize, cx: &mut Context<Self>) -> AnyElement {
        let detail = &self.sidebar.groups[group];
        let id = detail.id;
        let row = h_flex().h(rems(ROW_HEIGHT / 16.)).w_full().pl_3().pr_1().gap_2().items_center();
        if let Some((_, input)) = self.naming_group.as_ref().filter(|(named, _)| *named == GroupNamed::Renamed(id)) {
            return row.child(div().id("group-name").test_support().flex_1().min_w_0().child(Input::new(input).small())).into_any_element();
        }
        if self.removing_group == Some(id) {
            let asks = self.catalog.tf("Folder.sidebar.folderGroup.deleteConfirmDescription", &[("name", detail.name.as_str().into()), ("count", folders.into())]);
            return row
                .child(div().flex_1().min_w_0().truncate().text_xs().text_color(cx.theme().danger).child(asks))
                .child(div().id("group-remove-confirm").test_support().flex_none().child(
                    Button::new(("group-remove-confirm", index)).danger().xsmall().label(self.t("Folder.sidebar.folderGroup.delete")).on_click(cx.listener(move |this, _, _, cx| this.remove_group(id, cx))),
                ))
                .child(Button::new(("group-keep", index)).ghost().xsmall().label(self.t("SkillsSettings.actions.cancel")).on_click(cx.listener(|this, _, _, cx| this.keep_group(cx))))
                .into_any_element();
        }
        let folded = self.collapsed_groups.contains(&id);
        let tint = crate::groups::colour_of(&detail.color, cx.theme().mode.is_dark()).map(rgb);
        let colour = detail.color.clone();
        let labels = [
            self.t("Folder.sidebar.folderGroup.rename"),
            self.t("Folder.sidebar.folderHeaderMenu.changeColor"),
            self.t("Folder.sidebar.folderHeaderMenu.useThemeColor"),
            self.t("Folder.sidebar.sectionOrderMoveUp"),
            self.t("Folder.sidebar.sectionOrderMoveDown"),
            self.t("Folder.sidebar.folderGroup.delete"),
        ];
        let shell = cx.entity().downgrade();
        row.id(("group-row", index))
            .test_support()
            .cursor_pointer()
            .hover(|style| style.bg(cx.theme().accent))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(id, cx)))
            .context_menu(move |menu, window, cx| {
                let [rename, change_colour, no_colour, up, down, remove] = labels.clone();
                let (renaming, colouring, moving_up, moving_down, removing, colour) = (shell.clone(), shell.clone(), shell.clone(), shell.clone(), shell.clone(), colour.clone());
                menu.item(PopupMenuItem::new(rename).on_click(move |_, window, cx| {
                    // Once the menu has closed: it takes the focus back as it goes.
                    let shell = renaming.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |this, cx| this.begin_group_name(GroupNamed::Renamed(id), window, cx));
                    });
                }))
                .submenu(change_colour, window, cx, move |mut menu, _, _| {
                    let paint = |to: &'static str| {
                        let shell = colouring.clone();
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = shell.update(cx, |this, cx| this.set_group_colour(id, to, cx));
                        }
                    };
                    menu = menu.item(PopupMenuItem::new(no_colour.clone()).checked(crate::groups::colour_of(&colour, false).is_none()).on_click(paint(crate::groups::INHERIT)));
                    for (name, _, _) in crate::groups::COLOURS {
                        menu = menu.item(PopupMenuItem::new(name).checked(colour == name).on_click(paint(name)));
                    }
                    menu
                })
                .item(PopupMenuItem::new(up).on_click(move |_, _, cx| {
                    let _ = moving_up.update(cx, |this, cx| this.move_in_list(crate::groups::Moved::Group(id), true, cx));
                }))
                .item(PopupMenuItem::new(down).on_click(move |_, _, cx| {
                    let _ = moving_down.update(cx, |this, cx| this.move_in_list(crate::groups::Moved::Group(id), false, cx));
                }))
                .separator()
                .item(PopupMenuItem::new(remove).on_click(move |_, _, cx| {
                    let _ = removing.update(cx, |this, cx| this.ask_to_remove_group(id, cx));
                }))
            })
            .child(div().w_3().text_xs().text_color(cx.theme().muted_foreground).child(if folded { "▸" } else { "▾" }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(tint.map(Into::into).unwrap_or(cx.theme().muted_foreground))
                    .child(SharedString::from(detail.name.clone())),
            )
            .child(div().flex_none().pr_2().text_xs().text_color(cx.theme().muted_foreground).child(folders.to_string()))
            .into_any_element()
    }

    fn conversation_row(&self, index: usize, conversation: usize, cx: &mut Context<Self>) -> AnyElement {
        let summary = &self.sidebar.conversations[conversation];
        let id = summary.id;
        let selected = self.selected() == Some(id);
        let dot = match summary.status.as_str() {
            "in_progress" => cx.theme().primary,
            "pending_review" => cx.theme().warning,
            _ => cx.theme().border,
        };
        let row = h_flex()
            .id(("conversation", index))
            .h(rems(ROW_HEIGHT / 16.))
            .w_full()
            // Set in with its folder, where that stands inside a group.
            .when(self.inside.get(index).copied().unwrap_or(false), |row| row.pl_10())
            .when(!self.inside.get(index).copied().unwrap_or(false), |row| row.pl_7())
            .pr_3()
            .gap_2()
            .items_center()
            .when(selected, |row| row.bg(cx.theme().accent))
            .hover(|style| style.bg(cx.theme().accent))
            .child(div().flex_none().size_2().rounded_full().bg(dot));

        // Being renamed: the title is a box to type in.
        if let Some((_, input)) = self.renaming.as_ref().filter(|(renamed, _)| *renamed == id) {
            return row.child(div().flex_1().min_w_0().child(Input::new(input).small())).into_any_element();
        }
        // Being given a new tag: a box for its name.
        if let Some((_, input)) = self.tagging.as_ref().filter(|(tagged, _)| *tagged == id) {
            return row.child(div().flex_1().min_w_0().child(Input::new(input).small())).into_any_element();
        }
        // Asked whether to delete it.
        if self.deleting == Some(id) {
            return row
                .child(div().flex_1().min_w_0().truncate().text_sm().child(self.title_of(summary)))
                .child(
                    div().id(SharedString::from(format!("delete-confirm-{id}"))).test_support().flex_none().child(
                        Button::new(("delete-confirm", index))
                            .danger()
                            .xsmall()
                            .label(self.t("Folder.conversationCard.delete"))
                            .on_click(cx.listener(move |this, _, _, cx| this.delete_conversation(id, cx))),
                    ),
                )
                .child(
                    Button::new(("delete-cancel", index))
                        .ghost()
                        .xsmall()
                        .label(self.t("Folder.sidebar.folderHeaderMenu.setAliasCancel"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.deleting = None;
                            cx.notify();
                        })),
                )
                .into_any_element();
        }

        let pinned = summary.pinned_at.is_some();
        let done = summary.status.as_str() == "completed";
        let (rename, pin, delete, mark) = (
            self.t("Folder.conversationCard.rename"),
            self.t(if pinned { "Folder.conversationCard.unpin" } else { "Folder.conversationCard.pin" }),
            self.t("Folder.conversationCard.delete"),
            self.t(if done { "Folder.conversationCard.reopen" } else { "Folder.conversationCard.markCompleted" }),
        );
        let shell = cx.entity().downgrade();
        // Its tags: a dot each for the first few, and for the menu, each tag with whether it has it.
        let its: Vec<&crate::core::Tag> = self.sidebar.tags.iter().filter(|tag| summary.tag_ids.contains(&tag.id)).collect();
        let dots = its.iter().take(4).map(|tag| div().flex_none().size_2().rounded_full().bg(tag_colour(&tag.colour)));
        let offered: Vec<(i32, String, bool)> = self
            .sidebar
            .tags
            .iter()
            .filter(|tag| tag.folder.is_none() || tag.folder == Some(summary.folder_id))
            .map(|tag| (tag.id, tag.name.clone(), summary.tag_ids.contains(&tag.id)))
            .collect();
        let (tags_label, new_tag) = (self.t("ConversationTags.tags"), self.t("ConversationTags.newTag"));
        row.cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open_conversation(id, cx)))
            .child(div().flex_1().min_w_0().truncate().text_sm().child(self.title_of(summary)))
            .children(dots)
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(short_time(summary.updated_at)),
            )
            .context_menu(move |menu, window, cx| {
                let (to_rename, to_pin, to_delete, to_mark) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
                let (to_tag, to_name, offered, new_tag) = (shell.clone(), shell.clone(), offered.clone(), new_tag.clone());
                let menu = menu.submenu(tags_label.clone(), window, cx, move |mut menu, _, _| {
                    for (tag, name, has) in &offered {
                        let (shell, tag, has) = (to_tag.clone(), *tag, *has);
                        menu = menu.item(PopupMenuItem::new(name.clone()).checked(has).on_click(move |_, _, cx| {
                            let _ = shell.update(cx, |this, cx| this.set_tag(id, tag, !has, cx));
                        }));
                    }
                    let shell = to_name.clone();
                    menu.separator().item(PopupMenuItem::new(new_tag.clone()).on_click(move |_, window, cx| {
                        // Once the menus have closed: they take the focus back as they go.
                        let shell = shell.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |this, cx| this.begin_tag(id, window, cx));
                        });
                    }))
                });
                menu.item(PopupMenuItem::new(rename.clone()).on_click(move |_, window, cx| {
                    // Once the menu has closed: it takes the focus back as it goes.
                    let shell = to_rename.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = shell.update(cx, |this, cx| this.begin_rename(id, window, cx));
                    });
                }))
                .item(PopupMenuItem::new(pin.clone()).on_click(move |_, _, cx| {
                    let _ = to_pin.update(cx, |this, cx| this.pin_conversation(id, !pinned, cx));
                }))
                .item(PopupMenuItem::new(mark.clone()).on_click(move |_, _, cx| {
                    let _ = to_mark.update(cx, |this, cx| this.set_conversation_done(id, !done, cx));
                }))
                .separator()
                .item(PopupMenuItem::new(delete.clone()).on_click(move |_, _, cx| {
                    let _ = to_delete.update(cx, |this, cx| this.ask_delete(id, cx));
                }))
            })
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
            .child(div().flex_1().font_weight(FontWeight::BOLD).child(self.t("Folder.sidebar.title")))
            .child(
                div().id("open-folder").test_support().child(
                    Button::new("open-folder")
                        .ghost()
                        .small()
                        .label(self.t("Folder.sidebar.openFolder"))
                        .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                ),
            )
            // The rarer ways of getting something into the list.
            .child({
                let shell = cx.entity().downgrade();
                let (import, clone, chat, group) = (
                    self.t(if self.importing { "Folder.sidebar.importing" } else { "Folder.sidebar.importLocalSessions" }),
                    self.t("Folder.cloneDialog.title"),
                    self.t("Folder.sidebar.newChatAction"),
                    self.t("Folder.sidebar.folderGroup.newGroup"),
                );
                div().id("sidebar-more").test_support().child(Button::new("sidebar-more-button").ghost().small().label("⋯").dropdown_menu(move |menu, _, _| {
                    let (to_import, to_clone, to_chat, to_group) = (shell.clone(), shell.clone(), shell.clone(), shell.clone());
                    menu.item(PopupMenuItem::new(chat.clone()).on_click(move |_, _, cx| {
                        let _ = to_chat.update(cx, |this, cx| this.new_chat(None, cx));
                    }))
                    .item(PopupMenuItem::new(group.clone()).on_click(move |_, window, cx| {
                        // Once the menu has closed: it takes the focus back as it goes.
                        let shell = to_group.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |this, cx| this.begin_group_name(GroupNamed::New { folder: None }, window, cx));
                        });
                    }))
                    .item(PopupMenuItem::new(import.clone()).on_click(move |_, _, cx| {
                        let _ = to_import.update(cx, |this, cx| this.toggle_import_page(cx));
                    }))
                    .item(PopupMenuItem::new(clone.clone()).on_click(move |_, window, cx| {
                        // Once the menu has closed: it takes the focus back as it goes.
                        let shell = to_clone.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = shell.update(cx, |this, cx| {
                                if !this.is_cloning() {
                                    this.toggle_clone(window, cx);
                                }
                            });
                        });
                    }))
                }))
            });
        let search = div().flex_none().px_2().py_1().child(
            div().id("sidebar-search").test_support().child(Input::new(&self.search).small().cleanable(true)),
        );
        // A group that is not there yet has no row to be named in: its box is over the list.
        let new_group = self.naming_group.as_ref().filter(|(named, _)| matches!(named, GroupNamed::New { .. })).map(|(_, input)| {
            div().flex_none().px_2().pb_1().child(div().id("group-name").test_support().child(Input::new(input).small()))
        });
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
        // The pages there are to go to: more of them than fit on one line.
        let footer = h_flex()
            .flex_none()
            .flex_wrap()
            .p_2()
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("settings")
                    .ghost()
                    .small()
                    .selected(self.page == Page::Settings)
                    .label(self.t("SettingsShell.title"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
            )
            .child(
                div().id("usage-toggle").test_support().child(
                    Button::new("usage-toggle-button")
                        .ghost()
                        .small()
                        .selected(self.page == Page::Usage)
                        .label(self.t("TokenUsage.title"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_usage_page(cx))),
                ),
            )
            .child(
                div().id("automations-toggle").test_support().child(
                    Button::new("automations-toggle-button")
                        .ghost()
                        .small()
                        .selected(self.page == Page::Automations)
                        .label(self.t("Automations.title"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_automations_page(cx))),
                ),
            )
            .child(
                div().id("tasks-toggle").test_support().child(
                    Button::new("tasks-toggle-button")
                        .ghost()
                        .small()
                        .selected(self.page == Page::Tasks)
                        .label(self.t("Tasks.title"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_tasks_page(cx))),
                ),
            )
            .child(
                div().id("forge-toggle").test_support().child(
                    Button::new("forge-toggle-button")
                        .ghost()
                        .small()
                        .selected(self.page == Page::Forge)
                        .label(self.t("Forge.title"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_forge_page(cx))),
                ),
            );
        v_flex()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(header)
            .children(self.render_clone(cx))
            .child(search)
            .children(new_group)
            .children(self.render_tags(cx))
            .child(body)
            .child(footer)
    }

    /// The tabs' titles and states, read out of the views that exist.
    fn tab_labels(&self, cx: &mut Context<Self>) -> Vec<(SharedString, bool, bool)> {
        self.tabs
            .tabs()
            .iter()
            .map(|tab| match &tab.content {
                Some(view) => {
                    let view = view.read(cx);
                    (view.title(), view.is_busy(), view.needs_attention())
                }
                // Not looked at since it was restored: nothing runs in it.
                None => {
                    let summary = tab
                        .spec
                        .conversation_id
                        .and_then(|id| self.sidebar.conversations.iter().find(|conversation| conversation.id == id));
                    let title = match summary {
                        Some(summary) => self.title_of(summary),
                        None => self.t("Folder.sidebar.newConversation"),
                    };
                    (title, false, false)
                }
            })
            .collect()
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let front = self.tabs.active();
        let labels = self.tab_labels(cx);
        let tabs = labels.into_iter().enumerate().map(|(index, (title, busy, asking))| {
            let is_front = front == Some(index);
            let dot = match (asking, busy) {
                (true, _) => Some(cx.theme().warning),
                (false, true) => Some(cx.theme().primary),
                (false, false) => None,
            };
            let armed = self.closing == Some(index);
            let labels = [
                self.t("Folder.tabs.close"),
                self.t("Folder.tabs.closeOthers"),
                self.t("Folder.tabs.closeAll"),
                self.t(if self.tiled { "Folder.tabs.untileDisplay" } else { "Folder.tabs.tileDisplay" }),
            ];
            let tiled = self.tiled;
            let (shell, dragged) = (cx.entity().downgrade(), DraggedTab { index, title: title.clone() });
            h_flex()
                .id(("tab-frame", index))
                .flex_none()
                .max_w(px(220.))
                .h_full()
                .pl_3()
                .pr_1()
                .gap_2()
                .items_center()
                .border_r_1()
                .border_color(cx.theme().border)
                .when(is_front, |tab| tab.bg(cx.theme().background))
                .when(!is_front, |tab| tab.text_color(cx.theme().muted_foreground))
                // Dragged onto another tab, it takes that tab's place.
                .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                .drag_over::<DraggedTab>(|tab, _, _, cx| tab.bg(cx.theme().accent))
                .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| this.move_tab(dragged.index, index, cx)))
                .context_menu(move |menu, _, _| {
                    let [close, others, all, tile] = labels.clone();
                    let on = |act: fn(&mut Shell, usize, &mut Context<Shell>)| {
                        let shell = shell.clone();
                        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = shell.update(cx, |this, cx| act(this, index, cx));
                        }
                    };
                    let tiling = shell.clone();
                    menu.item(PopupMenuItem::new(close).on_click(on(|this, index, cx| this.close_tab(index, cx))))
                        .item(PopupMenuItem::new(others).on_click(on(|this, index, cx| this.close_tabs_but(Some(index), cx))))
                        .item(PopupMenuItem::new(all).on_click(on(|this, _, cx| this.close_tabs_but(None, cx))))
                        .separator()
                        // All of them on screen at once, or back to one.
                        .item(PopupMenuItem::new(tile).on_click(move |_, _, cx| {
                            let _ = tiling.update(cx, |this, cx| this.set_tiled(!tiled, cx));
                        }))
                })
                .child(
                    h_flex()
                        .id(SharedString::from(format!("tab-{index}")))
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.activate_tab(index, cx)))
                        .children(dot.map(|color| div().flex_none().size_2().rounded_full().bg(color)))
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(title)),
                )
                .child(
                    div().id(SharedString::from(format!("tab-close-{index}"))).test_support().flex_none().child(
                        Button::new(("tab-close", index))
                            .ghost()
                            .xsmall()
                            // Something is under way in it: pressed once, it asks.
                            .label(if armed { self.t("Folder.tabs.close") } else { "×".into() })
                            .when(armed, |button| button.danger())
                            .on_click(cx.listener(move |this, _, _, cx| this.close_tab(index, cx))),
                    ),
                )
        });
        h_flex()
            .id("tab-bar")
            .flex_none()
            .h_9()
            .w_full()
            .overflow_x_scroll()
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .children(tabs)
    }

    fn render_conversation(&self, cx: &mut Context<Self>) -> AnyElement {
        let front = self.tabs.active_tab().and_then(|tab| tab.content.clone());
        if self.tabs.is_empty() {
            return self.render_welcome(cx);
        }
        // Side by side: every conversation that is open, each in a column
        // of its own, the one in front marked. With more than fit, the row
        // is scrolled sideways rather than squeezing them unreadable.
        if self.tiled && self.tabs.len() > 1 {
            let active = self.tabs.active();
            let views: Vec<(usize, Entity<ConversationView>)> = self.tabs.tabs().iter().enumerate().filter_map(|(index, tab)| Some((index, tab.content.clone()?))).collect();
            let bar = self.render_tab_bar(cx);
            let (border, marked) = (cx.theme().border, cx.theme().primary);
            let tiles: Vec<AnyElement> = views.into_iter().map(|(index, view)| {
                div()
                    .id(("tile", index))
                    .test_support()
                    .flex_1()
                    .min_w(px(TILE_MIN_WIDTH))
                    .h_full()
                    .border_r_1()
                    .border_t_2()
                    .border_color(border)
                    .when(active == Some(index), |tile| tile.border_color(marked))
                    // A click anywhere in it brings its tab to the front:
                    // the panels beside the conversations follow that one.
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if this.tabs.active() != Some(index) {
                            this.tabs.activate(index);
                            this.tabs_changed(cx);
                        }
                    }))
                    .child(view)
                    .into_any_element()
            }).collect();
            return v_flex()
                .size_full()
                .child(bar)
                .child(h_flex().id("tiles").flex_1().min_h_0().w_full().overflow_x_scroll().children(tiles))
                .into_any_element();
        }
        v_flex()
            .size_full()
            .child(self.render_tab_bar(cx))
            .child(div().flex_1().min_h_0().children(front))
            .into_any_element()
    }

    /// With no conversation open: a greeting, the ways to begin, and one
    /// thing worth knowing about the application.
    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let start = |id: &'static str, label: SharedString| Button::new(SharedString::from(format!("{id}-button"))).small().outline().label(label);
        let ways = h_flex()
            .gap_2()
            .flex_wrap()
            .justify_center()
            .child(
                div()
                    .id("welcome-open-folder")
                    .test_support()
                    .child(start("welcome-open-folder", self.t("Folder.sidebar.openFolder")).on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)))),
            )
            .child(
                div()
                    .id("welcome-chat")
                    .test_support()
                    .child(start("welcome-chat", self.t("Folder.sidebar.newChatAction")).on_click(cx.listener(|this, _, _, cx| this.new_chat(None, cx)))),
            )
            .child(
                div().id("welcome-clone").test_support().child(start("welcome-clone", self.t("Folder.cloneDialog.title")).on_click(cx.listener(|this, _, window, cx| {
                    if !this.is_cloning() {
                        this.toggle_clone(window, cx);
                    }
                }))),
            )
            .child(
                div()
                    .id("welcome-tasks")
                    .test_support()
                    .child(start("welcome-tasks", self.t("Tasks.title")).on_click(cx.listener(|this, _, _, cx| this.toggle_tasks_page(cx)))),
            )
            .child(
                div()
                    .id("welcome-automations")
                    .test_support()
                    .child(start("welcome-automations", self.t("Automations.title")).on_click(cx.listener(|this, _, _, cx| this.toggle_automations_page(cx)))),
            );
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_4()
            .p_6()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child(plain(&self.catalog.t("Folder.chat.welcomePanel.greeting"))))
            .child(div().text_sm().text_color(muted).child(self.catalog.tf(
                "Folder.sidebar.conversationCountUnit",
                &[("count", self.listed_conversations().len().into())],
            )))
            .child(ways)
            .child(div().max_w(px(560.)).text_xs().text_color(muted).child(plain(&self.catalog.t(&tip_key(today())))))
            .into_any_element()
    }

    /// Show the settings page, at this part of it.
    pub fn show_settings(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.page != Page::Settings {
            self.toggle_settings(cx);
        }
        self.section = section;
        // What looks at the machine does so when its part comes up, not
        // because the page was opened: the log, and what agents are installed.
        if let (Section::Logs, Some(view)) = (section, &self.logs_view) {
            view.update(cx, |view, cx| view.refresh(cx));
        }
        if let (Section::Agents, Some(view)) = (section, &self.agents) {
            view.update(cx, |view, cx| view.show(cx));
        }
        if let (Section::Agents, Some(view)) = (section, &self.custom_view) {
            view.update(cx, |view, cx| view.show(cx));
        }
        if let (Section::Backup, Some(view)) = (section, &self.backup_view) {
            view.update(cx, |view, cx| view.show(cx));
        }
        if let (Section::AgentConfig, Some(view)) = (section, &self.agent_config_view) {
            // The agents that are switched on may have changed since the page was made.
            let agents = self.skilled_agents();
            view.update(cx, |view, cx| view.set_agents(agents, cx));
        }
        if let (Section::VersionControl, Some(view)) = (section, &self.accounts_view) {
            view.update(cx, |view, cx| view.show(cx));
        }
        if let (Section::Browser, Some(view)) = (section, &self.browser_view) {
            view.update(cx, |view, cx| view.show(cx));
        }
        if let (Section::Skills, Some(view)) = (section, &self.skills_view) {
            // The agents that are switched on and the folders that are open
            // may have changed since the page was made.
            let (skilled, folders) = (self.skilled_agents(), self.folder_paths());
            view.update(cx, |view, cx| {
                view.set_choices(skilled, folders, cx);
                view.show(cx);
            });
        }
        if let (Section::SkillPacks, Some(view)) = (section, &self.packs_view) {
            let skilled = self.skilled_agents();
            view.update(cx, |view, cx| {
                view.set_agents(skilled, cx);
                view.show(cx);
            });
        }
        if let (Section::Providers, Some(view)) = (section, &self.providers_view) {
            view.update(cx, |view, cx| view.show(cx));
        }
        if let (Section::Channels, Some(view)) = (section, &self.channels_view) {
            view.update(cx, |view, cx| view.show(cx));
        }
        if let (Section::Mcp, Some(view)) = (section, &self.mcp_view) {
            view.update(cx, |view, cx| view.show(cx));
        }
        cx.notify();
    }

    pub fn settings_section(&self) -> Section {
        self.section
    }

    pub fn quick_view(&self) -> Option<Entity<crate::quick::QuickView>> {
        self.quick_view.clone()
    }

    /// The panel of what git says changed, while it is open.
    pub fn changes_panel(&self) -> Option<Entity<ChangesView>> {
        self.changes.clone()
    }

    pub fn browser_view(&self) -> Option<Entity<crate::browser::BrowserView>> {
        self.browser_view.clone()
    }

    pub fn skills_view(&self) -> Option<Entity<crate::skills::SkillsView>> {
        self.skills_view.clone()
    }

    pub fn packs_view(&self) -> Option<Entity<crate::packs::PacksView>> {
        self.packs_view.clone()
    }

    pub fn providers_view(&self) -> Option<Entity<crate::providers::ProvidersView>> {
        self.providers_view.clone()
    }

    pub fn channels_view(&self) -> Option<Entity<crate::channels::ChannelsView>> {
        self.channels_view.clone()
    }

    pub fn agent_config_view(&self) -> Option<Entity<crate::agent_config::AgentConfigView>> {
        self.agent_config_view.clone()
    }

    pub fn backup_view(&self) -> Option<Entity<crate::backup::BackupView>> {
        self.backup_view.clone()
    }

    /// The agents whose skills the settings page offers: the ones switched
    /// on that the application comes knowing. (Where an agent registered by
    /// hand keeps its skills is not something the core knows.)
    fn skilled_agents(&self) -> Vec<(AgentType, SharedString)> {
        self.choices.iter().filter(|agent| !matches!(agent, AgentType::Custom(_))).map(|agent| (*agent, agent.to_string().into())).collect()
    }

    /// The folders that are open, by their paths, with their names.
    fn folder_paths(&self) -> Vec<(String, SharedString)> {
        let open = self.sidebar.folders.iter().filter(|detail| !self.sidebar.closed.contains(&detail.id));
        open.map(|detail| (detail.path.clone(), detail.alias.clone().unwrap_or_else(|| detail.name.clone()).into())).collect()
    }

    pub fn logs_view(&self) -> Option<Entity<crate::logs::LogsView>> {
        self.logs_view.clone()
    }

    pub fn mcp_view(&self) -> Option<Entity<crate::mcp::McpView>> {
        self.mcp_view.clone()
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let section = |title: SharedString| div().text_sm().font_weight(FontWeight::BOLD).child(title);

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

        // The parts down the left; the one chosen beside them.
        let nav = Section::ALL.map(|part| {
            div().id(SharedString::from(format!("settings-nav-{}", part.key()))).test_support().child(
                Button::new(SharedString::from(format!("settings-nav-button-{}", part.key())))
                    .ghost()
                    .small()
                    .w_full()
                    .selected(self.section == part)
                    .label(self.t(&part.label()))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_settings(part, cx))),
            )
        });
        let nav = v_flex()
            .flex_none()
            .w_40()
            .h_full()
            .p_3()
            .gap_1()
            .border_r_1()
            .border_color(cx.theme().border)
            .child(div().px_2().pb_2().text_lg().font_weight(FontWeight::BOLD).child(self.t("SettingsShell.title")))
            .children(nav);
        let page = v_flex().id("settings-page").flex_1().min_w_0().h_full().overflow_y_scroll().p_6().gap_4();
        let page = match self.section {
            Section::Appearance => page
                .child(section(self.t("AppearanceSettings.themeMode")))
                .child(h_flex().gap_2().children(appearance))
                .children(self.fonts_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::Agents => page
                .children(self.agents.clone().map(|agents| div().max_w(px(860.)).child(agents)))
                .children(self.custom_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::AgentConfig => page.children(self.agent_config_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::Backup => page.children(self.backup_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::Collaboration => page.children(self.tools_setting.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::VersionControl => page.children(self.accounts_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::Browser => page.children(self.browser_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::Skills => page.children(self.skills_view.clone().map(|view| div().max_w(px(1080.)).child(view))),
            Section::SkillPacks => page.children(self.packs_view.clone().map(|view| div().max_w(px(1080.)).child(view))),
            Section::Providers => page.children(self.providers_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::Channels => page.children(self.channels_view.clone().map(|view| div().max_w(px(960.)).child(view))),
            Section::System => {
                let (on, can) = self.autostart();
                page.children(self.shell_setting.clone().map(|view| div().max_w(px(860.)).child(view)))
                    .children(self.proxy_view.clone().map(|view| div().max_w(px(860.)).child(view)))
                    .child(section(self.t("SystemSettings.autostartTitle")))
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                div().id("autostart-toggle").test_support().child(
                                    Button::new("autostart-toggle-button")
                                        .small()
                                        .when(on, |button| button.primary())
                                        .disabled(!can)
                                        .label(self.t(if on { "AcpAgentSettings.status.enabled" } else { "AcpAgentSettings.status.disabled" }))
                                        .on_click(cx.listener(move |this, _, _, cx| this.set_autostart(!on, cx))),
                                ),
                            )
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(self.t("SystemSettings.autostartDescription"))),
                    )
            }
            Section::QuickMessages => page.children(self.quick_view.clone().map(|view| div().max_w(px(860.)).child(view))),
            Section::Logs => page.children(self.logs_view.clone().map(|view| div().max_w(px(980.)).child(view))),
            Section::Mcp => page.children(self.mcp_view.clone().map(|view| div().max_w(px(980.)).child(view))),
            Section::Shortcuts => {
                let chosen = keys::chosen(cx);
                let (muted, mono) = (cx.theme().muted, cx.theme().mono_font_family.clone());
                let chip = move |chord: &str| div().flex_none().px_2().rounded_md().bg(muted).text_xs().font_family(mono.clone()).child(keys::written(chord));
                let row = || h_flex().max_w(px(640.)).py_1().gap_3().items_center().border_b_1().border_color(cx.theme().border);
                // The ones that can be changed: a button with the chords, which waits for another when pressed.
                let rows: Vec<AnyElement> = keys::SHORTCUTS
                    .iter()
                    .enumerate()
                    .map(|(index, shortcut)| {
                        let (id, waiting) = (shortcut.id, self.recording == Some(shortcut.id));
                        let chords = keys::chords_of(shortcut, &chosen);
                        let shown: SharedString = match (waiting, chords.is_empty()) {
                            (true, _) => self.t("ShortcutSettings.recording"),
                            (false, true) => self.t("ShortcutSettings.unassigned"),
                            (false, false) => chords.iter().map(|chord| keys::written(chord)).collect::<Vec<_>>().join("  ").into(),
                        };
                        row()
                            .child(div().flex_1().min_w_0().text_sm().child(self.t(shortcut.name)))
                            .when(chosen.contains_key(id), |row| {
                                row.child(div().id(("shortcut-reset", index)).test_support().flex_none().child(
                                    Button::new(("shortcut-reset-button", index))
                                        .ghost()
                                        .xsmall()
                                        .label(self.t("ShortcutSettings.resetDefault"))
                                        .on_click(cx.listener(move |this, _, _, cx| this.set_shortcut(id, None, cx))),
                                ))
                            })
                            .child(div().id(("shortcut-record", index)).test_support().flex_none().child(
                                Button::new(("shortcut-record-button", index))
                                    .xsmall()
                                    .when(waiting, |button| button.primary())
                                    .when(!waiting, |button| button.outline())
                                    .label(shown)
                                    .on_click(cx.listener(move |this, _, window, cx| this.record_shortcut(id, window, cx))),
                            ))
                            .into_any_element()
                    })
                    .collect();
                let fixed = keys::FIXED.iter().map(|(name, chords)| {
                    // Nine tabs, nine chords: the first and the last say it.
                    let shown: Vec<&str> = if chords.len() > 2 { vec![chords[0], "…", chords[chords.len() - 1]] } else { chords.to_vec() };
                    row()
                        .child(div().flex_1().min_w_0().text_sm().text_color(cx.theme().muted_foreground).child(self.t(name)))
                        .children(shown.into_iter().map(|chord| if chord == "…" { div().flex_none().text_xs().child("…") } else { chip(chord) }))
                });
                page.child(
                    h_flex()
                        .max_w(px(640.))
                        .items_center()
                        .child(div().flex_1().child(section(self.t("ShortcutSettings.sectionTitle"))))
                        .child(div().id("shortcuts-reset").test_support().flex_none().child(
                            Button::new("shortcuts-reset-button")
                                .ghost()
                                .xsmall()
                                .label(self.t("ShortcutSettings.resetDefault"))
                                .disabled(chosen.is_empty())
                                .on_click(cx.listener(|this, _, _, cx| this.reset_shortcuts(cx))),
                        )),
                )
                .child(div().max_w(px(640.)).text_xs().text_color(cx.theme().muted_foreground).child(self.t("ShortcutSettings.recordInstruction")))
                // What has the keyboard while a chord is waited for. Only
                // for as long as one is waited for do the chords that do
                // things arrive here as keys: after that they do them again,
                // the one just chosen among them.
                .child(
                    v_flex()
                        .id("shortcut-recorder")
                        .when(self.recording.is_some(), |recorder| recorder.key_context(keys::RECORDING))
                        .track_focus(&self.record_focus)
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key_recorded(&event.keystroke, cx)))
                        .children(rows),
                )
                .child(v_flex().children(fixed))
            }
            Section::General => page
                .child(section(self.t("SystemSettings.languageTitle")))
                .child(h_flex().gap_2().flex_wrap().child(follow_system).children(languages))
                .child(section(self.t("DesktopNotificationSettings.title")))
                .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().id("notifications-toggle").test_support().child(
                            Button::new("notifications-toggle-button")
                                .small()
                                .when(self.notifications_on, |button| button.primary())
                                .label(self.t(if self.notifications_on {
                                    "AcpAgentSettings.status.enabled"
                                } else {
                                    "AcpAgentSettings.status.disabled"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let on = !this.notifications_on;
                                    this.set_notifications(on, cx);
                                })),
                        ),
                    )
                    .child(
                        Button::new("notifications-test")
                            .small()
                            .label(self.t("DesktopNotificationSettings.sendTest"))
                            .on_click(cx.listener(|this, _, _, _| this.send_test_notification())),
                    ),
            )
                // What the window's close button does.
                .child(section(self.t("CloseBehaviorSettings.title")))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div().id("close-exits").test_support().child(
                                Button::new("close-exits-button")
                                    .small()
                                    .when(!self.close_to_tray, |button| button.primary())
                                    .label(self.t("CloseBehaviorSettings.behaviorExit"))
                                    .on_click(cx.listener(|this, _, _, cx| this.set_close_to_tray(false, cx))),
                            ),
                        )
                        .child(
                            div().id("close-stays").test_support().child(
                                Button::new("close-stays-button")
                                    .small()
                                    .when(self.close_to_tray, |button| button.primary())
                                    .label(self.t("CloseBehaviorSettings.behaviorMinimize"))
                                    .on_click(cx.listener(|this, _, _, cx| this.set_close_to_tray(true, cx))),
                            ),
                        ),
                )
                // Asked to stay where there is no tray to stay in: said, since closing will end it after all.
                .when(self.close_to_tray && self.tray_up == Some(false), |page| {
                    page.child(div().text_xs().text_color(cx.theme().warning).child(self.t("CloseBehaviorSettings.trayUnavailable")))
                })
                // What this is: the shell's version, the core's, and the commit it was built at.
                .child(div().pt_4().text_xs().text_color(cx.theme().muted_foreground).child(about())),
        };
        h_flex().size_full().items_start().child(nav).child(page).into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let state: SharedString = match &self.status {
            Status::Booting => self.t("SystemSettings.loading"),
            Status::Failed(error) => error.clone().into(),
            Status::Ready => self
                .catalog
                .tf("Folder.sidebar.conversationCountUnit", &[("count", self.listed_conversations().len().into())])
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
            .child(
                // How many conversations there are: the way to what they cost.
                div()
                    .id("stats-conversations")
                    .test_support()
                    .cursor_pointer()
                    .hover(|this| this.text_color(cx.theme().foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if matches!(this.status, Status::Ready) && this.page != Page::Usage {
                            this.toggle_usage_page(cx);
                        }
                    }))
                    .child(state),
            )
            .children(self.notice.clone())
            .child(div().flex_1())
            // Tasks that wait for the user: the way to the board.
            .when(self.tasks_waiting > 0, |bar| {
                bar.child(
                    div()
                        .id("tasks-waiting")
                        .test_support()
                        .cursor_pointer()
                        .text_color(cx.theme().warning)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.page != Page::Tasks {
                                this.toggle_tasks_page(cx);
                            }
                        }))
                        .child(format!("{} {}", self.t("Tasks.colAttention"), self.tasks_waiting)),
                )
            })
            .child(self.render_companion(cx))
            // The commands kept for the folder in front, to run in a terminal there.
            .when(self.commands.0.is_some(), |bar| {
                let shell = cx.entity().downgrade();
                let commands = self.commands.1.clone();
                let (add, manage, delete) = (
                    self.t("Folder.commandDropdown.addCommand"),
                    self.t("Folder.commandDropdown.manageDialog.title"),
                    self.t("Folder.conversationCard.delete"),
                );
                bar.child(div().id("folder-commands").test_support().child(
                    Button::new("folder-commands-button")
                        .ghost()
                        .xsmall()
                        .label(self.t("Folder.commandDropdown.manageDialog.commandLabel"))
                        .dropdown_menu(move |mut menu, window, cx| {
                            for (index, (_, name, _)) in commands.iter().enumerate() {
                                let shell = shell.clone();
                                menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                                    let _ = shell.update(cx, |this, cx| this.run_command(index, cx));
                                }));
                            }
                            if !commands.is_empty() {
                                menu = menu.separator();
                            }
                            let to_add = shell.clone();
                            menu = menu.item(PopupMenuItem::new(add.clone()).on_click(move |_, window, cx| {
                                // Once the menu has closed: it takes the focus back as it goes.
                                let shell = to_add.clone();
                                window.defer(cx, move |window, cx| {
                                    let _ = shell.update(cx, |this, cx| {
                                        if !this.is_adding_command() {
                                            this.toggle_adding_command(window, cx);
                                        }
                                    });
                                });
                            }));
                            if commands.is_empty() {
                                return menu;
                            }
                            let (to_delete, listed, delete) = (shell.clone(), commands.clone(), delete.clone());
                            menu.submenu(manage.clone(), window, cx, move |mut menu, _, _| {
                                for (index, (_, name, _)) in listed.iter().enumerate() {
                                    let shell = to_delete.clone();
                                    menu = menu.item(PopupMenuItem::new(format!("{delete} · {name}")).on_click(move |_, _, cx| {
                                        let _ = shell.update(cx, |this, cx| this.delete_command(index, cx));
                                    }));
                                }
                                menu
                            })
                        }),
                ))
            })
            .child(
                div().id("changes-toggle").test_support().child(
                    Button::new("changes-toggle-button")
                        .ghost()
                        .xsmall()
                        .selected(self.side == Some(Side::Changes))
                        .label(self.t("Folder.auxPanel.tabs.changes"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_changes(cx))),
                ),
            )
            .child(
                div().id("files-toggle").test_support().child(
                    Button::new("files-toggle-button")
                        .ghost()
                        .xsmall()
                        .selected(self.side == Some(Side::Files))
                        .label(self.t("Folder.auxPanel.tabs.files"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_files(cx))),
                ),
            )
            .child(
                div().id("log-toggle").test_support().child(
                    Button::new("log-toggle-button")
                        .ghost()
                        .xsmall()
                        .selected(self.side == Some(Side::Log))
                        .label(self.t("Folder.auxPanel.tabs.commits"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_log(cx))),
                ),
            )
            .child(
                div().id("details-toggle").test_support().child(
                    Button::new("details-toggle-button")
                        .ghost()
                        .xsmall()
                        .selected(self.side == Some(Side::Details))
                        .label(self.t("Folder.sessionDetails.menuLabel"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_details(cx))),
                ),
            )
            .child(
                div().id("terminal-toggle").test_support().child(
                    Button::new("terminal-toggle-button")
                        .ghost()
                        .xsmall()
                        .selected(self.terminal_shown)
                        .label(self.t("Folder.chat.terminal.title"))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_terminal(cx))),
                ),
            )
            .child(self.t(self.catalog.locale().name_key()))
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.on_frame(window);
        let page = match self.page {
            Page::Conversations => self.render_conversation(cx),
            Page::Settings => self.render_settings(cx),
            Page::Import => match &self.import_view {
                Some(view) => div().size_full().child(view.clone()).into_any_element(),
                None => div().into_any_element(),
            },
            Page::Usage => match &self.usage_view {
                Some(view) => div().size_full().child(view.clone()).into_any_element(),
                None => div().into_any_element(),
            },
            Page::Automations => match &self.automations_view {
                Some(view) => div().size_full().child(view.clone()).into_any_element(),
                None => div().into_any_element(),
            },
            Page::Forge => match &self.forge_view {
                Some(view) => div().size_full().child(view.clone()).into_any_element(),
                None => div().into_any_element(),
            },
            Page::Tasks => match &self.tasks_view {
                Some(view) => div().size_full().child(view.clone()).into_any_element(),
                None => div().into_any_element(),
            },
        };
        // The conversation with what changed in its folder, or the files
        // of its folder, beside it.
        let side: Option<AnyView> = match self.side.filter(|_| self.page == Page::Conversations) {
            Some(Side::Changes) => self.changes.clone().map(Into::into),
            Some(Side::Files) => self.files.clone().map(Into::into),
            Some(Side::Log) => self.log.clone().map(Into::into),
            Some(Side::Details) => self.details.clone().map(Into::into),
            None => None,
        };
        let page = match side {
            Some(panel) => h_resizable("page-and-changes")
                .child(resizable_panel().child(div().size_full().overflow_hidden().child(page)))
                .child(resizable_panel().size(px(420.)).size_range(px(260.)..px(900.)).child(panel))
                .into_any_element(),
            None => page,
        };
        // Nothing inside has the keyboard (a click on empty ground, a
        // control that went away): the window takes it, so its keys go on working.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let main = if self.terminal_shown && !self.terminals.is_empty() {
            // The page above, the terminals under it, the line between them movable.
            v_resizable("main-vertical")
                .child(resizable_panel().child(div().size_full().overflow_hidden().child(page)))
                .child(resizable_panel().size(px(280.)).size_range(px(120.)..px(900.)).child(self.render_terminal_panel(cx)))
                .into_any_element()
        } else {
            div().size_full().overflow_hidden().child(page).into_any_element()
        };
        let body = if self.sidebar_hidden {
            main
        } else {
            h_resizable("main-split")
                .child(resizable_panel().size(px(300.)).size_range(px(200.)..px(520.)).child(self.render_sidebar(cx)))
                .child(main)
                .into_any_element()
        };
        v_flex()
            .size_full()
            .relative()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .children(self.render_closing(cx))
            .child(div().flex_1().min_h_0().child(body))
            .children(self.render_adding_command(cx))
            .child(self.render_status_bar(cx))
            .children(self.render_palette(cx))
    }
}

/// The sidebar's rows with no group folded away, for the tests of the
/// rows themselves.
#[cfg(test)]
fn flatten(sidebar: &Sidebar, collapsed: &HashSet<i32>, query: &str, tag: Option<i32>) -> Vec<Row> {
    arranged(sidebar, collapsed, &HashSet::new(), query, tag).into_iter().map(|(row, _)| row).collect()
}

/// Lay folders and their conversations out as the sidebar's rows, each
/// with whether it stands inside a group of folders.
///
/// Pinned conversations come first under their own heading, most recently
/// pinned first, and are not repeated under their folder; then the
/// conversations that belong to no folder. Then the folders in the user's
/// order, the groups among them, a group's folders under it and a
/// repository's worktrees under the repository (see `groups.rs`); each
/// folder with its conversations by most recently updated. A collapsed
/// folder is reduced to its header, and so is a group in `folded`. A
/// folder with nothing in it still has its header: that is where its first
/// conversation is started. Chat folders are bookkeeping of the chat
/// channels, not places to work in.
///
/// With a `query` or a tag, only conversations that match (the title, in
/// any case) are listed, folders without a match are left out, a group is
/// listed only if one of its folders is, and what is collapsed is opened:
/// a match must not hide.
fn arranged(sidebar: &Sidebar, collapsed: &HashSet<i32>, folded: &HashSet<i32>, query: &str, tag: Option<i32>) -> Vec<(Row, bool)> {
    let query = query.trim().to_lowercase();
    // Looking for something, by what it is called or what it is tagged with.
    let narrowed = !query.is_empty() || tag.is_some();
    let matches = |index: &usize| {
        let conversation = &sidebar.conversations[*index];
        (query.is_empty() || conversation.title.as_deref().unwrap_or_default().to_lowercase().contains(&query))
            && tag.is_none_or(|tag| conversation.tag_ids.contains(&tag))
    };
    // The conversation of an agent that was handed work belongs to the
    // tool call that started it, not to the list; and what is in a folder
    // taken off the list is off it too.
    let listed = |index: &usize| {
        let conversation = &sidebar.conversations[*index];
        conversation.parent_id.is_none() && !sidebar.closed.contains(&conversation.folder_id)
    };
    let mut pinned: Vec<usize> = (0..sidebar.conversations.len())
        .filter(listed)
        .filter(|index| sidebar.conversations[*index].pinned_at.is_some())
        .filter(matches)
        .collect();
    pinned.sort_by_key(|index| std::cmp::Reverse(sidebar.conversations[*index].pinned_at));

    // A conversation that belongs to no folder has a hidden folder of its
    // own behind it; in the list those all stand together.
    let hidden_folders: HashSet<i32> = sidebar.folders.iter().filter(|folder| folder.kind == FolderKind::Chat).map(|folder| folder.id).collect();
    let mut chats: Vec<usize> = Vec::new();
    let mut by_folder: HashMap<i32, Vec<usize>> = HashMap::new();
    for (index, conversation) in sidebar.conversations.iter().enumerate() {
        if conversation.parent_id.is_none() && conversation.pinned_at.is_none() && matches(&index) {
            match hidden_folders.contains(&conversation.folder_id) {
                true => chats.push(index),
                false => by_folder.entry(conversation.folder_id).or_default().push(index),
            }
        }
    }
    chats.sort_by_key(|index| std::cmp::Reverse(sidebar.conversations[*index].updated_at));

    let mut rows = Vec::new();
    if !pinned.is_empty() {
        rows.push((Row::Pinned, false));
        rows.extend(pinned.into_iter().map(|index| (Row::Conversation(index), false)));
    }
    if !chats.is_empty() {
        rows.push((Row::Chats, false));
        rows.extend(chats.into_iter().map(|index| (Row::Conversation(index), false)));
    }
    let on_the_list = |folder: &FolderDetail| !sidebar.closed.contains(&folder.id) && !hidden_folders.contains(&folder.id);
    // A folder's header and, unless it is folded, its conversations; then
    // the worktrees made from it, the same way. Says whether anything was listed.
    let mut list = |rows: &mut Vec<(Row, bool)>, folder: usize, inside: bool| {
        let mut any = false;
        let children = crate::groups::under(&sidebar.folders, sidebar.folders[folder].id, on_the_list);
        for folder in std::iter::once(folder).chain(children) {
            let id = sidebar.folders[folder].id;
            let mut conversations = by_folder.remove(&id).unwrap_or_default();
            if conversations.is_empty() && narrowed {
                continue;
            }
            conversations.sort_by_key(|index| std::cmp::Reverse(sidebar.conversations[*index].updated_at));
            rows.push((Row::Folder { folder, conversations: conversations.len() }, inside));
            if narrowed || !collapsed.contains(&id) {
                rows.extend(conversations.into_iter().map(|index| (Row::Conversation(index), inside)));
            }
            any = true;
        }
        any
    };
    for entry in crate::groups::arrange(&sidebar.folders, &sidebar.groups, on_the_list) {
        match entry {
            crate::groups::Top::Folder(folder) => {
                list(&mut rows, folder, false);
            }
            crate::groups::Top::Group { group, members } => {
                let header = rows.len();
                rows.push((Row::Group { group, folders: members.len() }, false));
                let mut any = false;
                if narrowed || !folded.contains(&sidebar.groups[group].id) {
                    for folder in members {
                        any |= list(&mut rows, folder, true);
                    }
                }
                // Looked for, and nothing of this group was found: not its header either.
                if narrowed && !any {
                    rows.truncate(header);
                }
            }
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

/// What runs the application, as far as its windows are concerned: what a
/// window is made from, the one there is, and what closing it does.
struct Main {
    launch: Launch,
    runtime: tokio::runtime::Handle,
    booted: Booted,
    window: Option<(AnyWindowHandle, Entity<Shell>)>,
    /// Asked for in the settings: closing the window leaves the
    /// application in the tray.
    stay: bool,
    /// The tray's item, while there is one.
    tray: Option<crate::tray::Tray>,
    asked: smol::channel::Sender<crate::tray::Asked>,
}

impl Global for Main {}

/// Whether closing the window now would leave the application running, in
/// the tray. Never where there is no `Main`: a window a test made has
/// nothing to stay as.
fn stays_in_tray(cx: &App) -> bool {
    cx.try_global::<Main>().is_some_and(|main| crate::tray::stays(main.stay, main.tray.is_some()))
}

/// Set what closing the window does. Asked to stay, the tray is given its
/// item (`open` and `quit` are the words of its menu), and the shell is
/// told whether the desktop took it; asked not to, the item is taken out.
/// Only the program's own run does any of this: one a smoke test drives
/// puts nothing in the tray of whoever runs it.
fn set_close_to_tray(stay: bool, open: String, quit: String, cx: &mut App) {
    let Some(main) = cx.try_global::<Main>() else { return };
    if !main.launch.keep_window {
        return;
    }
    let (asked, up) = (main.asked.clone(), main.tray.is_some());
    let main = cx.global_mut::<Main>();
    main.stay = stay;
    if !stay {
        main.tray = None;
        return;
    }
    if up {
        return;
    }
    cx.spawn(async move |cx| {
        let started = crate::tray::Tray::start(open, quit, asked).await;
        cx.update(|cx| {
            let up = started.is_ok();
            match &started {
                Ok(_) => tracing::info!("[native] in the tray"),
                Err(error) => tracing::warn!("[native] no tray to stay in: {error}"),
            }
            let main = cx.global_mut::<Main>();
            // Asked not to stay after all while the tray was being asked: it is let go again.
            main.tray = started.ok().filter(|_| main.stay);
            if let Some((_, shell)) = main.window.clone() {
                shell.update(cx, |shell, cx| {
                    shell.tray_up = Some(up);
                    cx.notify();
                });
            }
        });
    })
    .detach();
}

/// The main window: the one there is, or a new one when it was closed and
/// the application stayed. A new one is a new shell on the core that has
/// been running all along.
fn main_window(cx: &mut App) -> Option<(AnyWindowHandle, Entity<Shell>)> {
    let main = cx.try_global::<Main>()?;
    if let Some(open) = main.window.clone() {
        return Some(open);
    }
    let (launch, runtime, slot) = (main.launch.clone(), main.runtime.clone(), main.booted.clone());
    // As it was left: its size, and maximised if it was.
    let kept = if launch.keep_window { crate::window_state::load(&launch.data_dir) } else { Default::default() };
    let bounds = Bounds::centered(None, size(px(kept.width), px(kept.height)), cx);
    let options = WindowOptions {
        window_bounds: Some(if kept.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        titlebar: Some(TitlebarOptions { title: Some("Codeg".into()), ..Default::default() }),
        app_id: Some(APP_ID.into()),
        window_min_size: Some(size(px(720.), px(480.))),
        ..Default::default()
    };
    let opened = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)));
    match opened {
        Ok(opened) => {
            let main = cx.global_mut::<Main>();
            main.window = Some(opened.clone());
            // What the command line asked for was asked of the first
            // window: one opened later does not import again, or go back
            // to the conversation that launch's link named.
            main.launch.open = None;
            main.launch.import = false;
            cx.activate(true);
            Some(opened)
        }
        Err(error) => {
            tracing::error!("[native] the main window did not open: {error}");
            None
        }
    }
}

/// Open the main window and run until the application ends: when its
/// window closes, or, where closing is set to leave it in the tray, when it
/// is told to quit there. `later_launches` carries the command lines of
/// launches that were handed to this instance. Returns the core, if it
/// came up, so the caller can close what it still holds.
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
        let (asked, asks) = smol::channel::unbounded::<crate::tray::Asked>();
        cx.set_global(Main { launch, runtime, booted: slot, window: None, stay: false, tray: None, asked });
        if main_window(cx).is_none() {
            cx.quit();
            return;
        }
        // The window closed: the application ends with it, unless it was
        // asked to stay and has a tray to be come back to from.
        cx.on_window_closed(|cx, _| {
            if !cx.windows().is_empty() {
                return;
            }
            cx.global_mut::<Main>().window = None;
            if stays_in_tray(cx) {
                tracing::info!("[native] the window closed; staying in the tray");
            } else {
                cx.quit();
            }
        })
        .detach();

        // What is asked for at the tray.
        cx.spawn(async move |cx| {
            while let Ok(asked) = asks.recv().await {
                cx.update(|cx| match asked {
                    crate::tray::Asked::Window => {
                        if let Some((window, _)) = main_window(cx) {
                            let _ = window.update(cx, |_, window, _| window.activate_window());
                        }
                    }
                    crate::tray::Asked::Quit => cx.quit(),
                });
            }
        })
        .detach();

        // A second launch brings the window forward (opening one when the
        // application was left in the tray), and opens the conversation
        // its `codeg://` link names, if it carries one.
        cx.spawn(async move |cx| {
            while let Ok(args) = later_launches.recv().await {
                tracing::info!("[native] a later launch handed over {} argument(s)", args.len());
                let open = crate::link::conversation_in_args(&args);
                let commands = crate::link::dev_commands_in_args(&args);
                cx.update(|cx| {
                    let Some((window, shell)) = main_window(cx) else { return };
                    let _ = window.update(cx, |_, window, _| window.activate_window());
                    shell.update(cx, |shell, cx| {
                        if let Some(link) = open {
                            shell.open_link(link, cx);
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
    use super::{flatten, Booted, GroupNamed, Launch, Page, Row, Said, Shell, Side};
    use crate::core::Core;
    use codeg_lib::db::service::{conversation_service, folder_service};
    use codeg_lib::models::AgentType;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions};
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// Let the shell and its core (on real threads, in real time) both make
    /// progress until `done` holds.
    fn until(cx: &mut TestAppContext, shell: &Entity<Shell>, what: &str, done: impl Fn(&Shell) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            cx.executor().advance_clock(Duration::from_millis(60));
            cx.run_until_parked();
            if shell.update(cx, |shell, _| done(shell)) {
                return;
            }
            assert!(Instant::now() < deadline, "waiting for {what}: still not there after ten seconds");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn open_shell(cx: &mut TestAppContext, data: &Path, runtime: &tokio::runtime::Runtime) -> (AnyWindowHandle, Entity<Shell>) {
        open_shell_on(cx, data, runtime, Booted::default())
    }

    /// The same, with the place a core is kept between windows given: a
    /// window made with one that holds a core is a shell on that core.
    fn open_shell_on(cx: &mut TestAppContext, data: &Path, runtime: &tokio::runtime::Runtime, booted: Booted) -> (AnyWindowHandle, Entity<Shell>) {
        let launch = Launch { data_dir: data.to_path_buf(), ..Default::default() };
        let runtime = runtime.handle().clone();
        cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(800.)) };
            gpui_kit::open_window(
                WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
                cx,
                move |window, cx| cx.new(|cx| Shell::new(launch, runtime, booted, window, cx)),
            )
            .expect("open the test window")
        })
    }

    /// A `codeg://` link opens the conversation it names: by Codeg's number
    /// for it, or by the agent's own id for its session. One that names a
    /// conversation that is not there changes nothing. A link the window
    /// was launched with waits for the core and the list.
    #[gpui_kit::test]
    fn a_link_opens_the_conversation_it_names(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (_window, shell) = open_shell(cx, &data, &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, work.to_str().unwrap()).await.unwrap().id;
            let mut ids = Vec::new();
            for title in ["甲", "乙"] {
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            conversation_service::bind_external_id(conn, ids[1], "0193c0de-aaaa-7bbb-8ccc-ddddeeeeffff", &[]).await.unwrap();
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 2);
        let shown = |shell: &Shell| shell.tabs.active_tab().and_then(|tab| tab.spec.conversation_id);

        shell.update(cx, |shell, cx| shell.open_link(format!("codeg://session/{}", ids[0]), cx));
        until(cx, &shell, "the conversation named by number", |shell| shown(shell) == Some(ids[0]));
        shell.update(cx, |shell, cx| shell.open_link("codeg://session/0193c0de-aaaa-7bbb-8ccc-ddddeeeeffff".into(), cx));
        until(cx, &shell, "the conversation named by its agent's id", |shell| shown(shell) == Some(ids[1]));
        shell.update(cx, |shell, cx| shell.open_link(format!("codeg://workspace?conversationId={}", ids[0]), cx));
        until(cx, &shell, "the conversation a workspace link names", |shell| shown(shell) == Some(ids[0]));

        // Not there: nothing opens, nothing is left waiting. (The link
        // after it is there so that there is something to wait for.)
        shell.update(cx, |shell, cx| shell.open_link("codeg://session/no-such-session".into(), cx));
        shell.update(cx, |shell, cx| shell.open_link(format!("codeg://session/{}", ids[1]), cx));
        until(cx, &shell, "the link after the one to nowhere", |shell| shown(shell) == Some(ids[1]));
        shell.update(cx, |shell, _| {
            assert_eq!(shell.tabs.len(), 2);
            assert!(shell.pending_link.is_none() && shell.pending_open.is_none());
        });

        // A second window on the same data, launched with a link: it is
        // looked up once there is a core to ask.
        let launch = Launch { data_dir: data.clone(), open: Some("codeg://session/0193c0de-aaaa-7bbb-8ccc-ddddeeeeffff".into()), ..Default::default() };
        let slot = Booted::default();
        *slot.lock().unwrap() = Some(core.clone());
        let handle = runtime.handle().clone();
        let (_second_window, second) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(800.)) };
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() }, cx, move |window, cx| {
                cx.new(|cx| Shell::new(launch, handle, slot, window, cx))
            })
            .expect("open the second window")
        });
        until(cx, &second, "the link the window was launched with", |shell| shown(shell) == Some(ids[1]));
    }

    /// The window closed and opened again (as when the application was left
    /// in the tray): the second is a new shell on the core the first
    /// started, with the tabs that were open, and it hears what the core
    /// says from then on. What closing does is stored, and without a tray
    /// to stay in closing ends the application whatever is stored.
    #[gpui_kit::test]
    fn a_window_opened_again_is_a_new_shell_on_the_core_that_was_running(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let booted = Booted::default();
        let (window, shell) = open_shell_on(cx, &dir.path().join("data"), &runtime, booted.clone());
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        assert!(booted.lock().unwrap().as_ref().is_some_and(|kept| Arc::ptr_eq(kept, &core)), "kept for the next window");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let id = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, work.to_str().unwrap()).await.unwrap().id;
            conversation_service::create(conn, folder, AgentType::ClaudeCode, Some("留着的".into()), None).await.unwrap().id
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 1);
        shell.update(cx, |shell, cx| shell.open_conversation(id, cx));
        until(cx, &shell, "the tab to be stored", |shell| shell.tabs.len() == 1 && shell.tabs_are_saved());

        // What closing the window does is the user's to set, and is stored
        // where the other build keeps it. Here there is no tray (nothing
        // runs the application around this window), so closing would end it.
        assert!(!shell.update(cx, |shell, _| shell.closes_to_tray()));
        shell.update(cx, |shell, cx| shell.set_close_to_tray(true, cx));
        runtime.block_on(core.in_order(async {})).unwrap();
        assert!(runtime.block_on(core.close_to_tray()));
        assert!(!cx.update(|cx| super::stays_in_tray(cx)));
        shell.update(cx, |shell, cx| shell.set_close_to_tray(false, cx));
        runtime.block_on(core.in_order(async {})).unwrap();
        assert!(!runtime.block_on(core.close_to_tray()));

        // The window goes; the core does not.
        drop(shell);
        cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();

        // Another window: a shell on the same core, without starting one.
        let (_window, again) = open_shell_on(cx, &dir.path().join("data"), &runtime, booted.clone());
        until(cx, &again, "the second shell to start", |shell| shell.started);
        let same = again.update(cx, |shell, _| shell.core.clone()).expect("a core");
        assert!(Arc::ptr_eq(&same, &core), "the core that was running, not a second one");
        assert_eq!(again.update(cx, |shell, _| shell.tabs.tabs().iter().map(|tab| tab.spec.conversation_id).collect::<Vec<_>>()), [Some(id)], "its tabs are back");
        // It hears the core from now on: a conversation renamed through the
        // core has its new name in the list without the list being asked to look.
        until(cx, &again, "the list", |shell| shell.sidebar.conversations.len() == 1);
        runtime.block_on(core.rename_conversation(id, "改了名".into())).unwrap();
        until(cx, &again, "word of the new name", |shell| shell.sidebar.conversations[0].title.as_deref() == Some("改了名"));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The window's keys, pressed as keys: with the keyboard in a
    /// conversation they move between tabs and panels; with it in a terminal
    /// the chords a shell uses go to the shell instead.
    #[gpui_kit::test]
    fn the_windows_keys_work_and_a_terminal_keeps_the_ones_a_shell_uses(cx: &mut TestAppContext) {
        use crate::terminal::TerminalView;
        use gpui_kit::component::ActiveTheme as _;
        use gpui_kit::Focusable as _;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &data, &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, work.to_str().unwrap()).await.unwrap().id;
            let mut ids = Vec::new();
            for title in ["甲", "乙", "丙"] {
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            // A plain shell for the terminal the keys open, whatever the developer's own is.
            core.set_terminal_shell(Some("/bin/sh".into())).await.unwrap();
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 3);
        for id in &ids {
            shell.update(cx, |shell, cx| shell.open_conversation(*id, cx));
            until(cx, &shell, "the tab's view", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));
        }
        let press = |cx: &mut TestAppContext, chord: &str| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.press(chord, cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        let front = |cx: &mut TestAppContext| shell.update(cx, |shell, _| shell.front_tab());

        // Between tabs, round the ends, and by number.
        assert_eq!(front(cx), Some(2));
        press(cx, "ctrl-tab");
        assert_eq!(front(cx), Some(0));
        press(cx, "ctrl-shift-tab");
        assert_eq!(front(cx), Some(2));
        press(cx, "ctrl-2");
        assert_eq!(front(cx), Some(1));
        press(cx, "ctrl-9");
        assert_eq!(front(cx), Some(1), "no ninth tab: nothing happens");
        until(cx, &shell, "the tab's view", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));

        // The list put away and brought back; the panel beside the conversation likewise.
        press(cx, "ctrl-b");
        assert!(shell.update(cx, |shell, _| shell.is_sidebar_hidden()));
        press(cx, "ctrl-b");
        assert!(!shell.update(cx, |shell, _| shell.is_sidebar_hidden()));
        press(cx, "ctrl-e");
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), Some(Side::Files));
        press(cx, "ctrl-e");
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), None);
        shell.update(cx, |shell, cx| shell.toggle_changes(cx));
        press(cx, "ctrl-e");
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), None);
        press(cx, "ctrl-e");
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), Some(Side::Changes), "the one that was shown last comes back");
        press(cx, "ctrl-e");

        // The settings page and back.
        press(cx, "ctrl-,");
        assert!(shell.update(cx, |shell, _| shell.page == Page::Settings));
        press(cx, "ctrl-,");
        assert!(shell.update(cx, |shell, _| shell.page == Page::Conversations));

        // The whole interface a size larger, and back.
        let size = |cx: &mut TestAppContext| cx.update(|cx| f32::from(cx.theme().font_size));
        let usual = size(cx);
        press(cx, "ctrl-=");
        press(cx, "ctrl-=");
        assert_eq!(size(cx), usual + 2.);
        press(cx, "ctrl--");
        assert_eq!(size(cx), usual + 1.);
        press(cx, "ctrl-0");
        assert_eq!(size(cx), usual);
        runtime.block_on(core.in_order(async {})).unwrap();
        assert_eq!(runtime.block_on(core.fonts()).interface.size, None, "stored as it ended up");

        // The box that searches the conversations takes the keyboard.
        press(cx, "ctrl-k");
        let searching = cx.update_window(window, |_, window, cx| shell.read(cx).search.read(cx).focus_handle(cx).is_focused(window)).unwrap();
        assert!(searching);

        // A terminal: opened by its key, and while it has the keyboard the
        // chords a shell uses are the shell's.
        press(cx, "ctrl-j");
        until(cx, &shell, "the terminal", |shell| shell.terminal_shown && shell.terminals.len() == 1);
        let terminal = shell.update(cx, |shell, _| shell.terminals[0].clone());
        let screen = |cx: &mut TestAppContext, terminal: &Entity<TerminalView>| {
            let snapshot = terminal.update(cx, |terminal, _| terminal.snapshot());
            (0..snapshot.rows).map(|row| snapshot.row_text(row)).collect::<Vec<_>>().join("\n")
        };
        let wait_for = |cx: &mut TestAppContext, terminal: &Entity<TerminalView>, what: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !screen(cx, terminal).contains(what) {
                assert!(Instant::now() < deadline, "the terminal never showed {what:?}; it shows:\n{}", screen(cx, terminal));
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(cx, &terminal, "$");
        // Asked to close with a terminal running, the window asks first, and stays when told to.
        assert!(!shell.update(cx, |shell, cx| shell.may_close(cx)));
        assert_eq!(shell.update(cx, |shell, _| shell.asks_before_closing()), Some((0, 1)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("closing-stay", cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| shell.asks_before_closing()), None);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let focus = terminal.read(cx).focus_handle();
            window.focus(&focus, cx);
            window.render_frame(cx);
        })
        .unwrap();
        let tabs_before = shell.update(cx, |shell, _| shell.tabs.len());
        // Ctrl+T starts a conversation for the window; to a shell it swaps
        // two letters, which on an empty line is nothing.
        press(cx, "ctrl-t");
        assert_eq!(shell.update(cx, |shell, _| shell.tabs.len()), tabs_before, "Ctrl+T started no conversation");
        // Ctrl+W is "delete the word before the cursor" to a shell, and "close the tab" to the window.
        cx.update_window(window, |_, window, cx| window.input("echo kept gone", cx)).unwrap();
        press(cx, "ctrl-w");
        assert_eq!(shell.update(cx, |shell, _| shell.tabs.len()), tabs_before, "the shell got it, not the window");
        cx.update_window(window, |_, window, cx| {
            window.input("word", cx);
            window.press("enter", cx);
        })
        .unwrap();
        wait_for(cx, &terminal, "kept word");
        assert!(!screen(cx, &terminal).lines().any(|line| line.trim() == "kept gone"), "the word was deleted by the shell:\n{}", screen(cx, &terminal));

        // With Shift they are the terminal panel's own: another terminal, and closing one.
        press(cx, "ctrl-shift-t");
        until(cx, &shell, "the second terminal", |shell| shell.terminals.len() == 2);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let front = shell.read(cx).terminals[shell.read(cx).front_terminal].read(cx).focus_handle();
            window.focus(&front, cx);
        })
        .unwrap();
        press(cx, "ctrl-shift-w");
        until(cx, &shell, "one terminal again", |shell| shell.terminals.len() == 1);
        // The key that opened the panel puts it away from inside it too.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let front = shell.read(cx).terminals[0].read(cx).focus_handle();
            window.focus(&front, cx);
        })
        .unwrap();
        press(cx, "ctrl-j");
        assert!(!shell.update(cx, |shell, _| shell.terminal_shown));

        // Back in a conversation, Ctrl+W closes its tab.
        shell.update(cx, |shell, cx| shell.close_terminal(0, cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("composer", cx);
        })
        .unwrap();
        press(cx, "ctrl-w");
        assert_eq!(shell.update(cx, |shell, _| shell.tabs.len()), tabs_before - 1);
        // With nothing running any more, the window may simply close.
        assert!(shell.update(cx, |shell, cx| shell.may_close(cx)));
        drop(terminal);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// Tabs through the window itself: opened from the list, brought
    /// forward and closed by their own buttons, and back after a restart.
    /// Only stored conversations are opened, so no agent is started.
    #[gpui_kit::test]
    fn tabs_open_switch_close_and_come_back_after_a_restart(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);

        let (window, shell) = open_shell(cx, &data, &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        assert!(shell.update(cx, |shell, _| shell.tabs.is_empty()));

        // Three conversations, made through the shell's own core.
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, dir.path().to_str().unwrap()).await.unwrap().id;
            let mut ids = Vec::new();
            for title in ["甲", "乙", "丙"] {
                let row = conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None);
                ids.push(row.await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 3);

        for id in &ids {
            shell.update(cx, |shell, cx| shell.open_conversation(*id, cx));
            // Each gets its view as it comes to the front.
            until(cx, &shell, "the tab's view", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));
        }
        let state = |shell: &Shell| {
            let open: Vec<Option<i32>> = shell.tabs.tabs().iter().map(|tab| tab.spec.conversation_id).collect();
            (open, shell.tabs.active(), shell.selected())
        };
        assert_eq!(shell.update(cx, |shell, _| state(shell)), (ids.iter().copied().map(Some).collect(), Some(2), Some(ids[2])));
        // Asking for one that is open brings its tab forward; no fourth tab.
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        assert_eq!(shell.update(cx, |shell, _| (shell.tabs.len(), shell.tabs.active())), (3, Some(1)));

        // The tabs' own buttons: the first to the front, the second closed.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("tab-0", cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| (shell.tabs.active(), shell.selected())), (Some(0), Some(ids[0])));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("tab-close-1", cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| state(shell)), (vec![Some(ids[0]), Some(ids[2])], Some(0), Some(ids[0])));
        // The one that was closed comes back, beside the one in front.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.press("ctrl-shift-t", cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| state(shell)), (vec![Some(ids[0]), Some(ids[1]), Some(ids[2])], Some(1), Some(ids[1])));
        shell.update(cx, |shell, cx| shell.reopen_tab(cx));
        assert_eq!(shell.update(cx, |shell, _| shell.tabs.len()), 3, "nothing else was closed");
        // Dragged onto the last tab, the first takes its place; the one in front stays in front.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.drag_to(gpui_kit::SharedString::from("tab-0"), gpui_kit::SharedString::from("tab-2"), cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| state(shell)), (vec![Some(ids[1]), Some(ids[2]), Some(ids[0])], Some(0), Some(ids[1])));
        // All but one closed, then that one moved back to where the test goes on from.
        shell.update(cx, |shell, cx| shell.close_tabs_but(Some(2), cx));
        assert_eq!(shell.update(cx, |shell, _| state(shell)), (vec![Some(ids[0])], Some(0), Some(ids[0])));
        shell.update(cx, |shell, cx| {
            shell.open_conversation(ids[2], cx);
            shell.activate_tab(0, cx);
        });
        assert_eq!(shell.update(cx, |shell, _| state(shell)), (vec![Some(ids[0]), Some(ids[2])], Some(0), Some(ids[0])));
        // Stored, and as they are now: not some earlier arrangement that
        // happened to be written last.
        until(cx, &shell, "the tabs to be saved", |shell| !shell.saving_tabs && !shell.save_tabs_again);
        let (stored, _) = runtime.block_on(core.opened_tabs());
        assert_eq!(
            stored.iter().map(|tab| (tab.conversation_id, tab.is_active)).collect::<Vec<_>>(),
            [(Some(ids[0]), true), (Some(ids[2]), false)]
        );

        // A restart: the same data, a new shell.
        drop(core);
        drop(shell);
        cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();
        let (_window, shell) = open_shell(cx, &data, &runtime);
        until(cx, &shell, "the second shell to start", |shell| shell.started);
        assert_eq!(shell.update(cx, |shell, _| state(shell)), (vec![Some(ids[0]), Some(ids[2])], Some(0), Some(ids[0])));
        // Only the tab in front has been given its view.
        until(cx, &shell, "the front tab's view", |shell| shell.tabs.tabs()[0].content.is_some());
        assert!(shell.update(cx, |shell, _| shell.tabs.tabs()[1].content.is_none()));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// A terminal through the window: a real shell started by the core,
    /// typed into through the input path a keyboard and an input method
    /// use, its output read off the screen, and its tab gone when it exits.
    #[gpui_kit::test]
    fn a_terminal_runs_a_shell_takes_typing_and_closes_when_the_shell_exits(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        runtime.block_on(folder_service::add_folder(&core.state.db.conn, work.to_str().unwrap())).unwrap();
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the folder", |shell| shell.sidebar.folders.len() == 1);

        // A plain shell, whatever the developer's own is set up to do.
        shell.update(cx, |shell, cx| shell.new_terminal(Some("/bin/sh".into()), cx));
        let terminal = shell.update(cx, |shell, _| shell.terminals[0].clone());
        assert!(shell.update(cx, |shell, _| shell.terminal_shown));
        assert_eq!(terminal.update(cx, |terminal, _| terminal.title()).as_ref(), "work");
        let screen = |cx: &mut TestAppContext| {
            let snapshot = terminal.update(cx, |terminal, _| terminal.snapshot());
            (0..snapshot.rows).map(|row| snapshot.row_text(row)).collect::<Vec<_>>().join("\n")
        };
        let wait_for = |cx: &mut TestAppContext, what: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !screen(cx).contains(what) {
                assert!(Instant::now() < deadline, "the terminal never showed {what:?}; it shows:\n{}", screen(cx));
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(cx, "$");

        // Typed with the keyboard: text through the input handler, Enter as a key.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let focus = terminal.read(cx).focus_handle();
            window.focus(&focus, cx);
            window.render_frame(cx);
            window.input("echo 你好-$((1+2)) in $(basename $PWD)", cx);
            window.press("enter", cx);
        })
        .unwrap();
        // The shell worked it out, in the folder's directory.
        wait_for(cx, "你好-3 in work");

        // The mouse selects in it: dragged over cells, it takes them; the
        // line the shell answered with starts with two wide characters.
        use gpui_kit::{point, InputEvent as _, MouseButton};
        let snapshot = terminal.update(cx, |terminal, _| terminal.snapshot());
        let row = (0..snapshot.rows).find(|row| snapshot.row_text(*row) == "你好-3 in work").expect("the answer's row");
        let cell = |cx: &mut TestAppContext, col: usize| terminal.update(cx, |terminal, _| terminal.cell_bounds(col, row)).expect("the grid is drawn");
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        let (first, last) = (cell(cx, 0), cell(cx, 5));
        cx.update_window(window, |_, window, cx| {
            let inside = |bounds: gpui_kit::Bounds<gpui_kit::Pixels>, across: f32| point(bounds.origin.x + bounds.size.width * across, bounds.origin.y + bounds.size.height * 0.5);
            window.drag(inside(first, 0.1), inside(last, 0.9), cx);
        })
        .unwrap();
        assert_eq!(terminal.update(cx, |terminal, _| terminal.selected_text()).as_deref(), Some("你好-3"));
        // What was selected is what a middle click pastes; Ctrl+Shift+C puts it on the clipboard.
        assert_eq!(cx.update(|cx| cx.read_from_primary().and_then(|item| item.text())).as_deref(), Some("你好-3"));
        cx.update_window(window, |_, window, cx| window.press("ctrl-shift-c", cx)).unwrap();
        assert_eq!(cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text())).as_deref(), Some("你好-3"));
        // Twice on a word takes the word, three times the line.
        let press = |cx: &mut TestAppContext, count: usize| {
            let position = point(last.origin.x + last.size.width * 0.5, last.origin.y + last.size.height * 0.5);
            cx.update_window(window, |_, window, cx| {
                let modifiers = gpui_kit::Modifiers::default();
                let down = gpui_kit::MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: count, first_mouse: false };
                window.dispatch_event(down.to_platform_input(), cx);
                window.dispatch_event(gpui_kit::MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: count }.to_platform_input(), cx);
            })
            .unwrap();
        };
        press(cx, 2);
        assert_eq!(terminal.update(cx, |terminal, _| terminal.selected_text()).as_deref(), Some("你好-3"));
        press(cx, 3);
        assert_eq!(terminal.update(cx, |terminal, _| terminal.selected_text()).as_deref(), Some("你好-3 in work\n"));
        // Typing lets the selection go.
        cx.update_window(window, |_, window, cx| {
            window.input("x", cx);
            window.press("backspace", cx);
        })
        .unwrap();
        assert_eq!(terminal.update(cx, |terminal, _| terminal.selected_text()), None);

        // A web address on screen is opened by a click with Ctrl held, and
        // the click selects nothing.
        terminal.update(cx, |terminal, _| terminal.type_text("echo 见 https://example.com/x?y=1\r"));
        let deadline = Instant::now() + Duration::from_secs(10);
        let row = loop {
            let snapshot = terminal.update(cx, |terminal, _| terminal.snapshot());
            if let Some(row) = (0..snapshot.rows).find(|row| snapshot.row_text(*row) == "见 https://example.com/x?y=1") {
                break row;
            }
            assert!(Instant::now() < deadline, "the address never came up");
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        };
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        let on_address = terminal.update(cx, |terminal, _| terminal.cell_bounds(8, row)).expect("the grid is drawn");
        cx.update_window(window, |_, window, cx| {
            let position = point(on_address.origin.x + on_address.size.width * 0.5, on_address.origin.y + on_address.size.height * 0.5);
            let modifiers = gpui_kit::Modifiers { control: true, ..Default::default() };
            let down = gpui_kit::MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false };
            window.dispatch_event(down.to_platform_input(), cx);
            window.dispatch_event(gpui_kit::MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 }.to_platform_input(), cx);
        })
        .unwrap();
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/x?y=1"));
        assert_eq!(terminal.update(cx, |terminal, _| terminal.selected_text()), None);

        // A file named on screen is shown by a click with Ctrl held: in the
        // files panel, since it is in the folder of the conversation in
        // front. One that is not there is no link.
        std::fs::create_dir_all(work.join("src")).unwrap();
        std::fs::write(work.join("src/x.rs"), "fn x() {}\n").unwrap();
        let folder = shell.update(cx, |shell, _| shell.sidebar.folders[0].id);
        shell.update(cx, |shell, cx| shell.new_conversation(folder, None, cx));
        terminal.update(cx, |terminal, _| terminal.type_text("clear; echo 'error at src/x.rs:12:5 and src/gone.rs:1'\r"));
        let deadline = Instant::now() + Duration::from_secs(10);
        let row = loop {
            let snapshot = terminal.update(cx, |terminal, _| terminal.snapshot());
            if let Some(row) = (0..snapshot.rows).find(|row| snapshot.row_text(*row) == "error at src/x.rs:12:5 and src/gone.rs:1") {
                break row;
            }
            assert!(Instant::now() < deadline, "the paths never came up; the terminal shows:\n{}", screen(cx));
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        };
        let ctrl_click = |cx: &mut TestAppContext, col: usize| {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
            let on = terminal.update(cx, |terminal, _| terminal.cell_bounds(col, row)).expect("the grid is drawn");
            cx.update_window(window, |_, window, cx| {
                let position = point(on.origin.x + on.size.width * 0.5, on.origin.y + on.size.height * 0.5);
                let modifiers = gpui_kit::Modifiers { control: true, ..Default::default() };
                let down = gpui_kit::MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false };
                window.dispatch_event(down.to_platform_input(), cx);
                window.dispatch_event(gpui_kit::MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 }.to_platform_input(), cx);
            })
            .unwrap();
        };
        // On the name that is no file: nothing comes up beside the conversation.
        ctrl_click(cx, 30);
        cx.run_until_parked();
        assert!(shell.update(cx, |shell, _| shell.files_panel().is_none()));
        ctrl_click(cx, 12);
        until(cx, &shell, "the files panel", |shell| shell.files_panel().is_some());
        let files = shell.update(cx, |shell, _| shell.files_panel()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while files.update(cx, |files, _| files.selected().map(str::to_string)).as_deref() != Some("src/x.rs") {
            assert!(Instant::now() < deadline, "the file was not shown");
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        // The panel goes again, so that what follows has the terminal as it was.
        shell.update(cx, |shell, cx| shell.toggle_files(cx));

        // A program that asks for the mouse is told of it instead. `cat -v`
        // shows what it is sent: a click is reported with its place and
        // selects nothing, and the wheel is the program's too.
        terminal.update(cx, |terminal, _| terminal.type_text("clear; printf '\\033[?1000h\\033[?1006h'; cat -v\r"));
        let mouse_is = |cx: &mut TestAppContext, the_programs: bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while terminal.update(cx, |terminal, _| terminal.takes_the_mouse()) != the_programs {
                assert!(Instant::now() < deadline, "the mouse never changed hands; the terminal shows:\n{}", screen(cx));
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        mouse_is(cx, true);
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        let over = terminal.update(cx, |terminal, _| terminal.cell_bounds(8, 2)).expect("the grid is drawn");
        let position = point(over.origin.x + over.size.width * 0.5, over.origin.y + over.size.height * 0.5);
        let click_with = |cx: &mut TestAppContext, modifiers: gpui_kit::Modifiers| {
            cx.update_window(window, |_, window, cx| {
                let down = gpui_kit::MouseDownEvent { button: MouseButton::Left, position, modifiers, click_count: 1, first_mouse: false };
                window.dispatch_event(down.to_platform_input(), cx);
                window.dispatch_event(gpui_kit::MouseUpEvent { button: MouseButton::Left, position, modifiers, click_count: 1 }.to_platform_input(), cx);
            })
            .unwrap();
        };
        click_with(cx, gpui_kit::Modifiers::default());
        wait_for(cx, "^[[<0;9;3M^[[<0;9;3m");
        assert_eq!(terminal.update(cx, |terminal, _| terminal.selected_text()), None, "the click was the program's");
        cx.update_window(window, |_, window, cx| {
            let wheel = gpui_kit::ScrollWheelEvent {
                position,
                delta: gpui_kit::ScrollDelta::Lines(point(0., 1.)),
                modifiers: gpui_kit::Modifiers::default(),
                touch_phase: gpui_kit::TouchPhase::Moved,
            };
            window.dispatch_event(wheel.to_platform_input(), cx);
        })
        .unwrap();
        wait_for(cx, "^[[<64;9;3M^[[<64;9;3M^[[<64;9;3M");
        // With Shift the mouse is the terminal's own again: the click
        // selects, and the program hears nothing of it.
        let before = screen(cx);
        click_with(cx, gpui_kit::Modifiers { shift: true, ..Default::default() });
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(100));
        cx.run_until_parked();
        assert_eq!(screen(cx), before);
        // The program ends and takes its asking back.
        // (Ctrl+C throws away what was typed behind it, so the next line
        // waits for the shell to be back.)
        terminal.update(cx, |terminal, _| terminal.type_text("\x03"));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !screen(cx).trim_end().ends_with('$') {
            assert!(Instant::now() < deadline, "the shell never came back; the terminal shows:\n{}", screen(cx));
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        terminal.update(cx, |terminal, _| terminal.type_text("printf '\\033[?1000l\\033[?1006l'; clear\r"));
        mouse_is(cx, false);

        // The shell is told to go: its tab goes with it, and the panel.
        terminal.update(cx, |terminal, _| terminal.type_text("exit\r"));
        until(cx, &shell, "the terminal to close", |shell| shell.terminals.is_empty());
        assert!(!shell.update(cx, |shell, _| shell.terminal_shown));
        drop(terminal);

        // A second one, closed by its button while its shell still runs:
        // the shell is ended, not left behind.
        // A length of sleep that is this test run's own, to find it by.
        let program = format!("sleep 300.{:07}", std::process::id());
        let children = || {
            let listed = std::process::Command::new("pgrep").args(["-f", &format!("^{program}$")]).output();
            listed.map(|output| String::from_utf8_lossy(&output.stdout).split_whitespace().count()).unwrap_or(0)
        };
        shell.update(cx, |shell, cx| shell.new_terminal(Some("/bin/sh".into()), cx));
        let terminal = shell.update(cx, |shell, _| shell.terminals[0].clone());
        // A program running in it, as a dev server would be.
        terminal.update(cx, |terminal, _| terminal.type_text(&format!("{program}\r")));
        let deadline = Instant::now() + Duration::from_secs(10);
        while children() == 0 {
            assert!(Instant::now() < deadline, "the terminal's program never started");
            std::thread::sleep(Duration::from_millis(20));
        }
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("terminal-close-0", cx);
        })
        .unwrap();
        assert!(shell.update(cx, |shell, _| shell.terminals.is_empty()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while children() > 0 {
            assert!(Instant::now() < deadline, "the terminal's program outlived its tab");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(terminal);

        // One asked for in a directory of its own (a folder's menu, a line
        // of the files panel): its shell starts there, and it is named for it.
        let inner = work.join("子目录");
        std::fs::create_dir_all(&inner).unwrap();
        shell.update(cx, |shell, cx| shell.new_terminal_in(inner.to_string_lossy().into_owned(), Some("/bin/sh".into()), cx));
        let terminal = shell.update(cx, |shell, _| shell.terminals[0].clone());
        assert_eq!(terminal.update(cx, |terminal, _| terminal.title()).as_ref(), "子目录");
        terminal.update(cx, |terminal, _| terminal.type_text("test \"$(basename \"$PWD\")\" = 子目录 && echo here-$((1+1))\r"));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = terminal.update(cx, |terminal, _| terminal.snapshot());
            if (0..snapshot.rows).any(|row| snapshot.row_text(row) == "here-2") {
                break;
            }
            assert!(Instant::now() < deadline, "the shell did not start in the directory");
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        shell.update(cx, |shell, cx| shell.close_terminal(0, cx));
        drop(terminal);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// A directory added as a folder shows up in the list, ready for its
    /// first conversation; adding it again does not add it twice.
    #[gpui_kit::test]
    fn a_directory_is_opened_as_a_folder(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (_window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let project = dir.path().join("我的项目");
        std::fs::create_dir_all(&project).unwrap();

        shell.update(cx, |shell, cx| shell.open_folder(project.clone(), cx));
        until(cx, &shell, "the folder", |shell| shell.sidebar.folders.len() == 1);
        let (name, rows) = shell.update(cx, |shell, _| (shell.sidebar.folders[0].name.clone(), shell.rows.clone()));
        assert_eq!(name, "我的项目");
        assert_eq!(rows, [Row::Folder { folder: 0, conversations: 0 }]);

        shell.update(cx, |shell, cx| shell.open_folder(project.clone(), cx));
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(100));
        cx.run_until_parked();
        assert_eq!(shell.update(cx, |shell, _| shell.sidebar.folders.len()), 1);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// A window a test opens starts none of the agents of the machine it
    /// runs on, whatever is installed there: a new conversation with one of
    /// the agents the application comes knowing is told the agent is not
    /// to be had, and no session is opened. (A new conversation opens its
    /// session at once, so without this every test that opens one would
    /// start the developer's own agent.)
    #[gpui_kit::test]
    fn a_window_a_test_opens_starts_none_of_the_machines_agents(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        assert!(!core.may_use(AgentType::ClaudeCode) && !core.may_use(AgentType::Codex));
        assert!(core.may_use(AgentType::custom("of-this-test").expect("an id the core takes")), "one registered here may be");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let folder = runtime.block_on(folder_service::add_folder(&core.state.db.conn, work.to_str().unwrap())).unwrap().id;
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the folder", |shell| shell.sidebar.folders.len() == 1);

        for agent in [AgentType::ClaudeCode, AgentType::Codex] {
            shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(agent), cx));
            let mut view = None;
            for _ in 0..40 {
                cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
                cx.executor().advance_clock(Duration::from_millis(50));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(10));
                view = shell.update(cx, |shell, _| shell.tabs.active_tab().and_then(|tab| tab.content.clone()));
                if view.as_ref().is_some_and(|view| view.update(cx, |view, _| view.needs_attention())) {
                    break;
                }
            }
            let view = view.expect("the tab's view");
            // Told it is not installed, which is what the view then offers to mend; nothing is connected.
            assert!(view.update(cx, |view, _| view.needs_attention() && !view.is_connected()), "{agent}");
            // Asking for the install is refused the same way.
            assert!(runtime.block_on(core.install_agent(agent, false, "a-test".into())).is_err());
            assert!(runtime.block_on(core.uninstall_agent(agent, "a-test".into())).is_err());
        }
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// With nothing open, the main area greets, offers the ways to begin,
    /// and says one thing worth knowing; the ways lead where they say.
    #[gpui_kit::test]
    fn with_nothing_open_the_window_offers_the_ways_to_begin(cx: &mut TestAppContext) {
        use super::{plain, tip_key};
        // The catalog's marks for the web page are left out; what looks like one and is none stays.
        assert_eq!(plain("今天准备<highlight>做些什么</highlight>呢？"), "今天准备做些什么呢？");
        assert_eq!(plain("<shortcut>Ctrl+T</shortcut> 新建"), "Ctrl+T 新建");
        assert_eq!(plain("a < b 且 b > c"), "a < b 且 b > c");
        assert_eq!(plain("没有记号"), "没有记号");
        // A tip a day, the same all day, and every one of them in the catalog.
        assert_eq!(tip_key(3), tip_key(3));
        assert_ne!(tip_key(3), tip_key(4));

        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        for day in 0..7 {
            let tip = shell.update(cx, |shell, _| shell.catalog.t(&tip_key(day)));
            assert!(!tip.is_empty() && !tip.starts_with("Folder."), "day {day}: {tip}");
        }
        let tap = |cx: &mut TestAppContext, id: &'static str| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
        };
        // To the board of tasks, and back to the welcome when it is left.
        tap(cx, "welcome-tasks");
        assert_eq!(shell.update(cx, |shell, _| shell.page_name()), "tasks");
        shell.update(cx, |shell, cx| shell.toggle_tasks_page(cx));
        tap(cx, "welcome-automations");
        assert_eq!(shell.update(cx, |shell, _| shell.page_name()), "automations");
        shell.update(cx, |shell, cx| shell.toggle_automations_page(cx));
        // The form a repository is cloned through comes up in the sidebar.
        tap(cx, "welcome-clone");
        assert!(shell.update(cx, |shell, _| shell.is_cloning()));
        // A conversation that belongs to no folder: the welcome gives way to its tab.
        tap(cx, "welcome-chat");
        until(cx, &shell, "the chat's tab", |shell| !shell.tabs.is_empty());
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The status bar says how the companion's service stands, in the
    /// words for each way it can stand; and the count of conversations
    /// leads to what they cost.
    #[gpui_kit::test]
    fn the_status_bar_says_how_the_companion_stands_and_leads_to_the_usage(cx: &mut TestAppContext) {
        use crate::core::{Companion, CompanionState};
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        assert_eq!(shell.update(cx, |shell, _| shell.companion_lines()), ["codeg-mcp 服务 · 未知"], "not asked yet");

        let status = Companion {
            state: CompanionState::Stopped,
            socket: "/run/somewhere/codeg.sock".into(),
            program: Some("/opt/codeg/codeg-mcp".into()),
            sessions: 2,
            delegations: 1,
            depth_limit: 3,
            last_error: Some("address in use".into()),
            can_start: true,
        };
        shell.update(cx, |shell, _| shell.companion = Some(status.clone()));
        assert_eq!(
            shell.update(cx, |shell, _| shell.companion_lines()),
            [
                "codeg-mcp 服务 · 未运行",
                "Broker 套接字没有响应，伴生进程连不回 codeg。",
                "地址  /run/somewhere/codeg.sock",
                "伴生程序  /opt/codeg/codeg-mcp",
                "智能体会话  2",
                "进行中的委派  1",
                "深度上限  3",
                "上次错误：address in use",
            ]
        );
        // No program on disk: said so, and no place it listens at.
        shell.update(cx, |shell, _| {
            shell.companion = Some(Companion { state: CompanionState::Missing, socket: String::new(), program: None, last_error: None, sessions: 0, delegations: 0, ..status.clone() });
        });
        assert_eq!(
            shell.update(cx, |shell, _| shell.companion_lines()),
            ["codeg-mcp 服务 · 伴生程序缺失", "磁盘上找不到 codeg-mcp 可执行文件。", "伴生程序  未找到", "智能体会话  0", "进行中的委派  0", "深度上限  3"]
        );
        for (state, word) in [(CompanionState::Running, "运行中"), (CompanionState::Disabled, "未启用工具")] {
            shell.update(cx, |shell, _| shell.companion = Some(Companion { state, ..status.clone() }));
            assert_eq!(shell.update(cx, |shell, _| shell.companion_lines()[0].clone()), format!("codeg-mcp 服务 · {word}"));
        }
        // Asked for real: this process has an answer, whatever it is.
        shell.update(cx, |shell, cx| {
            shell.companion = None;
            shell.refresh_companion(cx);
        });
        until(cx, &shell, "word of the service", |shell| shell.companion.is_some());

        // The count of conversations, pressed, shows the usage page; pressed again it stays.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("stats-conversations", cx);
        })
        .unwrap();
        assert!(shell.update(cx, |shell, _| shell.page == Page::Usage));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("stats-conversations", cx);
        })
        .unwrap();
        assert!(shell.update(cx, |shell, _| shell.page == Page::Usage));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// What is said in passing shows over the window and goes by itself;
    /// opening a folder and taking it off the list are said, and so is a
    /// folder that could not be opened.
    #[gpui_kit::test]
    fn what_is_said_in_passing_shows_over_the_window_and_goes(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let shown = |cx: &mut TestAppContext| cx.update_window(window, |_, window, cx| window.notifications(cx).len()).unwrap();
        assert_eq!(shown(cx), 0);

        shell.update(cx, |shell, cx| shell.say(Said::Note, "一句话", cx));
        cx.run_until_parked();
        assert_eq!(shown(cx), 1);
        assert_eq!(shell.update(cx, |shell, _| shell.said()), [(Said::Note, "一句话".to_string())]);
        // A few seconds, and it is gone from the window; what was said is still known.
        for _ in 0..140 {
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
        }
        assert_eq!(shown(cx), 0);
        assert_eq!(shell.update(cx, |shell, _| shell.said().len()), 1);

        // A folder opened, and taken off the list again.
        let project = dir.path().join("我的项目");
        std::fs::create_dir_all(&project).unwrap();
        shell.update(cx, |shell, cx| shell.open_folder(project.clone(), cx));
        until(cx, &shell, "the folder", |shell| shell.sidebar.folders.len() == 1);
        assert_eq!(shell.update(cx, |shell, _| shell.said().last().cloned()), Some((Said::Done, "已打开文件夹 我的项目".to_string())));
        cx.run_until_parked();
        assert_eq!(shown(cx), 1);
        let folder = shell.update(cx, |shell, _| shell.sidebar.folders[0].id);
        shell.update(cx, |shell, cx| shell.remove_folder(folder, cx));
        until(cx, &shell, "the folder to go", |shell| shell.sidebar.closed.contains(&folder));
        assert_eq!(shell.update(cx, |shell, _| shell.said().last().cloned()), Some((Said::Done, "已移除文件夹 我的项目".to_string())));

        // One that is not there: said as a failure, with the reason.
        shell.update(cx, |shell, cx| shell.open_folder(dir.path().join("没有这个目录"), cx));
        let (kind, text) = shell.update(cx, |shell, _| shell.said().last().cloned()).unwrap();
        assert_eq!(kind, Said::Failed);
        assert!(text.starts_with("打开文件夹失败") && text.ends_with("没有这个目录"), "{text}");
        cx.run_until_parked();
        assert_eq!(shell.update(cx, |shell, _| (shell.said().len(), shell.sidebar.folders.len())), (4, 1), "nothing was added");

        // Only the last few are kept.
        shell.update(cx, |shell, cx| {
            for index in 0..30 {
                shell.say(Said::Note, format!("第 {index} 句"), cx);
            }
        });
        let said = shell.update(cx, |shell, _| shell.said());
        assert_eq!(said.len(), Shell::SAID_KEPT);
        assert_eq!(said.last().map(|(_, text)| text.as_str()), Some("第 29 句"));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The changes panel against a real repository: a file changed and a
    /// file added show up with their changes, a folder that is no
    /// repository says so, and the panel follows the conversation in front.
    #[gpui_kit::test]
    fn the_changes_panel_shows_what_git_says_changed_in_the_front_folder(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");

        // A repository with one commit, then a change and a new file; and a plain directory.
        let (repo, plain) = (dir.path().join("repo"), dir.path().join("plain"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&plain).unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&repo)
                .output()
                .expect("git runs");
            assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
        };
        git(&["init", "-q"]);
        // The panel's commit is git's own: it needs to know who commits.
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid"), ("commit.gpgsign", "false")] {
            git(&["config", key, value]);
        }
        std::fs::write(repo.join("main.rs"), "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        std::fs::write(repo.join("main.rs"), "fn main() {\n    println!(\"你好\");\n}\n").unwrap();
        std::fs::write(repo.join("新文件.txt"), "第一行\n第二行\n").unwrap();

        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let mut ids = Vec::new();
            for (path, title) in [(&repo, "在仓库里"), (&plain, "不在仓库里")] {
                let folder = folder_service::add_folder(conn, path.to_str().unwrap()).await.unwrap().id;
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 2);
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        until(cx, &shell, "the tab", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));

        shell.update(cx, |shell, cx| shell.toggle_changes(cx));
        until(cx, &shell, "the panel", |shell| shell.changes.is_some());
        let panel = shell.update(cx, |shell, _| shell.changes.clone()).expect("the panel");
        let settle = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&crate::changes::ChangesView) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !panel.update(cx, |panel, _| done(panel)) {
                let said = panel.update(cx, |panel, _| panel.outcome());
                assert!(Instant::now() < deadline, "waiting for {what}; the panel says {said:?}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        settle(cx, "the changes", &|panel| panel.changes().len() == 2 && !panel.diff_rows().is_empty());
        let (changes, diff) = panel.update(cx, |panel, _| (panel.changes().to_vec(), panel.diff_rows().to_vec()));
        assert_eq!(
            changes.iter().map(|change| (change.status.as_str(), change.file.as_str())).collect::<Vec<_>>(),
            [("M", "main.rs"), ("??", "新文件.txt")]
        );
        // The first file's change is shown without being asked for.
        use crate::changes::LineKind;
        let texts = |kind: LineKind, rows: &[crate::changes::DiffRow]| {
            rows.iter().filter(|row| row.kind == kind).map(|row| row.text.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(texts(LineKind::Removed, &diff), ["-    println!(\"hi\");"]);
        assert_eq!(texts(LineKind::Added, &diff), ["+    println!(\"你好\");"]);

        // The same change side by side: the line taken out against the one
        // put in, each with its number, and the lines that stayed on both
        // sides. The switch is for every change shown, and is stored.
        use crate::diff::{Paired, Side, SideBySide};
        assert!(!cx.update(|cx| SideBySide::get(cx)));
        let layout = |cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click("changes-layout", cx);
                window.render_frame(cx);
            })
            .unwrap();
        };
        layout(cx);
        assert!(cx.update(|cx| SideBySide::get(cx)));
        let line = |number: u32, text: &str| Side { number, text: text.to_string().into() };
        let paired = panel.update(cx, |panel, _| panel.paired().to_vec());
        assert_eq!(
            paired.iter().filter(|row| !matches!(row, Paired::Across { .. })).cloned().collect::<Vec<_>>(),
            [
                Paired::Same { left: line(1, "fn main() {"), right: line(1, "fn main() {") },
                Paired::Changed { left: Some(line(2, "    println!(\"hi\");")), right: Some(line(2, "    println!(\"你好\");")) },
                Paired::Same { left: line(3, "}"), right: line(3, "}") },
            ]
        );
        runtime.block_on(core.in_order(async {})).unwrap();
        assert!(runtime.block_on(core.diff_side_by_side()));
        layout(cx);
        runtime.block_on(core.in_order(async {})).unwrap();
        assert!(!cx.update(|cx| SideBySide::get(cx)) && !runtime.block_on(core.diff_side_by_side()));

        // Clicking the new file shows its content as the change.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("change", 1usize), cx);
        })
        .unwrap();
        settle(cx, "the new file", &|panel| panel.diff_rows().iter().any(|row| row.text.as_ref() == "+第一行"));

        // Committed from the panel: the changed file, not the new one, which is unticked first.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("change-tick-1", cx);
            window.render_frame(cx);
            window.click("commit-message", cx);
            window.input("改成中文问候", cx);
            window.click("commit-button", cx);
        })
        .unwrap();
        settle(cx, "the commit", &|panel| panel.changes().len() == 1);
        assert_eq!(panel.update(cx, |panel, _| panel.changes()[0].file.clone()), "新文件.txt");
        let log = std::process::Command::new("git").args(["log", "--format=%s", "--name-only", "-1"]).current_dir(&repo).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).split_whitespace().collect::<Vec<_>>(), ["改成中文问候", "main.rs"]);

        // Changed again on disk, behind the window's back: the folder the
        // panel shows is watched, so the change is there without anyone
        // asking the panel to look.
        assert_eq!(shell.update(cx, |shell, _| shell.watching().map(str::to_string)).as_deref(), repo.to_str());
        std::fs::write(repo.join("main.rs"), "乱改一通\n").unwrap();
        settle(cx, "the new change", &|panel| panel.changes().len() == 2);
        // Put back: the row asks first, then the file is what the commit has.
        panel.update(cx, |panel, cx| panel.ask_rollback("main.rs".into(), cx));
        assert_eq!(std::fs::read_to_string(repo.join("main.rs")).unwrap(), "乱改一通\n", "asking changes nothing");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("rollback-confirm-0", cx);
        })
        .unwrap();
        settle(cx, "the rollback", &|panel| panel.changes().len() == 1);
        assert!(std::fs::read_to_string(repo.join("main.rs")).unwrap().contains("你好"));

        // The other conversation's folder is no repository: the panel follows and says so.
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        settle(cx, "the other folder", &|panel| panel.root() == plain.to_str() && !panel.is_loading());
        assert!(!panel.update(cx, |panel, _| panel.is_repository()));
        assert!(panel.update(cx, |panel, _| panel.changes().is_empty()));

        // Back to the repository: nothing but the new file.
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        settle(cx, "the repository again", &|panel| panel.root() == repo.to_str() && panel.changes().len() == 1);
        assert!(panel.update(cx, |panel, _| panel.is_repository()));
        // The watch follows the folder in front, and ends with the panel.
        assert_eq!(shell.update(cx, |shell, _| shell.watching().map(str::to_string)).as_deref(), repo.to_str());
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        settle(cx, "the other folder once more", &|panel| panel.root() == plain.to_str());
        assert_eq!(shell.update(cx, |shell, _| shell.watching().map(str::to_string)).as_deref(), plain.to_str());
        shell.update(cx, |shell, cx| shell.toggle_changes(cx));
        assert_eq!(shell.update(cx, |shell, _| shell.watching().map(str::to_string)), None);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The commits panel against a real repository: the commits newest
    /// first, the files one of them changed with their counts, what it
    /// changed in the one clicked; and a folder that is no repository.
    #[gpui_kit::test]
    fn the_commits_panel_shows_the_commits_and_what_one_of_them_changed(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");

        let (repo, plain) = (dir.path().join("repo"), dir.path().join("plain"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&plain).unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(["-c", "user.name=某人", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&repo)
                .output()
                .expect("git runs");
            assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
        };
        git(&["init", "-q"]);
        std::fs::write(repo.join("main.rs"), "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        std::fs::write(repo.join("main.rs"), "fn main() {\n    println!(\"你好\");\n}\n").unwrap();
        std::fs::write(repo.join("说明.md"), "第一行\n第二行\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "改成中文问候\n\n顺手加了说明。"]);
        std::fs::remove_file(repo.join("说明.md")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "third"]);

        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let mut ids = Vec::new();
            for (path, title) in [(&repo, "在仓库里"), (&plain, "不在仓库里")] {
                let folder = folder_service::add_folder(conn, path.to_str().unwrap()).await.unwrap().id;
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 2);
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        until(cx, &shell, "the tab", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));

        // The button in the status bar shows it, in the place of whichever panel was there.
        shell.update(cx, |shell, cx| shell.toggle_changes(cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("log-toggle", cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), Some(Side::Log));
        let panel = shell.update(cx, |shell, _| shell.log_panel()).expect("the panel");
        let settle = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&crate::gitlog::LogView) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !panel.update(cx, |panel, _| done(panel)) {
                assert!(Instant::now() < deadline, "waiting for {what}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        settle(cx, "the commits", &|panel| panel.commits().len() == 3);
        let commits = panel.update(cx, |panel, _| panel.commits().to_vec());
        assert_eq!(commits.iter().map(|commit| commit.subject()).collect::<Vec<_>>(), ["third", "改成中文问候", "first"]);
        assert!(commits.iter().all(|commit| commit.author == "某人" && commit.pushed.is_none()), "no branch is tracked: {commits:?}");
        assert!(commits[1].message.contains("顺手加了说明。"), "the whole message is kept");
        assert!(panel.update(cx, |panel, _| panel.files().is_empty()), "nothing is open yet");

        // Clicking a commit shows its files, and what it changed in the first of them.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("commit", 1usize), cx);
        })
        .unwrap();
        settle(cx, "the files of the commit", &|panel| panel.files().len() == 2 && !panel.diff_rows().is_empty());
        let (files, diff) = panel.update(cx, |panel, _| (panel.files().to_vec(), panel.diff_rows().to_vec()));
        assert_eq!(
            files.iter().map(|file| (file.status.as_str(), file.path.as_str(), file.added, file.removed)).collect::<Vec<_>>(),
            [("M", "main.rs", 1, 1), ("A", "说明.md", 2, 0)]
        );
        use crate::changes::LineKind;
        let texts = |kind: LineKind, rows: &[crate::changes::DiffRow]| {
            rows.iter().filter(|row| row.kind == kind).map(|row| row.text.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(texts(LineKind::Removed, &diff), ["-    println!(\"hi\");"]);
        assert_eq!(texts(LineKind::Added, &diff), ["+    println!(\"你好\");"]);

        // The other file of it.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("commit-file", 1usize), cx);
        })
        .unwrap();
        settle(cx, "the other file", &|panel| panel.diff_rows().iter().any(|row| row.text.as_ref() == "+第一行"));
        assert!(texts(LineKind::Removed, &panel.update(cx, |panel, _| panel.diff_rows().to_vec())).is_empty());

        // Another commit takes its place; clicking the open one puts it away.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("commit", 0usize), cx);
        })
        .unwrap();
        settle(cx, "the last commit", &|panel| panel.files().len() == 1 && panel.diff_rows().iter().any(|row| row.text.as_ref() == "-第一行"));
        assert_eq!(panel.update(cx, |panel, _| (panel.files()[0].status.clone(), panel.files()[0].removed)), ("D".to_string(), 2));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("commit", 0usize), cx);
        })
        .unwrap();
        assert!(panel.update(cx, |panel, _| panel.files().is_empty() && panel.diff_rows().is_empty()));

        // A commit made elsewhere is there after looking again.
        std::fs::write(repo.join("main.rs"), "fn main() {}\n").unwrap();
        git(&["commit", "-q", "-am", "fourth"]);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("log-refresh", cx);
        })
        .unwrap();
        settle(cx, "the new commit", &|panel| panel.commits().len() == 4);
        assert_eq!(panel.update(cx, |panel, _| panel.commits()[0].subject().to_string()), "fourth");

        // The other conversation's folder is no repository: the panel follows and says so.
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        settle(cx, "the other folder", &|panel| panel.root() == plain.to_str() && !panel.is_loading());
        assert!(!panel.update(cx, |panel, _| panel.is_repository()));
        assert!(panel.update(cx, |panel, _| panel.commits().is_empty()));
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        settle(cx, "the repository again", &|panel| panel.root() == repo.to_str() && panel.commits().len() == 4);

        // The key that brings back the last panel brings this one back.
        shell.update(cx, |shell, cx| shell.toggle_side_panel(cx));
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), None);
        shell.update(cx, |shell, cx| shell.toggle_side_panel(cx));
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), Some(Side::Log));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The details panel: what the row of the conversation in front says,
    /// following the tab in front and the row as it changes, and a field's
    /// value copied by clicking it.
    #[gpui_kit::test]
    fn the_details_panel_shows_the_conversation_in_front(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let work = dir.path().join("工作");
        std::fs::create_dir_all(&work).unwrap();
        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, work.to_str().unwrap()).await.unwrap().id;
            let mut ids = Vec::new();
            for title in ["甲", "乙"] {
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 2);
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("details-toggle", cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| shell.side_panel()), Some(Side::Details));
        let panel = shell.update(cx, |shell, _| shell.details_panel()).expect("the panel");
        let field = |cx: &mut TestAppContext, name: &str| panel.update(cx, |panel, _| panel.fields().into_iter().find(|(field, _)| *field == name).map(|(_, value)| value));
        let settle = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&crate::details::DetailsView) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !panel.update(cx, |panel, _| done(panel)) {
                assert!(Instant::now() < deadline, "waiting for {what}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        settle(cx, "the conversation", &|panel| panel.shown().is_some_and(|shown| shown.id == ids[0]) && !panel.is_loading());
        assert_eq!(field(cx, "fieldTitle").as_deref(), Some("甲"));
        assert_eq!(field(cx, "sessionId"), Some(ids[0].to_string()));
        assert_eq!(field(cx, "agent").as_deref(), Some("Claude Code"));
        assert_eq!(field(cx, "folder").as_deref(), Some("工作"));
        assert_eq!(field(cx, "folderPath"), work.to_str().map(str::to_string));
        assert_eq!(field(cx, "externalId"), None, "it has no session yet: the field is left out");
        // No session file: nothing is known of what it cost, and that is not a failure.
        assert_eq!(panel.update(cx, |panel, _| (panel.totals(), panel.cost_fields().len())), (None, 0));

        // A field's value is copied by clicking its line: the path is the ninth of those shown here.
        let at = panel.update(cx, |panel, _| panel.fields().iter().position(|(field, _)| *field == "folderPath")).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("detail", at), cx);
        })
        .unwrap();
        assert_eq!(cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text())), work.to_str().map(str::to_string));

        // The row changes, and what is shown of it; another tab comes to the front, and its row is shown.
        shell.update(cx, |shell, cx| shell.set_conversation_done(ids[0], true, cx));
        settle(cx, "the status", &|panel| panel.shown().is_some_and(|shown| shown.status == "completed"));
        assert_eq!(field(cx, "status").as_deref(), Some("已完成"));
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        settle(cx, "the other conversation", &|panel| panel.shown().is_some_and(|shown| shown.id == ids[1]));
        assert_eq!(field(cx, "fieldTitle").as_deref(), Some("乙"));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// Changes put by and brought back, a branch merged, deleted, and one
    /// that conflicts: all from the changes panel, against a real repository.
    #[gpui_kit::test]
    fn changes_are_put_by_and_branches_merged_and_deleted_from_the_changes_panel(cx: &mut TestAppContext) {
        use crate::changes::ChangesView;
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
                .args(args)
                .current_dir(&repo)
                .output()
                .expect("git runs");
            assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
            String::from_utf8_lossy(&done.stdout).trim().to_string()
        };
        git(&["init", "-q"]);
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid"), ("commit.gpgsign", "false")] {
            git(&["config", key, value]);
        }
        std::fs::write(repo.join("main.rs"), "fn main() {}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "first"]);
        // A branch that adds a file, one whose work is nowhere else, and one that changes the same line as main will.
        git(&["checkout", "-q", "-b", "feature"]);
        std::fs::write(repo.join("feature.rs"), "// 新功能\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "feature"]);
        git(&["checkout", "-q", "-b", "wip", "main"]);
        std::fs::write(repo.join("wip.rs"), "// 半成品\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "wip"]);
        git(&["checkout", "-q", "-b", "clash", "main"]);
        std::fs::write(repo.join("main.rs"), "fn main() { clash(); }\n").unwrap();
        git(&["commit", "-q", "-am", "clash"]);
        git(&["checkout", "-q", "main"]);

        let id = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, repo.to_str().unwrap()).await.unwrap().id;
            conversation_service::create(conn, folder, AgentType::ClaudeCode, Some("在仓库里".into()), None).await.unwrap().id
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 1);
        shell.update(cx, |shell, cx| shell.open_conversation(id, cx));
        until(cx, &shell, "the tab", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));
        shell.update(cx, |shell, cx| shell.toggle_changes(cx));
        until(cx, &shell, "the panel", |shell| shell.changes.is_some());
        let panel = shell.update(cx, |shell, _| shell.changes.clone()).expect("the panel");
        let settle = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&ChangesView) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !panel.update(cx, |panel, _| done(panel)) {
                let said = panel.update(cx, |panel, _| panel.said());
                assert!(Instant::now() < deadline, "waiting for {what}; the panel says {said:?}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        settle(cx, "the branches", &|panel| panel.branches().len() == 4 && panel.branch() == Some("main"));

        // A change put by: the file is as the commit has it; brought back, it is changed again.
        std::fs::write(repo.join("main.rs"), "fn main() { mine(); }\n").unwrap();
        panel.update(cx, |panel, cx| panel.refresh(cx));
        settle(cx, "the change", &|panel| panel.changes().len() == 1);
        panel.update(cx, |panel, cx| panel.stash(cx));
        settle(cx, "the change to be put by", &|panel| panel.changes().is_empty() && panel.stashes().len() == 1);
        assert_eq!(std::fs::read_to_string(repo.join("main.rs")).unwrap(), "fn main() {}\n");
        assert_eq!(panel.update(cx, |panel, _| panel.said()), Some((true, "更改已贮藏".to_string())));
        // Left on the pile when asked to be, taken off it otherwise.
        panel.update(cx, |panel, cx| panel.unstash(0, true, cx));
        settle(cx, "the change back", &|panel| panel.changes().len() == 1 && panel.stashes().len() == 1);
        git(&["checkout", "-q", "--", "main.rs"]);
        panel.update(cx, |panel, cx| panel.unstash(0, false, cx));
        settle(cx, "the change back for good", &|panel| panel.changes().len() == 1 && panel.stashes().is_empty());
        assert_eq!(std::fs::read_to_string(repo.join("main.rs")).unwrap(), "fn main() { mine(); }\n");
        // Put by again and thrown away.
        panel.update(cx, |panel, cx| panel.stash(cx));
        settle(cx, "it to be put by again", &|panel| panel.stashes().len() == 1);
        panel.update(cx, |panel, cx| panel.drop_stash(0, cx));
        settle(cx, "it to be thrown away", &|panel| panel.stashes().is_empty() && panel.changes().is_empty());

        // A branch merged: its file is here, and it says how many commits came.
        panel.update(cx, |panel, cx| panel.merge("feature".into(), cx));
        settle(cx, "the merge", &|panel| panel.said().is_some_and(|(fine, text)| fine && text == "已合并 1 个提交"));
        assert!(repo.join("feature.rs").is_file());
        // Merged, it is deleted for the asking.
        panel.update(cx, |panel, cx| panel.delete_branch("feature".into(), false, cx));
        settle(cx, "the branch to go", &|panel| !panel.branches().contains(&"feature".to_string()));
        // One whose commits are nowhere else is asked about first.
        panel.update(cx, |panel, cx| panel.delete_branch("wip".into(), false, cx));
        settle(cx, "the question", &|panel| panel.asks_to_force_delete() == Some("wip"));
        assert!(panel.update(cx, |panel, _| panel.branches().contains(&"wip".to_string())));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("branch-force-delete", cx);
        })
        .unwrap();
        settle(cx, "the branch to go all the same", &|panel| !panel.branches().contains(&"wip".to_string()) && panel.asks_to_force_delete().is_none());

        // A merge that conflicts lists the file, and is given up from the panel.
        std::fs::write(repo.join("main.rs"), "fn main() { main_side(); }\n").unwrap();
        git(&["commit", "-q", "-am", "main side"]);
        panel.update(cx, |panel, cx| panel.merge("clash".into(), cx));
        settle(cx, "the conflict", &|panel| panel.conflicts() == ["main.rs"]);
        assert!(std::fs::read_to_string(repo.join("main.rs")).unwrap().contains("<<<<<<<"));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("merge-abort", cx);
        })
        .unwrap();
        settle(cx, "the merge to be given up", &|panel| panel.conflicts().is_empty() && panel.said() == Some((true, "合并已中止".to_string())));
        assert_eq!(std::fs::read_to_string(repo.join("main.rs")).unwrap(), "fn main() { main_side(); }\n");

        // Merged again, the conflict is settled from the panel: the side
        // that is checked out is taken for the file, and the merge carried through.
        use crate::core::Underway;
        let click = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
        };
        panel.update(cx, |panel, cx| panel.merge("clash".into(), cx));
        settle(cx, "the conflict again", &|panel| panel.conflicts() == ["main.rs"] && panel.underway() == Some(Underway::Merge));
        click(cx, ("conflict-local", 0usize).into());
        settle(cx, "the file to be settled", &|panel| panel.conflicts().is_empty() && panel.said() == Some((true, "文件已解决".to_string())));
        assert_eq!(panel.update(cx, |panel, _| panel.underway()), Some(Underway::Merge), "settled, but the merge is not concluded yet");
        assert_eq!(std::fs::read_to_string(repo.join("main.rs")).unwrap(), "fn main() { main_side(); }\n");
        click(cx, "merge-finish".into());
        settle(cx, "the merge to be concluded", &|panel| panel.underway().is_none() && panel.said() == Some((true, "合并完成".to_string())));

        // A rebase onto a branch that changed the same line: asked about
        // first, then stopped on the file like a merge.
        let here = git(&["rev-parse", "--abbrev-ref", "HEAD"]);
        git(&["checkout", "-q", "-b", "onto"]);
        std::fs::write(repo.join("main.rs"), "fn main() { onto(); }\n").unwrap();
        git(&["commit", "-q", "-am", "onto side"]);
        git(&["checkout", "-q", &here]);
        std::fs::write(repo.join("main.rs"), "fn main() { topic(); }\n").unwrap();
        git(&["commit", "-q", "-am", "topic side"]);
        let before = git(&["rev-parse", "HEAD"]);
        panel.update(cx, |panel, cx| panel.refresh(cx));
        settle(cx, "the new branch", &|panel| panel.branches().contains(&"onto".to_string()));
        panel.update(cx, |panel, cx| panel.ask_to_rebase("onto".into(), cx));
        assert_eq!(panel.update(cx, |panel, _| panel.asks_to_rebase_onto().map(str::to_string)).as_deref(), Some("onto"));
        cx.run_until_parked();
        assert_eq!(git(&["rev-parse", "HEAD"]), before, "asking rebases nothing");
        click(cx, "rebase-confirm".into());
        settle(cx, "the rebase to stop on the file", &|panel| panel.conflicts() == ["main.rs"] && panel.underway() == Some(Underway::Rebase));
        // Marked as settled while git's marks are still in it: refused.
        click(cx, ("conflict-resolved", 0usize).into());
        settle(cx, "the refusal", &|panel| panel.said() == Some((false, "文件中仍有未解决的冲突标记".to_string())));
        assert_eq!(panel.update(cx, |panel, _| panel.conflicts().to_vec()), ["main.rs"]);
        // Put right by hand, it is taken as it stands; the rebase goes on to its end.
        std::fs::write(repo.join("main.rs"), "fn main() { onto(); topic(); }\n").unwrap();
        click(cx, ("conflict-resolved", 0usize).into());
        settle(cx, "the file put right by hand", &|panel| panel.conflicts().is_empty() && panel.said() == Some((true, "文件已解决".to_string())));
        click(cx, "merge-finish".into());
        settle(cx, "the rebase to be done", &|panel| panel.underway().is_none() && panel.said() == Some((true, "变基完成".to_string())));
        assert_eq!(std::fs::read_to_string(repo.join("main.rs")).unwrap(), "fn main() { onto(); topic(); }\n");
        assert_eq!(git(&["log", "--format=%s", "-2"]), "topic side\nonto side", "the branch's own commit is on top of the other's");

        // One that is given up leaves the branch where it was.
        git(&["checkout", "-q", "-b", "other-side", "HEAD~1"]);
        std::fs::write(repo.join("main.rs"), "fn main() { other(); }\n").unwrap();
        git(&["commit", "-q", "-am", "other side"]);
        let before = git(&["rev-parse", "HEAD"]);
        panel.update(cx, |panel, cx| panel.refresh(cx));
        settle(cx, "the branch checked out", &|panel| panel.branch() == Some("other-side"));
        panel.update(cx, |panel, cx| {
            panel.ask_to_rebase(here.clone(), cx);
            panel.rebase(cx);
        });
        settle(cx, "the second rebase to stop", &|panel| panel.underway() == Some(Underway::Rebase));
        click(cx, "merge-abort".into());
        settle(cx, "the rebase to be given up", &|panel| panel.underway().is_none() && panel.said() == Some((true, "变基已中止".to_string())));
        assert_eq!(git(&["rev-parse", "HEAD"]), before);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// Branches and the remote from the changes panel, against real
    /// repositories on disk: a bare one standing in for the remote, the
    /// folder's clone of it, and a second clone that pushes behind its back.
    #[gpui_kit::test]
    fn branches_are_switched_and_the_remote_fetched_pulled_and_pushed_from_the_changes_panel(cx: &mut TestAppContext) {
        use crate::changes::ChangesView;
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");

        let (remote, repo, other) = (dir.path().join("remote.git"), dir.path().join("repo"), dir.path().join("other"));
        let git = |at: &Path, args: &[&str]| -> String {
            let done = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
                .args(args)
                .current_dir(at)
                .output()
                .expect("git runs");
            assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
            String::from_utf8_lossy(&done.stdout).trim().to_string()
        };
        git(dir.path(), &["init", "-q", "--bare", "remote.git"]);
        git(dir.path(), &["clone", "-q", remote.to_str().unwrap(), "repo"]);
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid"), ("commit.gpgsign", "false")] {
            git(&repo, &["config", key, value]);
        }
        std::fs::write(repo.join("a.txt"), "一\n").unwrap();
        git(&repo, &["checkout", "-q", "-B", "main"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        git(&repo, &["push", "-q", "-u", "origin", "main"]);
        git(dir.path(), &["clone", "-q", "-b", "main", remote.to_str().unwrap(), "other"]);

        let id = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, repo.to_str().unwrap()).await.unwrap().id;
            conversation_service::create(conn, folder, AgentType::ClaudeCode, Some("仓库".into()), None).await.unwrap().id
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 1);
        shell.update(cx, |shell, cx| shell.open_conversation(id, cx));
        until(cx, &shell, "the tab", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));
        shell.update(cx, |shell, cx| shell.toggle_changes(cx));
        until(cx, &shell, "the panel", |shell| shell.changes.is_some());
        let panel = shell.update(cx, |shell, _| shell.changes.clone()).expect("the panel");
        let settle = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&ChangesView) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !panel.update(cx, |panel, _| done(panel)) {
                let said = panel.update(cx, |panel, _| (panel.branch().map(str::to_string), panel.said(), panel.remote_busy()));
                assert!(Instant::now() < deadline, "waiting for {what}; the panel has {said:?}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let click = |cx: &mut TestAppContext, id: &'static str| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
        };
        // The words the panel would use, in whatever language this runs in.
        let words = |cx: &mut TestAppContext, key: &str, count: usize| shell.update(cx, |shell, _| shell.catalog.tf(key, &[("count", count.into())]));

        settle(cx, "the branch", &|panel| panel.branch() == Some("main"));
        assert_eq!(panel.update(cx, |panel, _| panel.branches().to_vec()), ["main"]);

        // A new branch from what is checked out, named in the panel's box; and back.
        panel.update(cx, |panel, cx| panel.name_branch(true, cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("branch-name", cx);
            window.input("feature/新功能", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx, "the new branch", &|panel| panel.branch() == Some("feature/新功能"));
        assert_eq!(panel.update(cx, |panel, _| panel.branches().len()), 2);
        assert_eq!(git(&repo, &["branch", "--show-current"]), "feature/新功能");
        panel.update(cx, |panel, cx| panel.checkout("main".into(), cx));
        settle(cx, "main again", &|panel| panel.branch() == Some("main"));
        // One that is not there: git's own words, and nothing changes.
        panel.update(cx, |panel, cx| panel.checkout("no-such-branch".into(), cx));
        settle(cx, "the refusal", &|panel| panel.said().is_some_and(|(fine, _)| !fine));
        assert_eq!(panel.update(cx, |panel, _| panel.branch().map(str::to_string)).as_deref(), Some("main"));

        // A commit made here goes to the remote, and a second push has nothing to take.
        std::fs::write(repo.join("b.txt"), "二\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "second"]);
        click(cx, "git-push");
        let pushed = words(cx, "Folder.branchDropdown.toasts.pushedCommits", 1);
        settle(cx, "the push", &|panel| panel.remote_busy().is_none() && panel.said() == Some((true, pushed.clone())));
        assert_eq!(git(&remote, &["log", "--format=%s", "-1", "main"]), "second");
        click(cx, "git-push");
        let nothing = words(cx, "Folder.branchDropdown.toasts.noCommitsToPush", 0);
        settle(cx, "the second push", &|panel| panel.remote_busy().is_none() && panel.said() == Some((true, nothing.clone())));

        // Someone else pushes; pulling brings their file here.
        for (key, value) in [("user.name", "o"), ("user.email", "o@example.invalid"), ("commit.gpgsign", "false")] {
            git(&other, &["config", key, value]);
        }
        git(&other, &["pull", "-q"]);
        std::fs::write(other.join("c.txt"), "三\n").unwrap();
        git(&other, &["add", "."]);
        git(&other, &["commit", "-q", "-m", "third"]);
        git(&other, &["push", "-q"]);
        click(cx, "git-fetch");
        settle(cx, "the fetch", &|panel| panel.remote_busy().is_none());
        assert_eq!(panel.update(cx, |panel, _| panel.said().filter(|(fine, _)| !fine)), None);
        assert!(!repo.join("c.txt").exists(), "fetching changes no file");
        click(cx, "git-pull");
        let updated = words(cx, "Folder.branchDropdown.toasts.updatedFiles", 1);
        settle(cx, "the pull", &|panel| panel.remote_busy().is_none() && panel.said() == Some((true, updated.clone())));
        assert_eq!(std::fs::read_to_string(repo.join("c.txt")).unwrap(), "三\n");

        // A branch the remote has never seen is set up there by its first push.
        panel.update(cx, |panel, cx| panel.checkout("feature/新功能".into(), cx));
        settle(cx, "the feature branch", &|panel| panel.branch() == Some("feature/新功能"));
        click(cx, "git-push");
        settle(cx, "its first push", &|panel| panel.remote_busy().is_none() && panel.said().is_some());
        assert!(panel.update(cx, |panel, _| panel.said()).is_some_and(|(fine, _)| fine));
        assert!(git(&remote, &["branch", "--list", "feature/新功能"]).contains("feature/新功能"));

        // The remotes, managed under the branch bar. The one it was cloned
        // from is listed; another is added through the boxes, pointed
        // elsewhere by naming it again, and taken out by its button.
        panel.update(cx, |panel, cx| panel.manage_remotes(true, cx));
        settle(cx, "the remotes", &|panel| panel.remotes().is_some_and(|remotes| remotes.len() == 1));
        assert_eq!(panel.update(cx, |panel, _| panel.remotes().unwrap().to_vec()), [("origin".to_string(), remote.to_str().unwrap().to_string())]);
        let point = |cx: &mut TestAppContext, name: &str, url: &str| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click("remote-name", cx);
                window.input(name, cx);
                window.click("remote-url", cx);
                window.input(url, cx);
                window.press("enter", cx);
            })
            .unwrap();
        };
        let with_a_password = "https://someone:not-a-real-one@git.example.invalid/x/y.git";
        point(cx, "backup", with_a_password);
        settle(cx, "the second remote", &|panel| panel.remotes().is_some_and(|remotes| remotes.len() == 2));
        assert_eq!(git(&repo, &["remote", "get-url", "backup"]), with_a_password, "stored as typed; only the showing leaves the password out");
        point(cx, "backup", other.to_str().unwrap());
        settle(cx, "the new address", &|panel| panel.remotes().is_some_and(|remotes| remotes.iter().any(|(name, url)| name == "backup" && url == other.to_str().unwrap())));
        assert_eq!(git(&repo, &["remote"]).lines().count(), 2, "pointed elsewhere, not added twice");
        // A name git does not take: its own words, and nothing added.
        point(cx, "not a name", "x");
        settle(cx, "git's refusal", &|panel| panel.said().is_some_and(|(fine, _)| !fine));
        assert_eq!(git(&repo, &["remote"]).lines().count(), 2);
        let at = panel.update(cx, |panel, _| panel.remotes().unwrap().iter().position(|(name, _)| name == "backup")).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("remote-remove", at), cx);
        })
        .unwrap();
        settle(cx, "the remote to go", &|panel| panel.remotes().is_some_and(|remotes| remotes.len() == 1));
        assert_eq!(git(&repo, &["remote"]), "origin");
        click(cx, "remotes-close");
        assert!(panel.update(cx, |panel, _| panel.remotes().is_none()));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The files panel against a real directory: one directory opened at a
    /// time, a text file and a picture shown, what is not text refused,
    /// what changed on disk picked up, and the panel following the
    /// conversation in front.
    #[gpui_kit::test]
    fn the_files_panel_shows_the_front_folder_and_what_is_in_a_file(cx: &mut TestAppContext) {
        use crate::files::{FilesView, Preview};
        use base64::Engine as _;
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");

        let (project, other) = (dir.path().join("项目"), dir.path().join("other"));
        std::fs::create_dir_all(project.join("src/内部")).unwrap();
        std::fs::create_dir_all(project.join(".git")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(project.join("README.md"), "# 说明\n\n第三行\n").unwrap();
        std::fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(project.join("src/内部/笔记.txt"), "一\n二\n").unwrap();
        std::fs::write(project.join("blob.bin"), [0u8, 159, 146, 150, 0, 1, 2]).unwrap();
        std::fs::write(project.join("min.js"), format!("{}\n// end\n", "var a=1;".repeat(1000))).unwrap();
        let pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        std::fs::write(project.join("图.png"), base64::engine::general_purpose::STANDARD.decode(pixel).unwrap()).unwrap();
        std::fs::write(other.join("only.txt"), "别处\n").unwrap();

        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let mut ids = Vec::new();
            for (path, title) in [(&project, "项目里"), (&other, "别处")] {
                let folder = folder_service::add_folder(conn, path.to_str().unwrap()).await.unwrap().id;
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 2);
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        until(cx, &shell, "the tab", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));

        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("files-toggle", cx);
        })
        .unwrap();
        until(cx, &shell, "the panel", |shell| shell.files.is_some());
        let panel = shell.update(cx, |shell, _| shell.files_panel()).expect("the panel");
        let settle = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&FilesView) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !panel.update(cx, |panel, _| done(panel)) {
                let seen = panel.update(cx, |panel, _| panel.rows().iter().map(|row| row.path.clone()).collect::<Vec<_>>());
                assert!(Instant::now() < deadline, "waiting for {what}; the panel lists {seen:?}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let paths = |cx: &mut TestAppContext| panel.update(cx, |panel, _| panel.rows().iter().map(|row| row.path.clone()).collect::<Vec<_>>());
        // A line is clicked once it has been drawn: the list draws what
        // fits, and what fits is known a frame after the list changes.
        let click = |cx: &mut TestAppContext, path: &str| {
            let id = gpui_kit::SharedString::from(format!("file-{path}"));
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let drawn = cx
                    .update_window(window, |_, window, cx| {
                        window.render_frame(cx);
                        window.try_find(id.clone()).is_some()
                    })
                    .unwrap();
                if drawn {
                    break;
                }
                let listed = panel.update(cx, |panel, _| panel.rows().iter().map(|row| row.path.clone()).collect::<Vec<_>>());
                assert!(Instant::now() < deadline, "the line for {path} was never drawn; the panel lists {listed:?}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
            cx.update_window(window, |_, window, cx| window.click(id, cx)).unwrap();
        };

        // The folder itself: its directory first, no `.git`, nothing of what is under `src` yet.
        settle(cx, "the folder", &|panel| !panel.rows().is_empty());
        assert_eq!(panel.update(cx, |panel, _| panel.root().map(str::to_string)), project.to_str().map(str::to_string));
        assert_eq!(paths(cx), ["src", "blob.bin", "min.js", "README.md", "图.png"]);

        // Opened by clicking, one level at a time.
        click(cx, "src");
        settle(cx, "what is in src", &|panel| panel.rows().len() == 7);
        assert_eq!(paths(cx), ["src", "src/内部", "src/main.rs", "blob.bin", "min.js", "README.md", "图.png"]);
        click(cx, "src/内部");
        settle(cx, "what is under it", &|panel| panel.rows().len() == 8);
        assert_eq!(paths(cx)[2], "src/内部/笔记.txt");
        assert_eq!(panel.update(cx, |panel, _| panel.rows()[2].depth), 2);

        // A text file in the editor, as its language; then another; a
        // file with a line too long for the editor as plain lines; a
        // picture; and what is none of these.
        let shown = |cx: &mut TestAppContext| panel.update(cx, |panel, cx| panel.shown_text(cx));
        click(cx, "README.md");
        settle(cx, "the text", &|panel| matches!(panel.preview(), Preview::Code("markdown")));
        assert_eq!(shown(cx).as_deref(), Some("# 说明\n\n第三行\n"));
        assert_eq!(panel.update(cx, |panel, _| panel.selected().map(str::to_string)).as_deref(), Some("README.md"));
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        click(cx, "src/内部/笔记.txt");
        settle(cx, "the nested file", &|panel| panel.selected() == Some("src/内部/笔记.txt") && matches!(panel.preview(), Preview::Code("text")));
        assert_eq!(shown(cx).as_deref(), Some("一\n二\n"));
        click(cx, "min.js");
        settle(cx, "the long line", &|panel| matches!(panel.preview(), Preview::Plain(_)));
        let plain = shown(cx).unwrap();
        assert!(plain.starts_with("var a=1;") && plain.ends_with("…\n// end"), "cut at the limit, the next line whole");
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
        click(cx, "图.png");
        settle(cx, "the picture", &|panel| matches!(panel.preview(), Preview::Image(_)));
        click(cx, "blob.bin");
        settle(cx, "the refusal", &|panel| matches!(panel.preview(), Preview::Binary));
        // A file that is asked for and is no longer there: the core says
        // why. (Asked for by its path, the way a link to it asks, not by
        // clicking its line: the folder is watched, and the line goes by
        // itself a moment after the file does.)
        std::fs::remove_file(project.join("blob.bin")).unwrap();
        click(cx, "README.md");
        settle(cx, "the text again", &|panel| matches!(panel.preview(), Preview::Code(_)));
        panel.update(cx, |panel, cx| panel.open("blob.bin", cx));
        settle(cx, "the reason", &|panel| matches!(panel.preview(), Preview::Unavailable(_)));
        settle(cx, "its line to go, unasked", &|panel| panel.rows().iter().all(|row| row.path != "blob.bin"));
        // And back with the file, the same way.
        std::fs::write(project.join("blob.bin"), [0u8, 1, 2]).unwrap();
        settle(cx, "its line to be back, unasked", &|panel| panel.rows().iter().any(|row| row.path == "blob.bin"));
        // Drawn with each of them on screen.
        cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();

        // The path of a line, for pasting to an agent: under the folder, or whole.
        let clipboard = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|item| item.text());
        panel.update(cx, |panel, cx| panel.copy_path("src/main.rs", false, cx));
        assert_eq!(clipboard(cx).as_deref(), Some("src/main.rs"));
        panel.update(cx, |panel, cx| panel.copy_path("src/内部/笔记.txt", true, cx));
        assert_eq!(clipboard(cx), project.join("src/内部/笔记.txt").to_str().map(str::to_string));

        // A file was written and a directory removed: looking again shows the disk as it is now.
        std::fs::write(project.join("src/new.rs"), "// 新的\n").unwrap();
        std::fs::remove_dir_all(project.join("src/内部")).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("files-refresh", cx);
        })
        .unwrap();
        settle(cx, "the disk as it is now", &|panel| panel.rows().iter().any(|row| row.path == "src/new.rs"));
        settle(cx, "the directory to go", &|panel| panel.rows().iter().all(|row| !row.path.starts_with("src/内部")));
        assert_eq!(paths(cx), ["src", "src/main.rs", "src/new.rs", "blob.bin", "min.js", "README.md", "图.png"]);

        // The changes panel takes its place and gives it back as it was.
        shell.update(cx, |shell, cx| shell.toggle_changes(cx));
        assert!(shell.update(cx, |shell, _| shell.files_panel()).is_none());
        shell.update(cx, |shell, cx| shell.toggle_files(cx));
        assert!(shell.update(cx, |shell, _| shell.files_panel()).is_some());
        settle(cx, "the same tree", &|panel| panel.rows().len() == 7);
        assert_eq!(panel.update(cx, |panel, _| panel.selected().map(str::to_string)).as_deref(), Some("blob.bin"));

        // A file in the editor is changed and saved: typed into, and
        // Ctrl+S with the keyboard in the editor.
        panel.update(cx, |panel, cx| panel.open("src/new.rs", cx));
        settle(cx, "the new file in the editor", &|panel| matches!(panel.preview(), Preview::Code("rust")));
        assert!(!panel.update(cx, |panel, _| panel.is_editing()));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("files-edit", cx);
        })
        .unwrap();
        settle(cx, "the file to be editable", &|panel| panel.is_editing());
        assert!(!panel.update(cx, |panel, cx| panel.is_dirty(cx)));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("file-editor", cx);
            window.press("ctrl-end", cx);
            window.input("fn added() {}\n", cx);
        })
        .unwrap();
        assert!(panel.update(cx, |panel, cx| panel.is_dirty(cx)));
        assert_eq!(std::fs::read_to_string(project.join("src/new.rs")).unwrap(), "// 新的\n", "nothing is written until asked");
        // With changes not saved another file does not take the editor, nor another folder the panel.
        panel.update(cx, |panel, cx| panel.open("README.md", cx));
        assert_eq!(panel.update(cx, |panel, _| (panel.selected().map(str::to_string), panel.said().map(|said| said.to_string()))), (Some("src/new.rs".into()), Some("有未保存的修改".into())));
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        cx.run_until_parked();
        assert_eq!(panel.update(cx, |panel, _| panel.root().map(str::to_string)).as_deref(), project.to_str());
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("file-editor", cx);
            window.press("ctrl-s", cx);
        })
        .unwrap();
        settle(cx, "the save", &|panel| panel.said().as_deref() == Some("保存成功"));
        assert_eq!(std::fs::read_to_string(project.join("src/new.rs")).unwrap(), "// 新的\nfn added() {}\n");
        assert!(!panel.update(cx, |panel, cx| panel.is_dirty(cx)));

        // Something else writes the file; the next save does not go over
        // it unasked, and loading again shows what is there.
        std::fs::write(project.join("src/new.rs"), "// 别人改的\n").unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("file-editor", cx);
            window.input("// 我的\n", cx);
            window.render_frame(cx);
            window.click("files-save", cx);
        })
        .unwrap();
        settle(cx, "the conflict", &|panel| panel.is_in_conflict());
        assert_eq!(std::fs::read_to_string(project.join("src/new.rs")).unwrap(), "// 别人改的\n");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("files-reload", cx);
        })
        .unwrap();
        settle(cx, "the file as it is on disk", &|panel| !panel.is_editing() && matches!(panel.preview(), Preview::Code("rust")));
        assert_eq!(panel.update(cx, |panel, cx| panel.shown_text(cx)).as_deref(), Some("// 别人改的\n"));
        // Edited again and written over what is there, when that is what is asked.
        panel.update(cx, |panel, cx| panel.begin_edit(cx));
        settle(cx, "editing again", &|panel| panel.is_editing());
        std::fs::write(project.join("src/new.rs"), "// 又被改了\n").unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("file-editor", cx);
            window.press("ctrl-end", cx);
            window.input("// 以我为准\n", cx);
            window.press("ctrl-s", cx);
        })
        .unwrap();
        settle(cx, "the second conflict", &|panel| panel.is_in_conflict());
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("files-overwrite", cx);
        })
        .unwrap();
        settle(cx, "the overwrite", &|panel| !panel.is_in_conflict() && panel.said().as_deref() == Some("保存成功"));
        assert_eq!(std::fs::read_to_string(project.join("src/new.rs")).unwrap(), "// 别人改的\n// 以我为准\n");
        panel.update(cx, |panel, cx| panel.discard(cx));
        settle(cx, "looking only again", &|panel| !panel.is_editing());
        panel.update(cx, |panel, cx| panel.open("blob.bin", cx));
        settle(cx, "the file it was on", &|panel| matches!(panel.preview(), Preview::Binary));

        // A Markdown file can be read as what it says, and as its source again.
        panel.update(cx, |panel, cx| panel.open("README.md", cx));
        settle(cx, "the Markdown file", &|panel| matches!(panel.preview(), Preview::Code("markdown")));
        assert!(!panel.update(cx, |panel, _| panel.is_rendered()));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("files-render", cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert!(panel.update(cx, |panel, _| panel.is_rendered()));
        // A file that is not Markdown is shown as it is, whatever was chosen for the last.
        panel.update(cx, |panel, cx| panel.open("src/main.rs", cx));
        settle(cx, "a source file", &|panel| matches!(panel.preview(), Preview::Code("rust")));
        assert!(!panel.update(cx, |panel, _| panel.is_rendered()));
        panel.update(cx, |panel, cx| panel.toggle_rendered(cx));

        // Made, renamed and deleted from the panel. A new file goes into
        // the directory its line's menu was opened on, and is shown.
        use crate::files::NameFor;
        cx.update_window(window, |_, window, cx| {
            panel.update(cx, |panel, cx| panel.begin_naming(NameFor::New { parent: "src".into(), dir: false }, window, cx));
            window.render_frame(cx);
            window.input("made.rs", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx, "the new file", &|panel| panel.rows().iter().any(|row| row.path == "src/made.rs") && panel.selected() == Some("src/made.rs"));
        assert_eq!(std::fs::read_to_string(project.join("src/made.rs")).unwrap(), "");
        assert_eq!(panel.update(cx, |panel, _| panel.naming()), None);
        // A directory at the top of the folder, from the header's button.
        cx.update_window(window, |_, window, cx| {
            panel.update(cx, |panel, cx| panel.begin_naming(NameFor::New { parent: String::new(), dir: true }, window, cx));
            window.render_frame(cx);
            window.input("文档", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx, "the new directory", &|panel| panel.rows().iter().any(|row| row.path == "文档" && row.dir));
        assert!(project.join("文档").is_dir());
        // A name that is taken is refused, in the core's words.
        cx.update_window(window, |_, window, cx| {
            panel.update(cx, |panel, cx| panel.begin_naming(NameFor::New { parent: "src".into(), dir: false }, window, cx));
            window.render_frame(cx);
            window.input("main.rs", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx, "the refusal", &|panel| panel.said().is_some_and(|said| said.starts_with("创建失败")));
        // Renamed: the box holds the name it has; what is shown goes by the new one.
        cx.update_window(window, |_, window, cx| {
            panel.update(cx, |panel, cx| panel.begin_naming(NameFor::Rename { path: "src/made.rs".into(), dir: false }, window, cx));
            window.render_frame(cx);
            window.press("ctrl-a", cx);
            window.input("renamed.rs", cx);
            window.press("enter", cx);
        })
        .unwrap();
        settle(cx, "the new name", &|panel| panel.rows().iter().any(|row| row.path == "src/renamed.rs") && panel.selected() == Some("src/renamed.rs"));
        assert!(project.join("src/renamed.rs").is_file() && !project.join("src/made.rs").exists());
        // Deleted, after its line has asked.
        panel.update(cx, |panel, cx| panel.ask_delete("src/renamed.rs", cx));
        assert!(project.join("src/renamed.rs").is_file(), "asking deletes nothing");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("file-delete-confirm", cx);
        })
        .unwrap();
        settle(cx, "the deletion", &|panel| panel.rows().iter().all(|row| row.path != "src/renamed.rs") && panel.selected().is_none());
        assert!(!project.join("src/renamed.rs").exists());
        panel.update(cx, |panel, cx| panel.delete("文档".into(), cx));
        settle(cx, "the directory to go", &|panel| panel.rows().iter().all(|row| row.path != "文档"));
        panel.update(cx, |panel, cx| panel.open("blob.bin", cx));
        settle(cx, "the file it was on", &|panel| matches!(panel.preview(), Preview::Binary));

        // The other conversation works elsewhere: the panel follows, with nothing picked.
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        settle(cx, "the other folder", &|panel| panel.root() == other.to_str() && panel.rows().len() == 1);
        assert_eq!(paths(cx), ["only.txt"]);
        assert!(panel.update(cx, |panel, _| panel.selected().is_none() && matches!(panel.preview(), Preview::Nothing)));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The list's own actions, through the window: a conversation renamed
    /// in its row, pinned, found by searching, and deleted after being asked.
    #[gpui_kit::test]
    fn a_conversation_is_renamed_pinned_found_and_deleted_from_the_list(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, dir.path().to_str().unwrap()).await.unwrap().id;
            let mut ids = Vec::new();
            for title in ["甲", "乙"] {
                let row = conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None);
                ids.push(row.await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 2);
        let title_of = |shell: &Shell, id: i32| {
            shell.sidebar.conversations.iter().find(|row| row.id == id).and_then(|row| row.title.clone())
        };
        shell.update(cx, |shell, cx| shell.open_conversation(ids[0], cx));
        until(cx, &shell, "the tab", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));

        // Renamed in place: the row becomes a box holding the title.
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.begin_rename(ids[0], window, cx));
            window.render_frame(cx);
            window.press("ctrl-a", cx);
            window.input("重构登录", cx);
            window.press("enter", cx);
        })
        .unwrap();
        until(cx, &shell, "the new title", |shell| title_of(shell, ids[0]).as_deref() == Some("重构登录"));
        // Its tab is called the same.
        let tab_title = shell.update(cx, |shell, cx| shell.tab_labels(cx)[0].0.clone());
        assert_eq!(tab_title.as_ref(), "重构登录");

        // Pinned: it moves under the heading at the top.
        shell.update(cx, |shell, cx| shell.pin_conversation(ids[0], true, cx));
        until(cx, &shell, "the pin", |shell| shell.rows.first() == Some(&Row::Pinned));
        assert_eq!(shell.update(cx, |shell, _| shell.rows.len()), 4, "heading, the pinned one, the folder, the other");

        // Found by typing in the search box.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("sidebar-search", cx);
            window.input("乙", cx);
        })
        .unwrap();
        until(cx, &shell, "the search", |shell| shell.rows.len() == 2);
        assert!(matches!(shell.update(cx, |shell, _| shell.rows.clone()).as_slice(), [Row::Folder { conversations: 1, .. }, Row::Conversation(_)]));
        cx.update_window(window, |_, window, cx| {
            window.press("ctrl-a", cx);
            window.press("backspace", cx);
        })
        .unwrap();
        until(cx, &shell, "the whole list again", |shell| shell.rows.len() == 4);

        // Deleted, after the row has asked: its tab closes with it.
        shell.update(cx, |shell, cx| shell.ask_delete(ids[0], cx));
        assert_eq!(shell.update(cx, |shell, _| shell.sidebar.conversations.len()), 2, "asking deletes nothing");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(gpui_kit::SharedString::from(format!("delete-confirm-{}", ids[0])), cx);
        })
        .unwrap();
        until(cx, &shell, "the deletion", |shell| shell.sidebar.conversations.len() == 1);
        assert!(shell.update(cx, |shell, _| shell.tabs.is_empty()));
        assert_eq!(shell.update(cx, |shell, _| title_of(shell, ids[1])).as_deref(), Some("乙"));

        // Tagged: a tag made from the row and given to the conversation; the
        // list narrowed to what has it; taken off again; and deleted.
        let third = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = conversation_service::get_by_id(conn, ids[1]).await.unwrap().folder_id;
            conversation_service::create(conn, folder, AgentType::ClaudeCode, Some("丙".into()), None).await.unwrap().id
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the third", |shell| shell.sidebar.conversations.len() == 2);
        assert!(shell.update(cx, |shell, _| shell.tags().is_empty()));
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.begin_tag(ids[1], window, cx));
            window.render_frame(cx);
            window.input("待办", cx);
            window.press("enter", cx);
        })
        .unwrap();
        let tags_of = |shell: &Shell, id: i32| shell.sidebar.conversations.iter().find(|row| row.id == id).map(|row| row.tag_ids.clone()).unwrap_or_default();
        until(cx, &shell, "the tag", |shell| shell.tags().len() == 1 && tags_of(shell, ids[1]).len() == 1);
        let tag = shell.update(cx, |shell, _| shell.tags()[0].clone());
        assert_eq!(tag.1, "待办");
        assert!(shell.update(cx, |shell, _| tags_of(shell, third).is_empty()));
        // Its chip narrows the list to what has it; pressed again, everything is listed.
        let listed = |shell: &Shell| {
            shell.rows.iter().filter_map(|row| match row { Row::Conversation(at) => Some(shell.sidebar.conversations[*at].id), _ => None }).collect::<Vec<_>>()
        };
        assert_eq!(shell.update(cx, |shell, _| listed(shell).len()), 2);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("tag", 0usize), cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| (shell.tag_filter(), listed(shell))), (Some(tag.0), vec![ids[1]]));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("tag", 0usize), cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| (shell.tag_filter(), listed(shell).len())), (None, 2));
        // The same name again gives the tag that has it, and makes no second one.
        shell.update(cx, |shell, cx| shell.create_tag(third, "待办".into(), cx));
        until(cx, &shell, "the third to have it", |shell| tags_of(shell, third) == [tag.0]);
        assert_eq!(shell.update(cx, |shell, _| shell.tags().len()), 1);
        shell.update(cx, |shell, cx| shell.set_tag(third, tag.0, false, cx));
        until(cx, &shell, "the third to lose it", |shell| tags_of(shell, third).is_empty());
        // Deleted while the list is narrowed to it: the list is whole again, and no conversation has it.
        shell.update(cx, |shell, cx| {
            shell.filter_by_tag(Some(tag.0), cx);
            shell.delete_tag(tag.0, cx);
        });
        until(cx, &shell, "the tag to go", |shell| shell.tags().is_empty() && tags_of(shell, ids[1]).is_empty());
        assert_eq!(shell.update(cx, |shell, _| (shell.tag_filter(), listed(shell).len())), (None, 2));
        runtime.block_on(core.delete_conversation(third)).unwrap();
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the third to go", |shell| shell.sidebar.conversations.len() == 1);

        // Marked as done, and not after all.
        let status_of = |shell: &Shell, id: i32| shell.sidebar.conversations.iter().find(|row| row.id == id).map(|row| row.status.to_string());
        shell.update(cx, |shell, cx| shell.set_conversation_done(ids[1], true, cx));
        until(cx, &shell, "the mark", |shell| status_of(shell, ids[1]).as_deref() == Some("completed"));
        shell.update(cx, |shell, cx| shell.set_conversation_done(ids[1], false, cx));
        until(cx, &shell, "the mark to go", |shell| status_of(shell, ids[1]).as_deref() == Some("pending_review"));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The palette, through the keyboard: it comes up on its key, what is
    /// typed narrows what it offers, Enter does the line that is left, and
    /// Escape puts it away.
    #[gpui_kit::test]
    fn the_palette_finds_a_conversation_a_file_and_an_action(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let work = dir.path().join("work");
        std::fs::create_dir_all(work.join("src")).unwrap();
        std::fs::write(work.join("src/palette_target.rs"), "fn found() {}\n").unwrap();
        std::fs::write(work.join("README.md"), "# 说明\n").unwrap();
        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, work.to_str().unwrap()).await.unwrap().id;
            let mut ids = Vec::new();
            for title in ["重构登录", "修复支付"] {
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 2);
        // What is typed narrows the list when it is next drawn: the keys
        // come a frame later, as they do from a hand.
        let press = |cx: &mut TestAppContext, keys: &[&str], typed: &str| {
            if !typed.is_empty() {
                cx.update_window(window, |_, window, cx| {
                    window.render_frame(cx);
                    window.input(typed, cx);
                })
                .unwrap();
                cx.run_until_parked();
            }
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                for key in keys {
                    window.press(key, cx);
                }
            })
            .unwrap();
            cx.run_until_parked();
        };

        // Up on its key; what it offers says which keys do the same.
        assert!(!shell.update(cx, |shell, _| shell.palette_is_up()));
        press(cx, &["ctrl-p"], "");
        until(cx, &shell, "the palette", |shell| shell.palette_is_up());
        let sections = shell.update(cx, |shell, _| shell.palette_sections());
        let said = |section: usize| sections[section].1.iter().map(|line| line.label.to_string()).collect::<Vec<_>>();
        assert!(said(0).starts_with(&["新建会话".to_string(), "打开文件夹".to_string(), "设置".to_string()]), "{:?}", said(0));
        assert!(sections[0].1[0].key.is_some() && sections[0].1[0].go == super::Go::Key);
        assert_eq!(sections[1].1.iter().map(|line| line.go.clone()).collect::<Vec<_>>().len(), 2);
        assert_eq!(said(2), ["新建会话 · work"]);

        // Typed, a conversation's title leaves that conversation; Enter opens it.
        press(cx, &["enter"], "支付");
        until(cx, &shell, "the conversation's tab", |shell| shell.selected() == Some(ids[1]));
        assert!(!shell.update(cx, |shell, _| shell.palette_is_up()), "choosing puts it away");

        // A file of the folder in front, by part of its name: the files panel shows it.
        press(cx, &["ctrl-p"], "");
        until(cx, &shell, "the folder's files", |shell| shell.palette_is_up() && shell.palette_files.len() == 2);
        press(cx, &["enter"], "palette_tar");
        until(cx, &shell, "the files panel", |shell| shell.side_panel() == Some(Side::Files) && shell.files.is_some());
        let panel = shell.update(cx, |shell, _| shell.files_panel()).expect("the panel");
        let deadline = Instant::now() + Duration::from_secs(10);
        while panel.update(cx, |panel, _| panel.selected().map(str::to_string)).as_deref() != Some("src/palette_target.rs") {
            assert!(Instant::now() < deadline, "the file was never shown");
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }

        // An action by its name: the settings page; and Escape puts the palette away unused.
        press(cx, &["ctrl-shift-p"], "");
        until(cx, &shell, "the palette again", |shell| shell.palette_is_up());
        press(cx, &["enter"], "设置");
        until(cx, &shell, "the settings page", |shell| shell.page == Page::Settings && !shell.palette_is_up());
        // The page's parts are chosen down its left side.
        assert_eq!(shell.update(cx, |shell, _| shell.settings_section()), super::Section::General);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("settings-nav-shortcuts", cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| shell.settings_section()), super::Section::Shortcuts);
        press(cx, &["ctrl-p"], "");
        until(cx, &shell, "the palette once more", |shell| shell.palette_is_up());
        press(cx, &["escape"], "");
        until(cx, &shell, "it to go", |shell| !shell.palette_is_up());
        assert!(shell.update(cx, |shell, _| shell.page == Page::Settings), "nothing was done");
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// Quick messages: made, changed and deleted on the settings page, and
    /// put into a conversation's composer.
    #[gpui_kit::test]
    fn a_quick_message_is_kept_changed_used_and_deleted(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let id = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, dir.path().to_str().unwrap()).await.unwrap().id;
            conversation_service::create(conn, folder, AgentType::ClaudeCode, Some("甲".into()), None).await.unwrap().id
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 1);

        shell.update(cx, |shell, cx| shell.show_settings(super::Section::QuickMessages, cx));
        until(cx, &shell, "the part of the page", |shell| shell.quick_view.is_some());
        let view = shell.update(cx, |shell, _| shell.quick_view()).unwrap();
        let settle = |cx: &mut TestAppContext, what: &str, done: &dyn Fn(&crate::quick::QuickView) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !view.update(cx, |view, _| done(view)) {
                assert!(Instant::now() < deadline, "waiting for {what}");
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        settle(cx, "the list", &|view| view.is_loaded());
        assert!(view.update(cx, |view, _| view.items().is_empty()));

        // A new one: typed into the boxes and saved.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("quick-new", cx);
            window.render_frame(cx);
            window.click("quick-title", cx);
            window.input("跑测试", cx);
            window.click("quick-content", cx);
            window.input("跑一遍测试，把失败的列出来。", cx);
            window.click("quick-save", cx);
        })
        .unwrap();
        settle(cx, "it to be kept", &|view| view.items().len() == 1 && view.selected().is_some());
        let kept = runtime.block_on(core.quick_messages()).unwrap();
        assert_eq!(kept.iter().map(|item| (item.title.as_str(), item.content.as_str())).collect::<Vec<_>>(), [("跑测试", "跑一遍测试，把失败的列出来。")]);
        // Changed: what is in the boxes is stored as the same one.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("quick-content", cx);
            window.press("ctrl-a", cx);
            window.input("只跑失败过的测试。", cx);
            window.click("quick-save", cx);
        })
        .unwrap();
        settle(cx, "the change", &|view| view.items().first().is_some_and(|item| item.content == "只跑失败过的测试。"));
        assert_eq!(view.update(cx, |view, _| view.items().len()), 1);

        // Every composer offers it: picked, it goes in after what was typed.
        shell.update(cx, |shell, cx| shell.open_conversation(id, cx));
        until(cx, &shell, "the tab", |shell| shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));
        let conversation = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.find("quick-messages");
            conversation.update(cx, |view, cx| {
                view.compose("先看这个".into(), window, cx);
                view.use_quick(0, window, cx);
            });
        })
        .unwrap();
        assert_eq!(conversation.update(cx, |view, cx| view.draft(cx)), "先看这个\n只跑失败过的测试。");

        // Deleted, after the button has asked: no composer offers it any more.
        shell.update(cx, |shell, cx| shell.show_settings(super::Section::QuickMessages, cx));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("quick", 0usize), cx);
            window.render_frame(cx);
            window.click("quick-delete", cx);
        })
        .unwrap();
        assert_eq!(runtime.block_on(core.quick_messages()).unwrap().len(), 1, "asking deletes nothing");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("quick-delete", cx);
        })
        .unwrap();
        settle(cx, "the deletion", &|view| view.items().is_empty());
        assert!(runtime.block_on(core.quick_messages()).unwrap().is_empty());
        assert!(cx.update(|cx| crate::quick::Kept::current(cx).is_empty()));
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    #[test]
    fn a_clone_is_named_after_the_last_part_of_the_address() {
        use super::repository_name;
        let named = |url: &str| repository_name(url);
        assert_eq!(named("https://github.com/user/repo.git").as_deref(), Some("repo"));
        assert_eq!(named("git@github.com:user/工具箱.git").as_deref(), Some("工具箱"));
        assert_eq!(named(" /srv/git/plain/ ").as_deref(), Some("plain"));
        assert_eq!(named("host:repo").as_deref(), Some("repo"));
        assert_eq!(named("https://example.com/"), Some("example.com".to_string()), "what is there is taken; git will say if it is no repository");
        assert_eq!(named(""), None);
        assert_eq!(named("/"), None);
        assert_eq!(named("../.."), None);
    }

    /// A repository cloned from the sidebar's form: the clone is made in the
    /// directory chosen, under the repository's name, and is one of the
    /// folders; an address that is no repository is refused in git's words.
    #[gpui_kit::test]
    fn a_repository_is_cloned_and_becomes_a_folder(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        // A repository to clone from, on this disk: nothing goes over a network.
        let (origin, into) = (dir.path().join("origin/样例.git"), dir.path().join("clones"));
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&into).unwrap();
        let git = |at: &Path, args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
                .args(args)
                .current_dir(at)
                .output()
                .expect("git runs");
            assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
        };
        git(&origin, &["init", "-q"]);
        std::fs::write(origin.join("README.md"), "# 样例\n").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-q", "-m", "first"]);

        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.toggle_clone(window, cx));
            window.render_frame(cx);
        })
        .unwrap();
        shell.update(cx, |shell, cx| shell.set_clone_parent(into.clone(), cx));
        assert_eq!(shell.update(cx, |shell, cx| shell.clone_target(cx)), Some((into.clone(), None)), "no address yet: nowhere to clone to");
        // An address that is no repository: said, and the form stays.
        cx.update_window(window, |_, window, cx| {
            window.click("clone-url", cx);
            window.input(dir.path().join("没有这个").to_str().unwrap(), cx);
            window.render_frame(cx);
            window.click("clone-go", cx);
        })
        .unwrap();
        until(cx, &shell, "the refusal", |shell| shell.cloning.as_ref().is_some_and(|cloning| !cloning.busy && cloning.failure.is_some()));
        assert!(shell.update(cx, |shell, _| shell.sidebar.folders.is_empty()));
        // The real one.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("clone-url", cx);
            window.press("ctrl-a", cx);
            window.input(origin.to_str().unwrap(), cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, cx| shell.clone_target(cx)), Some((into.clone(), Some(into.join("样例")))));
        cx.update_window(window, |_, window, cx| window.click("clone-go", cx)).unwrap();
        until(cx, &shell, "the clone", |shell| !shell.is_cloning() && shell.sidebar.folders.len() == 1);
        assert!(into.join("样例/.git").is_dir() && into.join("样例/README.md").is_file());
        assert_eq!(shell.update(cx, |shell, _| shell.sidebar.folders[0].path.clone()), into.join("样例").to_string_lossy());
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// Conversations that belong to no folder: started from the list, they
    /// stand together under a heading of their own, each in a directory
    /// the core made for it.
    #[gpui_kit::test]
    fn a_conversation_that_belongs_to_no_folder_stands_with_the_others_like_it(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &data, &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let folder = runtime.block_on(folder_service::add_folder(&core.state.db.conn, dir.path().to_str().unwrap())).unwrap().id;
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the folder", |shell| shell.sidebar.folders.len() == 1);
        assert_eq!(shell.update(cx, |shell, _| shell.rows.clone()), [Row::Folder { folder: 0, conversations: 0 }]);

        // Started: its tab comes to the front, and the list has a heading for it above the folders.
        shell.update(cx, |shell, cx| shell.new_chat(Some(AgentType::ClaudeCode), cx));
        until(cx, &shell, "the chat", |shell| shell.selected().is_some() && shell.rows.first() == Some(&Row::Chats));
        let first = shell.update(cx, |shell, _| shell.selected()).unwrap();
        let rows = shell.update(cx, |shell, _| shell.rows.clone());
        assert!(matches!(rows.as_slice(), [Row::Chats, Row::Conversation(_), Row::Folder { conversations: 0, .. }]), "{rows:?}");
        // It works in a directory of its own under the data directory, not in the folder.
        let works_in = shell.update(cx, |shell, _| shell.front_directory()).expect("its directory");
        assert!(Path::new(&works_in).starts_with(data.join("chat-sessions")) && Path::new(&works_in).is_dir(), "{works_in}");
        let tab_folder = shell.update(cx, |shell, _| shell.tabs.active_tab().map(|tab| tab.spec.folder_id)).unwrap();
        assert_ne!(tab_folder, folder);
        // Another, from the heading's own button: both under the one heading, the newer first.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("new-chat", cx);
        })
        .unwrap();
        until(cx, &shell, "the second chat", |shell| shell.selected().is_some_and(|id| id != first) && shell.rows.len() == 4);
        let second = shell.update(cx, |shell, _| shell.selected()).unwrap();
        let listed = shell.update(cx, |shell, _| {
            shell.rows.iter().filter_map(|row| match row { Row::Conversation(at) => Some(shell.sidebar.conversations[*at].id), _ => None }).collect::<Vec<_>>()
        });
        assert_eq!(listed, [second, first]);
        assert_eq!(shell.update(cx, |shell, _| shell.rows.iter().filter(|row| matches!(row, Row::Folder { .. })).count()), 1, "their hidden folders are no rows");
        // Deleted, the heading goes with the last of them.
        runtime.block_on(async {
            core.delete_conversation(first).await.unwrap();
            core.delete_conversation(second).await.unwrap();
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the chats to go", |shell| shell.rows == [Row::Folder { folder: shell.rows.iter().find_map(|row| match row { Row::Folder { folder, .. } => Some(*folder), _ => None }).unwrap_or(0), conversations: 0 }]);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// Side by side: every open conversation is on screen at once, also
    /// the ones that were never in front and so had no view yet; a click in
    /// one brings its tab to the front; and back to one at a time.
    #[gpui_kit::test]
    fn the_open_conversations_are_laid_side_by_side(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &data, &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let ids: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let folder = folder_service::add_folder(conn, work.to_str().unwrap()).await.unwrap().id;
            let mut ids = Vec::new();
            for title in ["甲", "乙", "丙"] {
                ids.push(conversation_service::create(conn, folder, AgentType::ClaudeCode, Some(title.into()), None).await.unwrap().id);
            }
            ids
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the list", |shell| shell.sidebar.conversations.len() == 3);
        // Three tabs, opened one after another: only the last was ever in front and has a view.
        shell.update(cx, |shell, cx| {
            for id in &ids {
                shell.open_conversation(*id, cx);
            }
        });
        until(cx, &shell, "the front tab's view", |shell| shell.tabs.len() == 3 && shell.tabs.active_tab().is_some_and(|tab| tab.content.is_some()));
        let with_views = |shell: &Shell| shell.tabs.tabs().iter().filter(|tab| tab.content.is_some()).count();
        assert_eq!(shell.update(cx, |shell, _| (with_views(shell), shell.is_tiled())), (1, false));
        let tiles = |cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                (0..3usize).filter(|index| window.try_find(("tile", *index)).is_some()).count()
            })
            .unwrap()
        };
        assert_eq!(tiles(cx), 0);

        shell.update(cx, |shell, cx| shell.set_tiled(true, cx));
        until(cx, &shell, "a view for each", |shell| with_views(shell) == 3);
        assert_eq!(tiles(cx), 3);
        // A click in the first brings its tab to the front.
        assert_eq!(shell.update(cx, |shell, _| shell.front_tab()), Some(2));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(("tile", 0usize), cx);
        })
        .unwrap();
        assert_eq!(shell.update(cx, |shell, _| shell.front_tab()), Some(0));
        // With one tab left there is nothing to lay beside it.
        shell.update(cx, |shell, cx| shell.close_tabs_but(Some(0), cx));
        assert_eq!(tiles(cx), 0);
        assert!(shell.update(cx, |shell, _| shell.is_tiled()), "still chosen, for when there are more again");
        shell.update(cx, |shell, cx| shell.open_conversation(ids[1], cx));
        until(cx, &shell, "the second again", |shell| with_views(shell) == 2);
        assert_eq!(tiles(cx), 2);
        // Back to one at a time.
        shell.update(cx, |shell, cx| shell.set_tiled(false, cx));
        assert_eq!(tiles(cx), 0);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The keys can be changed on the settings page: an action's button
    /// waits for a chord, the next one pressed is the action's (also when
    /// that chord did something else a moment ago, which it then stops
    /// doing here), a chord that does something else is refused by name,
    /// one that would only be typed is refused, Escape gives up, and an
    /// action can have its own chord back. What is chosen is stored.
    #[gpui_kit::test]
    fn an_action_is_given_another_chord_on_the_settings_page(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let press = |cx: &mut TestAppContext, chord: &str| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.press(chord, cx);
            })
            .unwrap();
            cx.run_until_parked();
        };
        let click = |cx: &mut TestAppContext, id: (&'static str, usize)| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
        };
        let hidden = |cx: &mut TestAppContext| shell.update(cx, |shell, _| shell.is_sidebar_hidden());
        let at = |id: &str| super::keys::SHORTCUTS.iter().position(|shortcut| shortcut.id == id).unwrap();
        let chosen = |cx: &mut TestAppContext| cx.update(|cx| super::keys::chosen(cx));
        let failures = |cx: &mut TestAppContext| shell.update(cx, |shell, _| shell.said().into_iter().filter(|(kind, _)| *kind == Said::Failed).map(|(_, said)| said).collect::<Vec<_>>());

        // As it comes: Ctrl+B puts the list away and brings it back.
        press(cx, "ctrl-b");
        assert!(hidden(cx));
        press(cx, "ctrl-b");
        assert!(!hidden(cx));

        shell.update(cx, |shell, cx| shell.show_settings(super::Section::Shortcuts, cx));
        // The sidebar's button waits; a chord that would only be typed is refused, and it goes on waiting.
        click(cx, ("shortcut-record", at("toggle_sidebar")));
        assert_eq!(shell.update(cx, |shell, _| shell.recording()), Some("toggle_sidebar"));
        press(cx, "g");
        assert_eq!(failures(cx), ["快捷键无效，请重试"]);
        assert_eq!(shell.update(cx, |shell, _| shell.recording()), Some("toggle_sidebar"));
        // One that does something else: refused by the name of what it does.
        // It arrives as a key here: the settings page is not left for a new conversation.
        press(cx, "ctrl-t");
        assert_eq!(failures(cx).last().map(String::as_str), Some("快捷键已被「新建会话」占用"));
        assert!(shell.update(cx, |shell, _| shell.page == Page::Settings && shell.tabs.is_empty()));
        // A free one: the action's from now on, and the old one no longer.
        press(cx, "ctrl-alt-b");
        assert_eq!(shell.update(cx, |shell, _| shell.recording()), None);
        assert_eq!(chosen(cx).get("toggle_sidebar").map(Vec::as_slice), Some(["ctrl-alt-b".to_string()].as_slice()));
        press(cx, "ctrl-b");
        assert!(!hidden(cx), "the old chord does nothing");
        press(cx, "ctrl-alt-b");
        assert!(hidden(cx));
        press(cx, "ctrl-alt-b");
        assert!(!hidden(cx));
        runtime.block_on(core.in_order(async {})).unwrap();
        assert_eq!(runtime.block_on(core.shortcuts()), chosen(cx));

        // The chord the sidebar gave up is free for another; the one it has now is not.
        click(cx, ("shortcut-record", at("toggle_search")));
        press(cx, "ctrl-alt-b");
        assert_eq!(failures(cx).last().map(String::as_str), Some("快捷键已被「切换左侧边栏」占用"));
        // Escape gives up, and nothing has changed.
        press(cx, "escape");
        assert_eq!(shell.update(cx, |shell, _| shell.recording()), None);
        assert_eq!(chosen(cx).len(), 1);
        click(cx, ("shortcut-record", at("toggle_search")));
        press(cx, "ctrl-b");
        assert_eq!(chosen(cx).get("toggle_search").map(Vec::as_slice), Some(["ctrl-b".to_string()].as_slice()));

        // One action has its own back; then all of them.
        click(cx, ("shortcut-reset", at("toggle_search")));
        assert_eq!(chosen(cx).keys().cloned().collect::<Vec<_>>(), ["toggle_sidebar"]);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("shortcuts-reset", cx);
        })
        .unwrap();
        assert!(chosen(cx).is_empty());
        press(cx, "ctrl-alt-b");
        assert!(!hidden(cx), "the chord that was chosen does nothing any more");
        press(cx, "ctrl-b");
        assert!(hidden(cx), "and the one it came with is back");
        runtime.block_on(core.in_order(async {})).unwrap();
        assert!(runtime.block_on(core.shortcuts()).is_empty());
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// The list's arrangement: a group named in the box over the list takes
    /// the folder it was made for, another folder is put in it, groups and
    /// folders are moved a place at a time among what they stand with, a
    /// group folds away, a search lists a group only for what it finds in
    /// it, names and colours are changed, and removing a group asks first
    /// and lets its folders go back to the top.
    #[gpui_kit::test]
    fn folders_are_gathered_into_groups_and_put_in_order(cx: &mut TestAppContext) {
        use crate::groups::Moved;
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let folders: Vec<i32> = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let mut folders = Vec::new();
            for name in ["one", "two", "three"] {
                let path = dir.path().join(name);
                std::fs::create_dir_all(&path).unwrap();
                folders.push(folder_service::add_folder(conn, path.to_str().unwrap()).await.unwrap().id);
            }
            conversation_service::create(conn, folders[1], AgentType::ClaudeCode, Some("留着".into()), None).await.unwrap();
            folders
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        // The rows by what they show, the ones inside a group set in.
        let shown = |shell: &Shell| -> Vec<String> {
            let name = |row: &Row| match row {
                Row::Folder { folder, .. } => shell.sidebar.folders[*folder].name.clone(),
                Row::Group { group, folders } => format!("<{}:{folders}>", shell.sidebar.groups[*group].name),
                Row::Conversation(at) => shell.sidebar.conversations[*at].title.clone().unwrap_or_default(),
                Row::Pinned | Row::Chats => "?".into(),
            };
            shell.rows.iter().zip(&shell.inside).map(|(row, inside)| if *inside { format!("  {}", name(row)) } else { name(row) }).collect()
        };
        let rows = |cx: &mut TestAppContext, what: &str, wanted: &[&str]| {
            let wanted: Vec<String> = wanted.iter().map(|row| row.to_string()).collect();
            until(cx, &shell, what, |shell| shown(shell) == wanted);
        };
        // As they were opened, until they are arranged otherwise.
        rows(cx, "the folders", &["one", "two", "留着", "three"]);

        // A group made for a folder: named in the box over the list, it takes the folder.
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.begin_group_name(GroupNamed::New { folder: Some(folders[1]) }, window, cx));
            window.render_frame(cx);
            assert!(window.try_find("group-name").is_some());
            window.input("工作", cx);
            window.press("enter", cx);
        })
        .unwrap();
        rows(cx, "the group, with its folder", &["one", "three", "<工作:1>", "  two", "  留着"]);
        assert_eq!(shell.update(cx, |shell, _| shell.naming_group()), None);
        let group = shell.update(cx, |shell, _| shell.sidebar.groups[0].id);
        // Another folder, put in it the menu's way: at its end.
        shell.update(cx, |shell, cx| shell.move_to_group(folders[2], Some(group), cx));
        rows(cx, "the second folder in the group", &["one", "<工作:2>", "  two", "  留着", "  three"]);

        // A place at a time: the group past the folder before it, a folder
        // past its neighbour inside the group. At an end, nothing moves.
        shell.update(cx, |shell, cx| shell.move_in_list(Moved::Group(group), true, cx));
        rows(cx, "the group first", &["<工作:2>", "  two", "  留着", "  three", "one"]);
        shell.update(cx, |shell, cx| shell.move_in_list(Moved::Folder(folders[2]), true, cx));
        rows(cx, "the folders changed places", &["<工作:2>", "  three", "  two", "  留着", "one"]);
        shell.update(cx, |shell, cx| {
            shell.move_in_list(Moved::Folder(folders[2]), true, cx);
            shell.move_in_list(Moved::Group(group), true, cx);
            shell.move_in_list(Moved::Folder(folders[0]), false, cx);
        });
        cx.run_until_parked();
        assert_eq!(shell.update(cx, |shell, _| shown(shell)), ["<工作:2>", "  three", "  two", "  留着", "one"]);
        // The order is the core's: read again from the store, it is the same.
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        cx.run_until_parked();
        rows(cx, "the order as stored", &["<工作:2>", "  three", "  two", "  留着", "one"]);

        // A click on the group folds its folders away, and another shows them.
        let click = |cx: &mut TestAppContext, id: (&'static str, usize)| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .unwrap();
        };
        click(cx, ("group-row", 0));
        assert_eq!(shell.update(cx, |shell, _| shown(shell)), ["<工作:2>", "one"]);
        // Looked for: what is found is shown although its group is folded,
        // and a group nothing was found in is not listed.
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("sidebar-search", cx);
            window.input("留", cx);
        })
        .unwrap();
        rows(cx, "what the search found", &["<工作:2>", "  two", "  留着"]);
        cx.update_window(window, |_, window, cx| {
            window.press("ctrl-a", cx);
            window.input("没有这样的", cx);
        })
        .unwrap();
        rows(cx, "nothing found", &[]);
        cx.update_window(window, |_, window, cx| {
            window.press("ctrl-a", cx);
            window.press("backspace", cx);
        })
        .unwrap();
        rows(cx, "the list again, the group still folded", &["<工作:2>", "one"]);
        click(cx, ("group-row", 0));
        assert_eq!(shell.update(cx, |shell, _| shown(shell).len()), 5);

        // Colours, by the core's names for them; and another name for the group.
        shell.update(cx, |shell, cx| {
            shell.set_folder_colour(folders[0], "red", cx);
            shell.set_group_colour(group, "blue", cx);
        });
        until(cx, &shell, "the colours", |shell| {
            shell.sidebar.folders.iter().any(|folder| folder.id == folders[0] && folder.color == "red") && shell.sidebar.groups[0].color == "blue"
        });
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.begin_group_name(GroupNamed::Renamed(group), window, cx));
            window.render_frame(cx);
            window.press("ctrl-a", cx);
            window.input("归档", cx);
            window.press("enter", cx);
        })
        .unwrap();
        until(cx, &shell, "the group's new name", |shell| shell.sidebar.groups[0].name == "归档");
        // A name of nothing but spaces is the core's to refuse, and that is said.
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.begin_group_name(GroupNamed::New { folder: None }, window, cx));
            window.render_frame(cx);
            window.input("   ", cx);
            window.press("enter", cx);
        })
        .unwrap();
        until(cx, &shell, "the refusal", |shell| shell.said().iter().any(|(kind, said)| *kind == Said::Failed && said.starts_with("创建分组失败")));
        assert_eq!(shell.update(cx, |shell, _| shell.sidebar.groups.len()), 1);

        // Removing asks on the group's row first; then the group goes and
        // its folders stand at the top again.
        shell.update(cx, |shell, cx| shell.ask_to_remove_group(group, cx));
        cx.run_until_parked();
        assert_eq!(shell.update(cx, |shell, _| shell.sidebar.groups.len()), 1, "asking removes nothing");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("group-remove-confirm", cx);
        })
        .unwrap();
        until(cx, &shell, "the group to go", |shell| shell.sidebar.groups.is_empty());
        let mut left = shell.update(cx, |shell, _| shown(shell));
        left.sort();
        assert_eq!(left, ["one", "three", "two", "留着"], "every folder is still there, none set in");
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// A folder's own actions: an alias typed into its row, the agent new
    /// conversations in it start with, and taking it off the list, which
    /// closes its tabs and keeps its conversations.
    #[gpui_kit::test]
    fn a_folder_is_given_an_alias_and_a_default_agent_and_taken_off_the_list(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let (one, other) = (dir.path().join("one"), dir.path().join("other"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let (folders, kept) = runtime.block_on(async {
            let conn = &core.state.db.conn;
            let mut folders = Vec::new();
            for path in [&one, &other] {
                folders.push(folder_service::add_folder(conn, path.to_str().unwrap()).await.unwrap().id);
            }
            let kept = conversation_service::create(conn, folders[0], AgentType::ClaudeCode, Some("留着".into()), None).await.unwrap().id;
            (folders, kept)
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the folders", |shell| shell.sidebar.folders.len() == 2 && shell.sidebar.conversations.len() == 1);
        let folder = |shell: &Shell, id: i32| shell.sidebar.folders.iter().find(|detail| detail.id == id).cloned();

        // An alias typed into the row; an empty one takes it away again.
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.begin_alias(folders[0], window, cx));
            window.render_frame(cx);
            window.input("主仓库", cx);
            window.press("enter", cx);
        })
        .unwrap();
        until(cx, &shell, "the alias", |shell| folder(shell, folders[0]).and_then(|detail| detail.alias).as_deref() == Some("主仓库"));
        shell.update(cx, |shell, cx| shell.set_alias(folders[0], "  ".into(), cx));
        until(cx, &shell, "the alias to go", |shell| folder(shell, folders[0]).is_some_and(|detail| detail.alias.is_none()));

        // The agent a new conversation in it starts with.
        shell.update(cx, |shell, cx| shell.set_default_agent(folders[0], Some(AgentType::Codex), cx));
        until(cx, &shell, "the default agent", |shell| folder(shell, folders[0]).and_then(|detail| detail.default_agent_type) == Some(AgentType::Codex));
        shell.update(cx, |shell, cx| {
            shell.new_conversation(folders[0], None, cx);
            shell.new_conversation(folders[1], None, cx);
        });
        assert_eq!(
            shell.update(cx, |shell, _| shell.tabs.tabs().iter().map(|tab| (tab.spec.folder_id, tab.spec.agent)).collect::<Vec<_>>()),
            [(folders[0], AgentType::Codex), (folders[1], AgentType::ClaudeCode)]
        );

        // Taken off the list: its tab goes, the other folder's stays, and
        // its conversation is still stored.
        shell.update(cx, |shell, cx| shell.remove_folder(folders[0], cx));
        until(cx, &shell, "the folder to go", |shell| shell.sidebar.closed.contains(&folders[0]));
        assert!(
            shell.update(cx, |shell, _| shell.rows.iter().all(|row| !matches!(row, Row::Folder { folder, .. } if shell.sidebar.folders[*folder].id == folders[0]))),
            "no row for it"
        );
        assert!(shell.update(cx, |shell, _| shell.listed_conversations().is_empty()), "nor for what is in it");
        assert_eq!(shell.update(cx, |shell, _| shell.tabs.tabs().iter().map(|tab| tab.spec.folder_id).collect::<Vec<_>>()), [folders[1]]);
        let stored = runtime.block_on(conversation_service::list_by_folder(&core.state.db.conn, folders[0], None, None, None, None)).unwrap();
        assert_eq!(stored.iter().map(|row| row.id).collect::<Vec<_>>(), [kept]);
        // Opened again, it is back with what it had.
        shell.update(cx, |shell, cx| shell.open_folder(one.clone(), cx));
        until(cx, &shell, "the folder back", |shell| !shell.sidebar.closed.contains(&folders[0]) && shell.listed_conversations() == [kept]);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// A folder keeps commands of its own: one is added from the bar over
    /// the status line, run in a terminal that starts in the folder, and
    /// forgotten again. Another folder has none of them.
    #[gpui_kit::test]
    fn a_folders_command_is_added_run_in_a_terminal_there_and_deleted(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        let (window, shell) = open_shell(cx, &dir.path().join("data"), &runtime);
        until(cx, &shell, "the shell to start", |shell| shell.started);
        let core = shell.update(cx, |shell, _| shell.core.clone()).expect("the core is up");
        let (one, other) = (dir.path().join("仓库"), dir.path().join("other"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let folders = runtime.block_on(async {
            let mut folders = Vec::new();
            for path in [&one, &other] {
                folders.push(folder_service::add_folder(&core.state.db.conn, path.to_str().unwrap()).await.unwrap().id);
            }
            folders
        });
        shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
        until(cx, &shell, "the folders", |shell| shell.sidebar.folders.len() == 2);

        // No folder in front, nothing to keep a command for.
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.toggle_adding_command(window, cx));
        })
        .unwrap();
        assert!(!shell.update(cx, |shell, _| shell.is_adding_command()));

        shell.update(cx, |shell, cx| shell.new_conversation(folders[0], None, cx));
        until(cx, &shell, "the folder in front", |shell| shell.commands.0 == Some(folders[0]));
        assert!(shell.update(cx, |shell, _| shell.folder_commands().is_empty()));

        // Its name, then what it runs, and Enter keeps it.
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.toggle_adding_command(window, cx));
            window.render_frame(cx);
            window.input("在哪", cx);
            window.click("command-line", cx);
            window.input("echo at-$(basename \"$PWD\")-$((2+3))", cx);
            window.press("enter", cx);
        })
        .unwrap();
        until(cx, &shell, "the command", |shell| shell.folder_commands().len() == 1);
        assert_eq!(shell.update(cx, |shell, _| shell.folder_commands()), [("在哪".to_string(), "echo at-$(basename \"$PWD\")-$((2+3))".to_string())]);
        assert!(!shell.update(cx, |shell, _| shell.is_adding_command()), "the bar goes once it is kept");

        // One with no name is named after what it runs; one that runs nothing is not kept.
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.toggle_adding_command(window, cx));
            window.render_frame(cx);
            window.click("command-line", cx);
            window.input("true", cx);
            window.render_frame(cx);
            window.click("command-save", cx);
        })
        .unwrap();
        until(cx, &shell, "the second command", |shell| shell.folder_commands().len() == 2);
        assert_eq!(shell.update(cx, |shell, _| shell.folder_commands()[1].clone()), ("true".to_string(), "true".to_string()));
        cx.update_window(window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.toggle_adding_command(window, cx);
                shell.add_command(cx);
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(shell.update(cx, |shell, _| (shell.is_adding_command(), shell.folder_commands().len())), (false, 2));

        // Run: a terminal of its own, in the folder, with the command typed into it.
        shell.update(cx, |shell, cx| shell.run_command_in(0, Some("/bin/sh".into()), cx));
        let terminal = shell.update(cx, |shell, _| {
            assert_eq!(shell.terminals.len(), 1);
            shell.terminals[0].clone()
        });
        assert_eq!(terminal.update(cx, |terminal, _| terminal.title()).as_ref(), "仓库");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = terminal.update(cx, |terminal, _| terminal.snapshot());
            if (0..snapshot.rows).any(|row| snapshot.row_text(row) == "at-仓库-5") {
                break;
            }
            assert!(Instant::now() < deadline, "the command did not run in the folder");
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        shell.update(cx, |shell, cx| shell.close_terminal(0, cx));
        drop(terminal);

        // The other folder has none; back in the first they are as they were.
        shell.update(cx, |shell, cx| shell.new_conversation(folders[1], None, cx));
        until(cx, &shell, "the other folder in front", |shell| shell.commands.0 == Some(folders[1]));
        cx.run_until_parked();
        assert!(shell.update(cx, |shell, _| shell.folder_commands().is_empty()));
        shell.update(cx, |shell, cx| shell.activate_tab(0, cx));
        until(cx, &shell, "the first folder's commands", |shell| shell.folder_commands().len() == 2);

        // Forgotten: gone from the list and from what is stored.
        shell.update(cx, |shell, cx| shell.delete_command(0, cx));
        until(cx, &shell, "the command to go", |shell| shell.folder_commands().len() == 1);
        assert_eq!(shell.update(cx, |shell, _| shell.folder_commands()[0].0.clone()), "true");
        let stored = runtime.block_on(core.folder_commands(folders[0])).unwrap();
        assert_eq!(stored.iter().map(|(_, name, _)| name.as_str()).collect::<Vec<_>>(), ["true"]);
        runtime.shutdown_timeout(Duration::from_secs(2));
    }

    /// Built through the core itself, so the fixture is whatever the real
    /// tables and queries produce.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_sidebar_lists_folders_in_the_users_order_with_their_conversations_newest_first() {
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
        let title_at = |sidebar: &crate::core::Sidebar, row: &Row| match row {
            Row::Pinned => "[pinned]".to_string(),
            Row::Chats => "[chats]".to_string(),
            Row::Conversation(index) => sidebar.conversations[*index].title.clone().unwrap(),
            Row::Folder { folder, conversations } => format!("[{}:{conversations}]", sidebar.folders[*folder].name),
            Row::Group { group, folders } => format!("<{}:{folders}>", sidebar.groups[*group].name),
        };

        // The folders in the user's order, which until they are moved is
        // the order they were opened in; each folder's newest conversation
        // first; the folder with nothing in it keeps its header, which is
        // where a first conversation is started from.
        let rows = flatten(&sidebar, &HashSet::new(), "", None);
        let shown: Vec<String> = rows.iter().map(|row| title_at(&sidebar, row)).collect();
        assert_eq!(shown, ["[older:1]", "a", "[empty:0]", "[newer:2]", "c", "b"]);

        // A collapsed folder keeps its header and its count.
        let rows = flatten(&sidebar, &HashSet::from([newer]), "", None);
        let shown: Vec<String> = rows.iter().map(|row| title_at(&sidebar, row)).collect();
        assert_eq!(shown, ["[older:1]", "a", "[empty:0]", "[newer:2]"]);

        // A search lists the titles that contain it, in any case, with the
        // folders they are in and nothing else; a collapsed folder opens.
        let rows = flatten(&sidebar, &HashSet::from([newer]), " B ", None);
        let shown: Vec<String> = rows.iter().map(|row| title_at(&sidebar, row)).collect();
        assert_eq!(shown, ["[newer:1]", "b"]);
        assert!(flatten(&sidebar, &HashSet::new(), "nothing like this", None).is_empty());

        // Pinned conversations move under their own heading, the one pinned
        // last first, and leave their folders.
        for id in [titles[0].0, titles[2].0] {
            conversation_service::update_pin(conn, id, true).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        let sidebar = core.sidebar().await.expect("the sidebar loads");
        let rows = flatten(&sidebar, &HashSet::new(), "", None);
        let shown: Vec<String> = rows.iter().map(|row| title_at(&sidebar, row)).collect();
        assert_eq!(shown, ["[pinned]", "c", "a", "[older:0]", "[empty:0]", "[newer:1]", "b"]);
        // A search reaches them too.
        let rows = flatten(&sidebar, &HashSet::new(), "a", None);
        let shown: Vec<String> = rows.iter().map(|row| title_at(&sidebar, row)).collect();
        assert_eq!(shown, ["[pinned]", "a"]);
    }
}
