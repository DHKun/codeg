//! The codeg core, started inside this process.
//!
//! [`Core::boot`] follows `src-tauri/src/bin/codeg_server.rs` up to the point
//! where that builds its HTTP router: the native shell calls the same
//! functions the web handlers call, directly. The core runs on a tokio
//! runtime of its own; the UI reaches it through [`Core::spawn`].
//!
//! Background tasks are started here as the features that need them are
//! built, not all at once (see docs/native/ARCHITECTURE.md). The
//! bundled-skills installer is not among them: it writes to
//! `~/.codeg/skills` whatever `CODEG_HOME` says, so the window starts it,
//! and only in a run whose home that is (`packs::owns_the_store`).

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use codeg_lib::acp::error::AcpError;
use codeg_lib::acp::types::{AgentSkillScope as SkillScope, PromptInputBlock};
use codeg_lib::acp::{EventEnvelope, LiveSessionSnapshot};
use codeg_lib::app_state::AppState;
use codeg_lib::db::service::app_metadata_service;
use codeg_lib::forge::{ForgeComment, ForgeIssueList, ForgeIssueRow, ForgeSort, ForgeTab};
use codeg_lib::models::conversation::{ScanSessionStatus, SelectedSessionKey};
use codeg_lib::models::folder::OpenedTab;
use codeg_lib::models::system::SystemLanguageSettings;
use codeg_lib::models::{AgentType, DbConversationSummary, FolderDetail};
use codeg_lib::native_api::{self, ConversationFilter};

use crate::channels::{Channel, Draft as ChannelDraft, Kind as ChannelKind, Logged, Place, Settings as ChannelSettings, Status as ChannelStatus, Webhook};
use crate::credentials::{Credentials, Refused};
use crate::forge::Failure;
use crate::packs::{Link, Pack, PackLink, PackSkill};
use crate::tasks::TaskSettings;
use crate::providers::{InUse, Provider};
use codeg_lib::web::event_bridge::{EventEmitter, WebEvent, WebEventBroadcaster};
use tokio::sync::broadcast;

/// What went wrong, in the words of whoever said it: where the core ran
/// a program (git) for it, what that program printed is the reason, and the
/// core's own "git … failed" only says that there is one.
///
/// A macro and not a function: the error's type is in a private module of
/// the core, so it can be looked at where it turns up but not named.
macro_rules! words {
    () => {
        |error| match error.detail.as_deref().map(str::trim).filter(|detail| !detail.is_empty()) {
            Some(detail) => detail.to_string(),
            None => error.to_string(),
        }
    };
}

/// What the core said of a call to a forge that did not go through: its
/// words, and where it names an entry of the catalog for them, that entry
/// and what goes into it. A macro for the reason [`words`] is one.
macro_rules! failure {
    () => {
        |error| crate::forge::Failure {
            said: match error.detail.as_deref().map(str::trim).filter(|detail| !detail.is_empty()) {
                Some(detail) => detail.to_string(),
                None => error.to_string(),
            },
            key: error.i18n_key.clone(),
            params: error.i18n_params.clone().unwrap_or_default(),
        }
    };
}

/// What the core said of a call to a git server that did not go through:
/// git's own words where there are any, and whether it was credentials
/// that were wanting. A macro for the reason [`words`] is one.
macro_rules! refused {
    () => {
        |error| Refused {
            wants_credentials: native_api::wants_credentials(&error),
            said: match error.detail.as_deref().map(str::trim).filter(|detail| !detail.is_empty()) {
                Some(detail) => detail.to_string(),
                None => error.to_string(),
            },
        }
    };
}


/// What the task engine said when it would not do a thing: where it is a
/// refusal of its own ("the task is not in review"), those words, without
/// the kind of error in front of them.
fn task_words(error: codeg_lib::db::error::DbError) -> String {
    match error {
        codeg_lib::db::error::DbError::Validation(said) => said,
        other => other.to_string(),
    }
}

/// The core's name for how a task stands (`todo`, `running`, …).
fn status_name(status: codeg_lib::models::WorkTaskStatus) -> String {
    serde_json::to_value(status).ok().and_then(|name| name.as_str().map(str::to_string)).unwrap_or_default()
}

/// The `app_metadata` key the Tauri build keeps the theme mode under
/// (`commands/windows.rs`, which only exists in the Tauri build).
const APPEARANCE_MODE_KEY: &str = "appearance_mode";
/// The `app_metadata` key the font choices are stored under. The Tauri
/// build keeps its own in the webview's local storage, as CSS font stacks;
/// there is nothing of it to read from here.
const FONTS_KEY: &str = "native_fonts";
/// The `app_metadata` key of the chords given to actions in place of their
/// defaults. The Tauri build keeps its own in the webview's local storage.
const SHORTCUTS_KEY: &str = "native_shortcuts";
/// The `app_metadata` key of whether changes are shown side by side. The
/// Tauri build keeps the like in the webview's local storage.
const DIFF_SIDE_BY_SIDE_KEY: &str = "native_diff_side_by_side";
/// The `app_metadata` key of whether desktop notifications are sent. The
/// Tauri build keeps its notification settings in the webview's local
/// storage; this is the native shell's own.
const NOTIFICATIONS_KEY: &str = "native_notifications";
/// Where the selector choices are kept (see [`SelectorPrefs`]).
const SELECTOR_PREFS_KEY: &str = "native_selector_prefs";

pub struct Core {
    pub state: Arc<AppState>,
    runtime: tokio::runtime::Handle,
    /// Subscribed before anything can emit; the UI takes it once.
    events: Mutex<Option<broadcast::Receiver<WebEvent>>>,
    /// One writer at a time on the stored selector choices.
    selector_prefs: tokio::sync::Mutex<()>,
    /// The shells of the terminals that are open, by terminal id: what is
    /// hung up when a terminal closes, or all of them when the window does.
    terminal_shells: Arc<Mutex<std::collections::HashMap<String, i32>>>,
    /// The shell the settings name for new terminals (`None`: the
    /// system's own), kept here so that opening a terminal does not wait
    /// for the database.
    default_shell: Mutex<Option<String>>,
    /// The way into the queue of [`Core::in_order`].
    ordered: tokio::sync::mpsc::UnboundedSender<Ordered>,
    /// Whether the agents the application comes knowing (Claude Code,
    /// Codex and the rest) may be started, installed or removed through
    /// this core. Off until [`Core::allow_built_in_agents`]: those are the
    /// agents of whoever's machine this runs on, and nothing that only
    /// tests the application is to start one of them. An agent registered
    /// in this core's own data directory is always allowed: a test's
    /// scripted agent is one.
    built_in_agents: std::sync::atomic::AtomicBool,
    /// Whether the built-in agents' own files (their skills) may be read
    /// and written through this core where the agents themselves may not
    /// be started: see [`Core::allow_agent_files`].
    agent_files: std::sync::atomic::AtomicBool,
    /// Whether the chat channels may be connected through this core where
    /// the agents themselves may not be started: see [`Core::allow_channels`].
    channels: std::sync::atomic::AtomicBool,
    /// What runs behind the chat channels has been started (it is started once).
    channels_started: std::sync::atomic::AtomicBool,
    /// BrowserSkill's command, when it has been named rather than found
    /// (see [`Core::browser_tool`]).
    browser_tool: Mutex<Option<PathBuf>>,
}

/// What a run of BrowserSkill's command left behind: whether it ended
/// well, and what it wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// What is said when a built-in agent is asked for where none may be started.
const NO_BUILT_IN_AGENTS: &str = "is not installed: this run starts only agents registered in its own data directory";

/// One piece of work in the queue of [`Core::in_order`].
type Ordered = std::pin::Pin<Box<dyn Future<Output = ()> + Send>>;

/// What the user last picked in an agent's selectors (model, mode, and
/// whatever else the agent offers), applied to that agent's next session
/// before it reports its selectors, so a new conversation starts where the
/// last one left off.
///
/// The web UI keeps the same thing, in the same shape, in the webview's
/// local storage, which this build cannot read: the choices are per build.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SelectorPrefs {
    #[serde(default, rename = "modeId", skip_serializing_if = "Option::is_none")]
    pub mode_id: Option<String>,
    #[serde(default, rename = "configValues", skip_serializing_if = "BTreeMap::is_empty")]
    pub config_values: BTreeMap<String, String>,
}

/// Set, to the terminal's id, in the environment of a terminal's shell.
const TERMINAL_MARKER: &str = "CODEG_NATIVE_TERMINAL";

/// The process id of the shell the core started for terminal `id`: the
/// child of ours that carries the terminal's marker. The core does not say.
fn terminal_shell(id: &str) -> Option<i32> {
    let wanted = format!("{TERMINAL_MARKER}={id}");
    let ours = std::process::id().to_string();
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid: i32 = entry.file_name().to_str()?.parse().ok()?;
        let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
        // After the name in brackets: state, then the parent's id.
        let parent = stat.rsplit_once(')')?.1.split_whitespace().nth(1)?;
        if parent != ours {
            return None;
        }
        let environ = std::fs::read(entry.path().join("environ")).ok()?;
        environ.split(|byte| *byte == 0).any(|entry| entry == wanted.as_bytes()).then_some(pid)
    })
}

/// End what is left of a terminal once the core has let go of it.
///
/// The core ends the shell and nothing else: a program still running in
/// the terminal (a dev server, a `sleep`) would carry on with no terminal
/// and no way to reach it. Closing a terminal hangs up its whole session,
/// which is what is done here: every process of the shell's session is sent
/// the hang-up, and what ignores it is killed shortly after. A shell that
/// exited on its own is also collected here; the core drops it unwaited.
fn end_terminal_session(shell: i32) {
    let members = || -> Vec<i32> {
        let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
        entries
            .flatten()
            .filter_map(|entry| {
                let pid: i32 = entry.file_name().to_str()?.parse().ok()?;
                let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
                // After the name in brackets: state, parent, group, session.
                let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
                let state = fields.next()?;
                let session: i32 = fields.nth(2)?.parse().ok()?;
                (session == shell && state != "Z").then_some(pid)
            })
            .collect()
    };
    let signal = |signal: libc::c_int| {
        for pid in members() {
            // SAFETY: a plain syscall; the ids were just read from /proc and
            // belong to the session of a shell this process started.
            unsafe { libc::kill(pid, signal) };
        }
    };
    signal(libc::SIGHUP);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
    while !members().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    signal(libc::SIGKILL);
    // SAFETY: as above. Collects the shell if the core did not; fails
    // harmlessly if it did.
    unsafe { libc::waitpid(shell, std::ptr::null_mut(), libc::WNOHANG) };
}

enum TerminalCommand {
    Write(Vec<u8>),
    Resize(u16, u16),
}

/// See [`Core::terminal_control`].
pub struct TerminalControl(std::sync::mpsc::Sender<TerminalCommand>);

impl TerminalControl {
    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.0.send(TerminalCommand::Write(bytes.into()));
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.0.send(TerminalCommand::Resize(cols, rows));
    }
}

/// The event channels a terminal's output and its end come on.
pub fn terminal_channels(id: &str) -> (String, String) {
    (format!("terminal://output/{id}"), format!("terminal://exit/{id}"))
}

/// One selector, set to one value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    Mode(String),
    Config { id: String, value: String },
}

/// What the sidebar shows.
#[derive(Default, Clone)]
pub struct Sidebar {
    /// Every folder there is a row for: what a conversation's folder is
    /// looked up in, whether or not the list shows it.
    pub folders: Vec<FolderDetail>,
    /// The groups folders are gathered into, in no particular order: their
    /// places are in the same sequence as the ungrouped folders'.
    pub groups: Vec<codeg_lib::models::folder::FolderGroupDetail>,
    pub conversations: Vec<DbConversationSummary>,
    /// The tags conversations can be given, in their own order.
    pub tags: Vec<Tag>,
    /// The folders that are not on the list: taken off it by the user, or
    /// only ever known because an agent was handed work there.
    pub closed: std::collections::HashSet<i32>,
}

/// How the service the companion program talks to stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionState {
    /// Agents started from here get the application's own tools.
    Running,
    /// The listener is not answering: a companion could not reach the core.
    Stopped,
    /// Every group of tools is switched off, so no agent is handed the companion.
    Disabled,
    /// The companion program is not on disk.
    Missing,
}

/// What is known of that service, for the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Companion {
    pub state: CompanionState,
    /// Where the companions call in. Empty when this process listens nowhere.
    pub socket: String,
    /// Where the companion program is, when it was found.
    pub program: Option<String>,
    /// Agent sessions that hold a companion now.
    pub sessions: u32,
    /// Work handed to another agent and not yet back.
    pub delegations: u32,
    /// How deep work may be handed on.
    pub depth_limit: u32,
    /// Why the listener last failed to start, when it did.
    pub last_error: Option<String>,
    /// Whether there is a listener here to start at all.
    pub can_start: bool,
}

/// The name of this machine's time zone, as schedules are kept in.
/// What the core said was wrong with a skill, without the name of the
/// kind of error it files such things under.
fn skill_words(error: AcpError) -> String {
    match error {
        AcpError::Protocol(said) => said,
        other => other.to_string(),
    }
}

impl From<Credentials> for codeg_lib::models::system::GitCredentials {
    fn from(given: Credentials) -> Self {
        Self { username: given.username, password: given.password }
    }
}

/// Something of git's that stops half-way when it meets a conflict, and
/// waits to be carried through or given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underway {
    Merge,
    Rebase,
}

impl Underway {
    /// The core's name for it.
    fn name(self) -> &'static str {
        match self {
            Underway::Merge => "merge",
            Underway::Rebase => "rebase",
        }
    }
}

/// What is stopped half-way in the repository at `root`, read off what git
/// keeps in its own directory while it is: the commits a rebase has yet to
/// replay, or the head a merge is bringing in.
async fn underway(root: &str) -> Option<Underway> {
    let asked = tokio::process::Command::new("git").args(["rev-parse", "--git-dir"]).current_dir(root).stdin(std::process::Stdio::null()).output().await.ok()?;
    let named = String::from_utf8_lossy(&asked.stdout).trim().to_string();
    if !asked.status.success() || named.is_empty() {
        return None;
    }
    let git_dir = std::path::Path::new(root).join(named);
    if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        Some(Underway::Rebase)
    } else if git_dir.join("MERGE_HEAD").exists() {
        Some(Underway::Merge)
    } else {
        None
    }
}

/// Whether `path` is a file that may be run.
fn is_program(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
}

fn local_timezone() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".to_string())
}

/// What an automation's stored configuration says it is to be told: the
/// text the composer showed, or failing that the first text in the prompt.
fn automation_prompt(config: &serde_json::Value) -> String {
    let shown = config["display_text"].as_str().unwrap_or_default();
    if !shown.trim().is_empty() {
        return shown.to_string();
    }
    let blocks = config["prompt_blocks"].as_array();
    blocks.into_iter().flatten().find_map(|block| block["text"].as_str()).unwrap_or_default().to_string()
}

fn task_of(info: codeg_lib::models::WorkTaskInfo) -> crate::tasks::Task {
    // By the name the core writes it under, so that its type need not be named here.
    let status = serde_json::to_value(info.status).ok().and_then(|status| crate::tasks::Status::parse(status.as_str()?));
    crate::tasks::Task {
        id: info.id,
        folder: info.folder_id,
        prompt: automation_prompt(&info.config),
        title: info.title,
        status: status.unwrap_or(crate::tasks::Status::Failed),
        agent: info.agent_type,
        conversation: info.conversation_id,
        said: info.result_summary,
        error: info.last_error.or(info.failure_reason),
        changed: info.files_changed.map(|files| (files, info.additions.unwrap_or(0), info.deletions.unwrap_or(0))),
        work_branch: info.work_branch,
        base_branch: info.base_branch,
        merge_waits: info.merge_queued.is_some(),
        source: info.source_kind.as_deref().zip(info.source_meta.as_ref()).and_then(|(kind, meta)| {
            let text = |name: &str| meta.get(name).and_then(|value| value.as_str()).filter(|text| !text.is_empty()).map(str::to_string);
            Some(crate::tasks::Source {
                change: kind == codeg_lib::forge::SOURCE_KIND_PR,
                repo: text("owner_repo")?,
                number: meta.get("number")?.as_i64()?,
                url: text("url")?,
                head: text("head_ref"),
                delivered: text("result_pr"),
                gitlab: text("provider").as_deref() == Some("gitlab"),
            })
        }),
        wanted_base: info.config.get("base_branch").and_then(|base| base.as_str()).filter(|base| !base.is_empty()).map(str::to_string),
        scheduled: info.scheduled_at.map(|at| at.timestamp_millis()),
        updated: info.updated_at.timestamp_millis(),
        archived: info.archived_at.is_some(),
    }
}

/// What a step of a task's record says beside its kind: the one thing its
/// payload names that a reader would ask for.
fn step_note(payload: &serde_json::Value) -> Option<String> {
    ["message", "summary", "error", "pr_url", "action", "to", "verdict", "status"]
        .iter()
        .find_map(|name| payload.get(name).and_then(|value| value.as_str()).map(str::trim).filter(|text| !text.is_empty()).map(str::to_string))
}

fn automation_of(info: codeg_lib::models::AutomationInfo) -> crate::automations::Automation {
    // By the names the core writes them under, so that its types need not be named here.
    let written = |value: serde_json::Result<serde_json::Value>| value.ok().and_then(|value| value.as_str().map(str::to_string)).unwrap_or_default();
    let scheduled = written(serde_json::to_value(&info.trigger_kind)) == "schedule";
    crate::automations::Automation {
        id: info.id,
        prompt: automation_prompt(&info.config),
        name: info.name,
        enabled: info.enabled,
        cron: info.cron.filter(|_| scheduled),
        next_run: info.next_run_at.map(|at| at.timestamp_millis()),
        agent: info.agent_type,
        folder: info.root_folder_id,
        own_worktree: written(serde_json::to_value(&info.isolation)) == "worktree_per_run",
        last_run: info.last_run_at.map(|at| at.timestamp_millis()),
        last_status: info.last_run_status.as_deref().and_then(crate::automations::RunStatus::parse),
        failures_unseen: info.unseen_failures,
    }
}

/// A tag conversations are marked with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub id: i32,
    pub name: String,
    /// `#rrggbb`.
    pub colour: String,
    /// The folder it belongs to, when it is one folder's own.
    pub folder: Option<i32>,
}

/// The outcome of importing the agents' own session files.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ImportSummary {
    pub found: u32,
    pub imported: u32,
    pub skipped: u32,
    pub failed: u32,
    pub new_folders: u32,
}

/// A live session as of one instant, and everything that happens after it.
pub struct Attached {
    pub snapshot: LiveSessionSnapshot,
    pub events: broadcast::Receiver<Arc<EventEnvelope>>,
}

/// Agents by the core's names for them, as the core's own type for the
/// agents a server can be written for.
fn mcp_apps(names: Vec<String>) -> Result<Vec<codeg_lib::commands::mcp::McpAppType>, String> {
    names
        .into_iter()
        .map(|name| serde_json::from_value(serde_json::Value::String(name.clone())).map_err(|_| format!("no MCP configuration is kept for {name}")))
        .collect()
}

/// A file as read for editing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileForEdit {
    pub text: String,
    pub etag: String,
    pub readonly: bool,
    /// Its lines end in CR LF.
    pub crlf: bool,
}

/// Why a file was not written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// Something else wrote it since it was read.
    ChangedOnDisk,
    Other(String),
}

/// Why a session was not branched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForkError {
    /// A turn is running: a session is branched between turns.
    Busy,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitError {
    /// The folder is not in a git repository: nothing to show, not a fault.
    NotARepository,
    Other(String),
}

/// Why a session could not be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// The agent's adapter is not installed. A session never installs
    /// anything by itself; the user is offered the install.
    NotInstalled(String),
    Other(String),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::NotInstalled(message) | ConnectError::Other(message) => f.write_str(message),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn as_str(self) -> &'static str {
        match self {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "light" => Appearance::Light,
            "dark" => Appearance::Dark,
            _ => Appearance::System,
        }
    }
}

impl Core {
    /// Open the database under `data_dir` and build the shared state. Must
    /// run on the tokio runtime the core is to live on.
    pub async fn boot(data_dir: PathBuf) -> Result<Arc<Core>, String> {
        let version = codeg_lib::commands::config_sync::APP_VERSION;
        let db = codeg_lib::db::init_database(&data_dir, version)
            .await
            .map_err(|error| format!("open the database in {}: {error}", data_dir.display()))?;
        codeg_lib::logging::init::apply_persisted_level(&db.conn).await;
        // Before the first network request: clients cache the proxy they
        // were built with.
        codeg_lib::init_proxy_from_db(&db.conn).await;

        let broadcaster = Arc::new(WebEventBroadcaster::new());
        // The broadcaster drops events while nobody is subscribed, so the
        // UI's subscription exists before any task that could emit.
        let events = broadcaster.subscribe();
        let bus = Arc::new(codeg_lib::acp::InternalEventBus::new(Arc::new(
            codeg_lib::acp::EventBusMetrics::default(),
        )));
        let emitter = EventEmitter::web_only(broadcaster.clone(), bus.clone());

        let connection_manager = codeg_lib::app_state::default_connection_manager();
        let (
            delegation_broker,
            delegation_tokens,
            delegation_socket_path,
            feedback_config,
            question_config,
            session_info_config,
            chat_authoring_config,
            browser_tools_config,
            computer_tools_config,
        ) = codeg_lib::app_state::build_delegation_stack(&connection_manager, db.conn.clone(), data_dir.clone());

        let state = Arc::new(AppState {
            db,
            connection_manager,
            terminal_manager: codeg_lib::app_state::default_terminal_manager(),
            event_broadcaster: broadcaster,
            acp_event_bus: bus,
            emitter,
            data_dir,
            web_server_state: codeg_lib::web::WebServerState::new(),
            chat_channel_manager: codeg_lib::app_state::default_chat_channel_manager(),
            workspace_transfer: Arc::new(codeg_lib::workspace_transfer::WorkspaceTransferManager::new_from_env()),
            pet_state: codeg_lib::pet_state_mapper::new_pet_state_handle(),
            delegation_broker: delegation_broker.clone(),
            delegation_tokens,
            delegation_socket_path,
            feedback_config: feedback_config.clone(),
            question_config: question_config.clone(),
            session_info_config: session_info_config.clone(),
            chat_authoring_config: chat_authoring_config.clone(),
            browser_tools_config,
            computer_tools_config,
            computer_service: std::sync::OnceLock::new(),
            system_op_lock: codeg_lib::app_state::default_system_op_lock(),
            update_state: codeg_lib::app_state::default_update_state(),
        });
        state.connection_manager.install_chat_channel(state.chat_channel_manager.clone_ref());
        if let Some(hub) = codeg_lib::logging::hub::log_hub() {
            hub.set_emitter(state.emitter.clone());
        }

        // Persisted switches, pushed into their live handles.
        let conn = &state.db.conn;
        codeg_lib::commands::delegation::apply_persisted_config(conn, &delegation_broker).await;
        codeg_lib::commands::feedback::apply_persisted_feedback_config(conn, &feedback_config).await;
        codeg_lib::commands::question::apply_persisted_question_config(conn, &question_config).await;
        codeg_lib::commands::session_info::apply_persisted_session_info_config(conn, &session_info_config).await;
        // Whether an agent may make automations and board tasks out of a
        // conversation (off unless switched on): both are run and shown here.
        codeg_lib::commands::chat_authoring::apply_persisted_chat_authoring_config(conn, &chat_authoring_config).await;
        codeg_lib::commands::browser_tools::apply_persisted_browser_tools_config(conn, &state.browser_tools_config).await;
        codeg_lib::commands::computer_tools::apply_persisted_computer_tools_config(conn, &state.computer_tools_config).await;
        let terminal_shell_config = state.connection_manager.terminal_shell_config();
        codeg_lib::commands::system_settings::apply_persisted_terminal_settings(conn, &terminal_shell_config).await;
        // A stored value that cannot be read leaves the system's shell, as it does in the core.
        let default_shell = native_api::load_terminal_settings(conn).await.ok().and_then(|settings| settings.default_shell);

        // What the companion program talks to. Each agent is handed
        // `codeg-mcp` as an MCP server of its own; its tools (asking the
        // user, handing work to another agent, looking for feedback) come
        // back to the core through this listener. Without the companion on
        // disk the core hands it to no agent, so there is nobody to listen
        // for. (In a process that boots several cores, as some tests do,
        // that also keeps them off the one socket path a process has.)
        if codeg_lib::acp::connection::locate_codeg_mcp_binary().is_some() {
            use codeg_lib::acp::manager::{
                ConnectionManagerFeedbackLookup, ConnectionManagerParentLookup, ConnectionManagerQuestionLookup,
            };
            let manager = || Arc::new(state.connection_manager.clone_ref());
            let database = || Arc::new(codeg_lib::db::AppDatabase { conn: state.db.conn.clone() });
            let listener = codeg_lib::acp::delegation::listener::DelegationListener::new(
                state.delegation_broker.clone(),
                state.delegation_tokens.clone(),
                Arc::new(ConnectionManagerParentLookup { manager: manager() }),
                Arc::new(ConnectionManagerFeedbackLookup { manager: manager() }),
                Arc::new(ConnectionManagerQuestionLookup { manager: manager() }),
                Arc::new(codeg_lib::commands::session_info::DbSessionInfoLookup::new(database())),
                Arc::new(codeg_lib::work_task::EngineWorkTaskTools),
                Arc::new(codeg_lib::commands::chat_authoring::DbChatAuthoring::new(
                    database(),
                    state.emitter.clone(),
                    state.chat_authoring_config.clone(),
                )),
                // No browser tabs and no shared desktop in this shell yet.
                Arc::new(codeg_lib::acp::browser_tools::NoBrowserTabs),
                Arc::new(codeg_lib::acp::computer_tools::NoComputerDesktop),
            );
            let service = codeg_lib::acp::delegation::service::DelegationService::new(listener, state.delegation_socket_path.clone());
            codeg_lib::acp::delegation::service::install(service.clone());
            tokio::spawn(async move {
                match service.start().await {
                    Ok(()) => tracing::info!("[native] companion listener up"),
                    Err(error) => tracing::error!("[native] companion listener failed to start: {error}"),
                }
            });
        } else {
            tracing::warn!("[native] no codeg-mcp beside the program: agents get no companion tools");
        }

        // What sessions need running behind them.
        //  - The lifecycle subscriber writes what happens on any connection
        //    into the database: conversation status, the link between a
        //    conversation and the agent's own session id, delegation results.
        //  - The idle sweep closes connections nobody touches for a minute,
        //    so an open conversation view has to keep touching its own.
        //  - The scratch sweeps reclaim what crashed sessions left on disk.
        tokio::spawn(codeg_lib::lifecycle_subscriber_task(
            state.db.conn.clone(),
            state.connection_manager.clone_ref(),
            state.acp_event_bus.clone(),
            Some(state.delegation_broker.clone()),
        ));
        if let Some(idle_timeout) = codeg_lib::idle_timeout_from_env() {
            tokio::spawn(codeg_lib::idle_sweep_task(
                state.connection_manager.clone_ref(),
                idle_timeout,
                std::time::Duration::from_secs(codeg_lib::SWEEP_INTERVAL_SECS),
            ));
        }
        tokio::spawn(codeg_lib::scratch_sweep_task());
        // What runs the automations: those due by their schedule, and those
        // started by hand. A process has one (it is found through a global),
        // and a data directory has one (it holds a lock there): where this
        // is not the first core of its process, as in some tests, or
        // another program has the directory's, none is started here.
        if codeg_lib::automation::engine().is_none() {
            let engine = codeg_lib::automation::build_engine(
                codeg_lib::db::AppDatabase { conn: state.db.conn.clone() },
                state.connection_manager.clone_ref(),
                state.emitter.clone(),
                state.acp_event_bus.clone(),
                state.data_dir.clone(),
            );
            match engine {
                Some(engine) => {
                    tokio::spawn(codeg_lib::automation::run_automation_engine(engine));
                    tracing::info!("[native] automation engine up");
                }
                None => tracing::warn!("[native] no automation engine: another program runs this data directory's"),
            }
        }
        // What runs the tasks of the board: the same one-to-a-process,
        // one-to-a-data-directory arrangement as the engine above.
        if codeg_lib::work_task::engine().is_none() {
            let engine = codeg_lib::work_task::build_task_engine(
                codeg_lib::db::AppDatabase { conn: state.db.conn.clone() },
                state.connection_manager.clone_ref(),
                state.emitter.clone(),
                state.acp_event_bus.clone(),
                state.data_dir.clone(),
            );
            match engine {
                Some(engine) => {
                    tokio::spawn(codeg_lib::work_task::run_task_engine(engine));
                    tracing::info!("[native] task engine up");
                }
                None => tracing::warn!("[native] no task engine: another program runs this data directory's"),
            }
        }
        std::thread::spawn(|| {
            let _ = std::panic::catch_unwind(|| {
                codeg_lib::sweep_acp_binary_trash();
                codeg_lib::sweep_acp_scratch_dirs();
            });
        });
        {
            let (conn, data_dir) = (state.db.conn.clone(), state.data_dir.clone());
            tokio::spawn(async move {
                let _ = codeg_lib::commands::conversations::gc_orphan_chat_dirs_core(&conn, &data_dir).await;
            });
        }

        let (ordered, mut queue) = tokio::sync::mpsc::unbounded_channel::<Ordered>();
        tokio::spawn(async move {
            while let Some(work) = queue.recv().await {
                work.await;
            }
        });

        Ok(Arc::new(Core {
            state,
            ordered,
            runtime: tokio::runtime::Handle::current(),
            events: Mutex::new(Some(events)),
            selector_prefs: tokio::sync::Mutex::new(()),
            terminal_shells: Arc::default(),
            default_shell: Mutex::new(default_shell),
            built_in_agents: std::sync::atomic::AtomicBool::new(false),
            agent_files: std::sync::atomic::AtomicBool::new(false),
            channels: std::sync::atomic::AtomicBool::new(false),
            channels_started: std::sync::atomic::AtomicBool::new(false),
            browser_tool: Mutex::new(None),
        }))
    }

    /// Run `future` on the core's runtime. The handle can be awaited from
    /// the UI's executor.
    pub fn spawn<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> tokio::task::JoinHandle<T> {
        self.runtime.spawn(future)
    }

    /// Run `future` on the core's runtime once everything handed in before
    /// it has finished.
    ///
    /// For storing what the user chose. Two writes of one setting that are
    /// under way at once may land in either order, and when the older one
    /// lands last it is what the next start reads: the choice made second
    /// is shown, the one made first is kept. Handed in here, they land in
    /// the order they were made.
    pub fn in_order<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> tokio::sync::oneshot::Receiver<T> {
        let (done, result) = tokio::sync::oneshot::channel();
        let _ = self.ordered.send(Box::pin(async move {
            let _ = done.send(future.await);
        }));
        result
    }

    /// The core's event stream. The first to ask gets the one that was
    /// subscribed before anything could emit; a window opened later (the
    /// first was closed to the tray, and this is the one that came back)
    /// gets one that starts now, which is all it needs: it reads what there
    /// is as it comes up.
    pub fn take_events(&self) -> Option<broadcast::Receiver<WebEvent>> {
        let first = self.events.lock().ok()?.take();
        first.or_else(|| match &self.state.emitter {
            EventEmitter::WebOnly { broadcaster, .. } => Some(broadcaster.subscribe()),
            #[allow(unreachable_patterns)]
            _ => None,
        })
    }

    /// The conversation a `codeg://` link names, looked up as the core looks
    /// these up: by Codeg's number for it first, then by the agent's own id
    /// for the session. `None` for a link that names none, and for one whose
    /// conversation is gone.
    pub async fn conversation_of_link(&self, link: &str) -> Option<i32> {
        let parsed = codeg_lib::deep_link::parse_deep_link(link)?;
        let found = codeg_lib::deep_link::resolve_deep_link(&self.state.db, &parsed).await.ok().flatten()?;
        Some(found.conversation_id)
    }

    /// Whether closing the window leaves the application in the tray: the
    /// setting the Tauri build keeps (`ask`, `minimize` or `exit`), of which
    /// only `minimize` means staying.
    pub async fn close_to_tray(&self) -> bool {
        let stored = app_metadata_service::get_value(&self.state.db.conn, native_api::SYSTEM_CLOSE_BEHAVIOR_SETTINGS_KEY).await;
        let behavior = stored.ok().flatten().and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
        behavior.is_some_and(|settings| settings["behavior"] == "minimize")
    }

    pub async fn set_close_to_tray(&self, stay: bool) -> Result<(), String> {
        let settings = serde_json::json!({ "behavior": if stay { "minimize" } else { "exit" } }).to_string();
        app_metadata_service::upsert_value(&self.state.db.conn, native_api::SYSTEM_CLOSE_BEHAVIOR_SETTINGS_KEY, &settings)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn sidebar(&self) -> Result<Sidebar, String> {
        let state = &self.state;
        let folders = codeg_lib::commands::folders::list_all_folder_details_core(&state.db)
            .await
            .map_err(|error| error.to_string())?;
        let conversations = native_api::list_all_conversations(
            &state.db.conn,
            &state.emitter,
            &state.chat_channel_manager,
            // With the conversations of agents that were handed work: the
            // list does not show them, but they can be opened from the
            // tool call that started them.
            ConversationFilter { include_children: true, ..Default::default() },
        )
        .await
        .map_err(|error| error.to_string())?;
        let open: std::collections::HashSet<i32> = codeg_lib::commands::folders::list_open_folder_details_core(&state.db)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|folder| folder.id)
            .collect();
        // Chat folders are never "open"; whether they show is the list's business.
        let closed = folders
            .iter()
            .filter(|folder| folder.kind == codeg_lib::db::entities::folder::FolderKind::Regular && !open.contains(&folder.id))
            .map(|folder| folder.id)
            .collect();
        let tags = codeg_lib::commands::conversation_tags::list_conversation_tags_core(&state.db)
            .await
            .map(|tags| tags.into_iter().map(|tag| Tag { id: tag.id, name: tag.name, colour: tag.color, folder: tag.folder_id }).collect())
            .unwrap_or_default();
        let groups = codeg_lib::commands::folders::list_folder_groups_core(&state.db).await.unwrap_or_default();
        Ok(Sidebar { folders, groups, conversations, tags, closed })
    }

    /// The turns of a stored conversation, parsed from the agent's own
    /// session file.
    pub async fn conversation_turns(&self, id: i32) -> Result<Vec<codeg_lib::models::message::MessageTurn>, String> {
        let (detail, _) = codeg_lib::commands::conversations::get_folder_conversation_core(&self.state.db.conn, id)
            .await
            .map_err(|error| error.to_string())?;
        Ok(detail.turns)
    }

    /// The turns of a stored conversation as they stand while it may be
    /// running: with them, the id of the stored turn that holds the prompt
    /// of the turn running now, if the core can tell which that is. What is
    /// stored from there on is the running turn's, half-written.
    pub async fn conversation_now(&self, id: i32) -> Result<(Vec<codeg_lib::models::message::MessageTurn>, Option<String>), String> {
        let state = &self.state;
        let detail = codeg_lib::commands::conversations::get_folder_conversation_with_live_core(
            &state.db.conn,
            &state.connection_manager,
            &state.chat_channel_manager,
            &state.emitter,
            id,
            None,
        )
        .await
        .map_err(|error| error.to_string())?;
        Ok((detail.turns, detail.in_flight_user_turn_id))
    }

    /// The connection a conversation's session is on now, when it has one:
    /// opened by a window, by a task or an automation that is at work in
    /// it, or by an agent it was handed to.
    pub async fn running_connection(&self, conversation: i32) -> Option<String> {
        self.state.connection_manager.find_connection_by_conversation_id(conversation).await
    }

    /// What a stored conversation has cost, as the core adds it up from the
    /// agent's own record of the session. `None` where the agent keeps no count.
    pub async fn conversation_totals(&self, id: i32) -> Result<Option<crate::details::Totals>, String> {
        let (detail, _) = codeg_lib::commands::conversations::get_folder_conversation_core(&self.state.db.conn, id)
            .await
            .map_err(|error| error.to_string())?;
        Ok(detail.session_stats.map(|stats| crate::details::Totals {
            tokens: stats.total_usage.map(|usage| {
                [usage.input_tokens, usage.output_tokens, usage.cache_read_input_tokens, usage.cache_creation_input_tokens]
            }),
            total: stats.total_tokens,
            took_ms: stats.total_duration_ms,
            context: stats.context_window_used_tokens.zip(stats.context_window_max_tokens),
        }))
    }

    /// Look through every installed agent's session files: what is there,
    /// by the directory it was worked in, and how each stands against the
    /// database; and how many have no directory to their name. Reads only.
    pub async fn scan_local_sessions(&self) -> Result<(Vec<crate::importing::FoundFolder>, u32), String> {
        use crate::importing::{Found, FoundFolder, Standing};
        let state = &self.state;
        let scan = codeg_lib::commands::conversations::scan_importable_sessions_core(&state.db.conn, &state.emitter, &state.chat_channel_manager)
            .await
            .map_err(|error| error.to_string())?;
        let folders = scan
            .folders
            .into_iter()
            .map(|folder| FoundFolder {
                path: folder.path,
                name: folder.name,
                known: folder.exists_in_codeg,
                sessions: folder
                    .sessions
                    .into_iter()
                    .map(|session| Found {
                        agent: session.agent_type,
                        id: session.external_id,
                        title: session.title,
                        messages: session.message_count,
                        started: session.started_at,
                        standing: match session.status {
                            ScanSessionStatus::New => Standing::New,
                            ScanSessionStatus::Imported => Standing::Imported,
                            ScanSessionStatus::Deleted => Standing::Deleted,
                        },
                    })
                    .collect(),
            })
            .collect();
        Ok((folders, scan.no_folder_count))
    }

    /// Bring in the sessions named: `(agent, the agent's id for the session)`.
    pub async fn import_sessions(&self, picked: Vec<(AgentType, String)>) -> Result<ImportSummary, String> {
        let state = &self.state;
        let selections = picked.into_iter().map(|(agent_type, external_id)| SelectedSessionKey { agent_type, external_id }).collect::<Vec<_>>();
        let found = selections.len() as u32;
        let result = codeg_lib::commands::conversations::import_selected_sessions_core(&state.db.conn, &state.emitter, selections)
            .await
            .map_err(|error| error.to_string())?;
        Ok(ImportSummary { found, imported: result.imported + result.restored, skipped: result.skipped, failed: result.failed, new_folders: result.created_folders })
    }

    /// Bring in every session the installed agents have on disk that is not
    /// in the database yet. Reads the agents' files; writes only our database.
    pub async fn import_local_sessions(&self) -> Result<ImportSummary, String> {
        let state = &self.state;
        let scan = codeg_lib::commands::conversations::scan_importable_sessions_core(
            &state.db.conn,
            &state.emitter,
            &state.chat_channel_manager,
        )
        .await
        .map_err(|error| error.to_string())?;
        let selections: Vec<SelectedSessionKey> = scan
            .folders
            .iter()
            .flat_map(|folder| &folder.sessions)
            .filter(|session| session.status == ScanSessionStatus::New)
            .map(|session| SelectedSessionKey {
                agent_type: session.agent_type,
                external_id: session.external_id.clone(),
            })
            .collect();
        let mut summary = ImportSummary { found: scan.total_sessions, ..Default::default() };
        if selections.is_empty() {
            return Ok(summary);
        }
        let result = codeg_lib::commands::conversations::import_selected_sessions_core(
            &state.db.conn,
            &state.emitter,
            selections,
        )
        .await
        .map_err(|error| error.to_string())?;
        summary.imported = result.imported;
        summary.skipped = result.skipped;
        summary.failed = result.failed;
        summary.new_folders = result.created_folders;
        Ok(summary)
    }

    // ---- sessions --------------------------------------------------------

    /// Let this core start, install and remove the agents the application
    /// comes knowing. The program itself says so as it starts; a test never does.
    pub fn allow_built_in_agents(&self) {
        self.built_in_agents.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether `agent` may be started, installed or removed through this core.
    pub fn may_use(&self, agent: AgentType) -> bool {
        matches!(agent, AgentType::Custom(_)) || self.built_in_agents.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Start (or, with `resume`, pick up) an agent session in `working_dir`.
    /// Returns the connection id; the agent is still coming up when this
    /// returns, and says so through its status events.
    pub async fn connect(
        &self,
        agent: AgentType,
        working_dir: Option<String>,
        resume: Option<String>,
    ) -> Result<String, ConnectError> {
        if !self.may_use(agent) {
            return Err(ConnectError::NotInstalled(format!("{agent} {NO_BUILT_IN_AGENTS}")));
        }
        let state = &self.state;
        let other = |error: AcpError| ConnectError::Other(error.to_string());
        let runtime_env = native_api::build_session_runtime_env(&state.db, agent, resume.as_deref(), &state.data_dir)
            .await
            .map_err(other)?;
        native_api::verify_agent_installed(agent).await.map_err(|error| match error {
            AcpError::SdkNotInstalled(message) => ConnectError::NotInstalled(message),
            error => ConnectError::Other(error.to_string()),
        })?;
        // The core applies these before the session reports its selectors,
        // and drops any the agent no longer offers.
        let prefs = self.selector_prefs(agent).await;
        state
            .connection_manager
            .spawn_agent(
                agent,
                working_dir,
                resume,
                runtime_env,
                "main".to_string(),
                state.emitter.clone(),
                prefs.mode_id,
                prefs.config_values,
            )
            .await
            .map_err(other)
    }

    /// Set one of a session's selectors, and remember the choice for the
    /// agent's later sessions. The session answers with its selectors as
    /// they are afterwards, through its events.
    pub async fn select(&self, connection_id: &str, agent: AgentType, selector: Selector) -> Result<(), String> {
        let manager = &self.state.connection_manager;
        match selector.clone() {
            Selector::Mode(mode) => manager.set_mode(connection_id, mode).await,
            Selector::Config { id, value } => manager.set_config_option(connection_id, id, value).await,
        }
        .map_err(|error| error.to_string())?;
        self.remember_selector(agent, selector).await
    }

    async fn all_selector_prefs(&self) -> BTreeMap<String, SelectorPrefs> {
        match app_metadata_service::get_value(&self.state.db.conn, SELECTOR_PREFS_KEY).await {
            Ok(Some(raw)) => serde_json::from_str(&raw).unwrap_or_default(),
            _ => BTreeMap::new(),
        }
    }

    pub async fn selector_prefs(&self, agent: AgentType) -> SelectorPrefs {
        self.all_selector_prefs().await.remove(agent.as_wire().as_ref()).unwrap_or_default()
    }

    async fn remember_selector(&self, agent: AgentType, selector: Selector) -> Result<(), String> {
        let _one_writer = self.selector_prefs.lock().await;
        let mut all = self.all_selector_prefs().await;
        let prefs = all.entry(agent.as_wire().into_owned()).or_default();
        match selector {
            Selector::Mode(mode) => prefs.mode_id = Some(mode),
            Selector::Config { id, value } => {
                prefs.config_values.insert(id, value);
            }
        }
        let raw = serde_json::to_string(&all).map_err(|error| error.to_string())?;
        app_metadata_service::upsert_value(&self.state.db.conn, SELECTOR_PREFS_KEY, &raw)
            .await
            .map_err(|error| error.to_string())
    }

    /// The session's state now, and a subscription to what follows. Taken
    /// under one read lock: events are emitted under the write lock, so none
    /// can fall between the snapshot and the subscription.
    pub async fn attach(&self, connection_id: &str) -> Option<Attached> {
        let session = self.state.connection_manager.get_state(connection_id).await?;
        let session = session.read().await;
        Some(Attached { snapshot: session.to_snapshot(), events: session.event_stream().subscribe() })
    }

    /// Send a text prompt. `conversation_id` is `None` for the first prompt
    /// of a new conversation; the id of the row it creates comes back.
    pub async fn prompt(
        &self,
        connection_id: &str,
        text: String,
        folder_id: Option<i32>,
        conversation_id: Option<i32>,
    ) -> Result<Option<i32>, String> {
        self.prompt_blocks(connection_id, vec![PromptInputBlock::Text { text }], folder_id, conversation_id).await
    }

    /// Send a prompt made of several parts (text, images).
    pub async fn prompt_blocks(
        &self,
        connection_id: &str,
        blocks: Vec<PromptInputBlock>,
        folder_id: Option<i32>,
        conversation_id: Option<i32>,
    ) -> Result<Option<i32>, String> {
        self.state
            .connection_manager
            .send_prompt_linked_with_message_id(
                &self.state.db,
                connection_id,
                blocks,
                folder_id,
                conversation_id,
                None,
                None,
            )
            .await
            .map_err(|error| error.to_string())
    }

    /// Branch the session off into a new one, at the stored turn `turn` or,
    /// with none, at its end. The conversation's row follows the branch (and
    /// is titled as one); a new row keeps the session as it was. Returns the
    /// branch's session id and that new row.
    pub async fn fork(&self, connection_id: &str, conversation: Option<i32>, folder: i32, turn: Option<String>) -> Result<(String, i32), ForkError> {
        self.state
            .connection_manager
            .fork_session(&self.state.db, connection_id, conversation, conversation.map(|_| folder), turn)
            .await
            .map(|forked| (forked.forked_session_id, forked.sibling_conversation_id))
            .map_err(|error| match error {
                codeg_lib::acp::error::AcpError::TurnInProgress => ForkError::Busy,
                other => ForkError::Other(other.to_string()),
            })
    }

    pub async fn cancel(&self, connection_id: &str) -> Result<(), String> {
        self.state
            .connection_manager
            .cancel(&self.state.db.conn, connection_id)
            .await
            .map_err(|error| error.to_string())
    }

    /// Ask the agent to stop work it left running behind its turns. `false`
    /// is the agent declining: it does not know the task, or it has ended.
    pub async fn stop_task(&self, connection_id: &str, task: &str) -> Result<bool, String> {
        self.state.connection_manager.stop_async_task(connection_id, task).await.map_err(|error| error.to_string())
    }

    pub async fn respond_permission(&self, connection_id: &str, request_id: &str, option_id: &str) -> Result<(), String> {
        self.state
            .connection_manager
            .respond_permission(connection_id, request_id, option_id)
            .await
            .map_err(|error| error.to_string())
    }

    /// Another subscription to the core's events (the first is taken by the
    /// window). For what has a stream of its own to follow, like a terminal.
    pub fn subscribe(&self) -> broadcast::Receiver<WebEvent> {
        self.state.event_broadcaster.subscribe()
    }

    /// Start a shell in `working_dir` (`shell` when given, else the one set
    /// in the terminal settings, else the user's own), as the web handler
    /// `terminal_spawn` does. Returns the terminal's id; its output comes on
    /// the events of [`terminal_channels`].
    pub fn terminal_open(&self, working_dir: String, shell: Option<String>) -> Result<String, String> {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = format!("native-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let state = &self.state;
        // The shell is found again by this, to hang up everything in its
        // terminal when the terminal is closed (see `end_terminal_session`).
        let marker = std::collections::HashMap::from([(TERMINAL_MARKER.to_string(), id.clone())]);
        // Without one asked for, the one the settings name; without that, the system's.
        let shell = shell.or_else(|| self.default_shell.lock().ok().and_then(|stored| stored.clone()));
        native_api::spawn_terminal(&state.terminal_manager, &state.emitter, &state.data_dir, id, working_dir, shell, marker)
    }

    /// The shell the settings name for new terminals (`None`: the system's
    /// own), and what a terminal opened now would start.
    pub async fn terminal_shell(&self) -> (Option<String>, String) {
        let stored = native_api::load_terminal_settings(&self.state.db.conn).await.ok().and_then(|settings| settings.default_shell);
        let effective = native_api::effective_terminal_shell(stored.as_deref());
        (stored, effective)
    }

    /// Name the shell for new terminals, by path or by a name on the search
    /// path; `None` goes back to the system's own. What else is stored with
    /// it is kept. Terminals that are open keep their shell.
    pub async fn set_terminal_shell(&self, shell: Option<String>) -> Result<(Option<String>, String), String> {
        let state = &self.state;
        let mut settings = native_api::load_terminal_settings(&state.db.conn).await.map_err(|error| error.to_string())?;
        settings.default_shell = shell;
        let stored = native_api::set_terminal_settings(&state.db.conn, &state.connection_manager, &state.emitter, settings)
            .await
            .map_err(|error| error.to_string())?
            .default_shell;
        if let Ok(mut kept) = self.default_shell.lock() {
            *kept = stored.clone();
        }
        let effective = native_api::effective_terminal_shell(stored.as_deref());
        Ok((stored, effective))
    }

    /// The proxy the app's own requests and the agents it starts go
    /// through: whether it is on, its address, and the hosts that go
    /// around it (comma-separated).
    pub async fn proxy(&self) -> Result<crate::proxy::Proxy, String> {
        let stored = native_api::load_proxy_settings(&self.state.db.conn).await.map_err(words!())?;
        Ok(crate::proxy::Proxy { enabled: stored.enabled, address: stored.proxy_url.unwrap_or_default(), around: stored.no_proxy.unwrap_or_default() })
    }

    /// Store the proxy and put it into this process's environment, which
    /// every agent started from now on inherits. Returns it as the core
    /// keeps it (an address gets its scheme, the list loses its spaces).
    pub async fn set_proxy(&self, proxy: crate::proxy::Proxy) -> Result<crate::proxy::Proxy, String> {
        let wanted = codeg_lib::models::system::SystemProxySettings {
            enabled: proxy.enabled,
            proxy_url: Some(proxy.address).filter(|address| !address.trim().is_empty()),
            no_proxy: Some(proxy.around).filter(|around| !around.trim().is_empty()),
        };
        let stored = native_api::set_proxy_settings(&self.state.db.conn, wanted).await.map_err(words!())?;
        Ok(crate::proxy::Proxy { enabled: stored.enabled, address: stored.proxy_url.unwrap_or_default(), around: stored.no_proxy.unwrap_or_default() })
    }

    /// Whether `path` (or a name looked up on the search path) is a program here.
    pub fn shell_exists(&self, path: &str) -> bool {
        native_api::terminal_shell_exists(path)
    }

    /// The way to a terminal's keyboard and size: what is sent arrives in
    /// the order it was sent. Dropping it ends the terminal.
    pub fn terminal_control(&self, id: &str) -> TerminalControl {
        let (send, commands) = std::sync::mpsc::channel::<TerminalCommand>();
        let (manager, id) = (self.state.terminal_manager.clone_ref(), id.to_string());
        // A thread, not a task: writing to a program that is not reading
        // blocks, and must not hold up anything else.
        let shells = self.terminal_shells.clone();
        let _ = std::thread::Builder::new().name("terminal-input".into()).spawn(move || {
            // The shell carries its marker once it has replaced the copy of
            // this process it started as: a moment after the core returns.
            let found = (0..100).find_map(|_| {
                terminal_shell(&id).or_else(|| {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    None
                })
            });
            if let (Some(shell), Ok(mut shells)) = (found, shells.lock()) {
                shells.insert(id.clone(), shell);
            }
            for command in commands {
                let _ = match command {
                    TerminalCommand::Write(bytes) => manager.write(&id, &bytes),
                    TerminalCommand::Resize(cols, rows) => manager.resize(&id, cols, rows),
                };
            }
            let _ = manager.kill(&id);
            let shell = shells.lock().ok().and_then(|mut shells| shells.remove(&id));
            if let Some(shell) = shell {
                end_terminal_session(shell);
            }
        });
        TerminalControl(send)
    }

    /// What the terminal has written so far, and the count of its last
    /// piece: for catching up after output was missed.
    pub fn terminal_snapshot(&self, id: &str) -> (String, u64) {
        let snapshot = self.state.terminal_manager.snapshot(id);
        (snapshot.data, snapshot.seq)
    }

    /// The files that differ from the last commit in the repository at
    /// `root`, as `(status, path)`: git's own short status.
    pub async fn git_changes(&self, root: String) -> Result<Vec<(String, String)>, GitError> {
        codeg_lib::commands::folders::git_status(root, Some(true))
            .await
            .map(|entries| entries.into_iter().map(|entry| (entry.status.trim().to_string(), entry.file)).collect())
            // The error's code is of a type in a private module of the
            // core: it can be looked at, not named. A test holds this to
            // what the core calls it.
            .map_err(|error| match format!("{:?}", error.code).as_str() {
                "NotAGitRepository" => GitError::NotARepository,
                _ => GitError::Other(error.to_string()),
            })
    }

    /// The change to one file since the last commit, as a unified diff.
    pub async fn git_diff(&self, root: String, file: String) -> Result<String, String> {
        codeg_lib::commands::folders::git_diff(root, Some(file)).await.map_err(words!())
    }

    /// Commit `files` of the repository at `root` with `message`. Returns
    /// how many files went into the commit.
    pub async fn git_commit(&self, root: String, folder_id: Option<i32>, message: String, files: Vec<String>) -> Result<usize, String> {
        let state = &self.state;
        native_api::git_commit(&state.emitter, &state.db.conn, folder_id, &root, &message, &files)
            .await
            .map_err(|error| error.to_string())
    }

    /// The branch checked out in the repository at `root` (`None` on a
    /// detached head), and its local branches.
    pub async fn git_branches(&self, root: String) -> Result<(Option<String>, Vec<String>), String> {
        let current = codeg_lib::commands::folders::get_git_branch(root.clone()).await.map_err(words!())?;
        let all = codeg_lib::commands::folders::git_list_branches(root).await.map_err(words!())?;
        Ok((current, all))
    }

    /// Check out another branch.
    pub async fn git_checkout(&self, root: String, branch: String) -> Result<(), String> {
        codeg_lib::commands::folders::git_checkout(root, branch).await.map_err(words!())
    }

    /// Make a branch from what is checked out, and check it out.
    pub async fn git_new_branch(&self, root: String, name: String) -> Result<(), String> {
        codeg_lib::commands::folders::git_new_branch(root, name, None).await.map_err(words!())
    }

    /// What is put by in the repository: `(its name to git, what it says)`,
    /// the last put by first; the files left in conflict, if any are; and
    /// what it is that stopped on them.
    pub async fn git_put_by(&self, root: String) -> (Vec<(String, String)>, Vec<String>, Option<Underway>) {
        let stashes = codeg_lib::commands::folders::git_stash_list(root.clone())
            .await
            .map(|entries| entries.into_iter().map(|entry| (entry.ref_name, entry.message)).collect())
            .unwrap_or_default();
        let conflicts = codeg_lib::commands::folders::git_list_conflicts(root.clone()).await.unwrap_or_default();
        (stashes, conflicts, underway(&root).await)
    }

    /// Replay the checked-out branch's own commits on top of `branch`.
    /// Returns the files left in conflict, if it stopped on any.
    pub async fn git_rebase(&self, root: String, branch: String) -> Result<Vec<String>, String> {
        codeg_lib::commands::folders::git_rebase(root, branch)
            .await
            .map(|rebased| rebased.conflict.map(|conflict| conflict.conflicted_files).unwrap_or_default())
            .map_err(words!())
    }

    /// Give up what stopped on conflicts, or with `finish` carry it through
    /// (every conflict has to be settled first).
    pub async fn git_end(&self, root: String, what: Underway, finish: bool) -> Result<(), String> {
        let done = match finish {
            true => codeg_lib::commands::folders::git_continue_operation(root, what.name().into()).await,
            false => codeg_lib::commands::folders::git_abort_operation(root, what.name().into()).await,
        };
        done.map_err(words!())
    }

    /// The two sides of a file in conflict: what the checked-out side has,
    /// and what is coming in.
    pub async fn git_conflict_sides(&self, root: String, file: String) -> Result<(String, String), String> {
        codeg_lib::commands::folders::git_conflict_file_versions(root, file).await.map(|versions| (versions.ours, versions.theirs)).map_err(words!())
    }

    /// Settle a file in conflict: this is its content, and git is told so.
    pub async fn git_resolve(&self, root: String, file: String, content: String) -> Result<(), String> {
        codeg_lib::commands::folders::git_resolve_conflict(root, file, content).await.map_err(words!())
    }

    /// Put the changes by, leaving the files as the last commit has them.
    pub async fn git_stash(&self, root: String) -> Result<(), String> {
        codeg_lib::commands::folders::git_stash_push(root, None, false).await.map(drop).map_err(words!())
    }

    /// Bring back what was put by under `name`: taken off the pile
    /// (`keep` false), or left on it; or with `drop`, thrown away unused.
    pub async fn git_unstash(&self, root: String, name: String, keep: bool, drop_it: bool) -> Result<(), String> {
        use codeg_lib::commands::folders::{git_stash_apply, git_stash_drop, git_stash_pop};
        let done = match (drop_it, keep) {
            (true, _) => git_stash_drop(root, name).await,
            (false, true) => git_stash_apply(root, name).await,
            (false, false) => git_stash_pop(root, Some(name)).await,
        };
        done.map(drop).map_err(words!())
    }

    /// Merge a branch into the one checked out. Returns how many commits
    /// that brought, and the files left in conflict.
    pub async fn git_merge(&self, root: String, branch: String) -> Result<(usize, Vec<String>), String> {
        codeg_lib::commands::folders::git_merge(root, branch)
            .await
            .map(|merged| (merged.merged_commits, merged.conflict.map(|conflict| conflict.conflicted_files).unwrap_or_default()))
            .map_err(words!())
    }

    /// Delete a local branch; with `force`, even one whose commits are
    /// nowhere else.
    pub async fn git_delete_branch(&self, root: String, branch: String, force: bool) -> Result<(), String> {
        codeg_lib::commands::folders::git_delete_branch(root, branch, force).await.map(drop).map_err(words!())
    }

    /// The repository's remotes: `(name, where it fetches from)`.
    pub async fn git_remotes(&self, root: String) -> Result<Vec<(String, String)>, String> {
        codeg_lib::commands::folders::git_list_remotes(root)
            .await
            .map(|remotes| remotes.into_iter().map(|remote| (remote.name, remote.url)).collect())
            .map_err(words!())
    }

    /// Point the remote `name` at `url`: added when there is none of that
    /// name, given the new address when there is.
    pub async fn git_set_remote(&self, root: String, name: String, url: String) -> Result<(), String> {
        use codeg_lib::commands::folders;
        let known = folders::git_list_remotes(root.clone()).await.map_err(words!())?.iter().any(|remote| remote.name == name);
        if known { folders::git_set_remote_url(root, name, url).await } else { folders::git_add_remote(root, name, url).await }.map_err(words!())
    }

    pub async fn git_remove_remote(&self, root: String, name: String) -> Result<(), String> {
        codeg_lib::commands::folders::git_remove_remote(root, name).await.map_err(words!())
    }

    /// Clone the repository at `url` into the directory `target`, which
    /// must not exist or be empty.
    ///
    /// With `credentials` (here and in the three calls below) those are
    /// used for this one call, in place of whatever account is stored. A
    /// failure says whether the server wanted to know who was asking.
    pub async fn git_clone(&self, url: String, target: String, credentials: Option<Credentials>) -> Result<(), Refused> {
        native_api::git_clone(&url, &target, credentials.map(Into::into), &self.state.db, &self.state.data_dir).await.map_err(refused!())
    }

    /// Fetch every remote.
    pub async fn git_fetch(&self, root: String, credentials: Option<Credentials>) -> Result<(), Refused> {
        native_api::git_fetch(&root, credentials.map(Into::into), &self.state.db, &self.state.data_dir).await.map(|_| ()).map_err(refused!())
    }

    /// Bring the checked-out branch up to its upstream. Returns how many
    /// files changed, and the files left in conflict.
    pub async fn git_pull(&self, root: String, credentials: Option<Credentials>) -> Result<(usize, Vec<String>), Refused> {
        native_api::git_pull(&root, credentials.map(Into::into), &self.state.db, &self.state.data_dir).await.map_err(refused!())
    }

    /// Push the checked-out branch. Returns how many commits went, and
    /// whether this push set up the branch it tracks.
    pub async fn git_push(&self, root: String, folder_id: Option<i32>, credentials: Option<Credentials>) -> Result<(usize, bool), Refused> {
        let state = &self.state;
        native_api::git_push(&state.data_dir, &state.emitter, folder_id, &root, credentials.map(Into::into), &state.db).await.map_err(refused!())
    }

    /// The server the repository at `root` fetches from and pushes to
    /// (its `origin`, or failing that the first remote it has), as an
    /// account for it is filed. `None` when it has none over HTTP.
    pub async fn remote_server(&self, root: String) -> Option<String> {
        let remotes = self.git_remotes(root).await.ok()?;
        let (_, address) = remotes.iter().find(|(name, _)| name == "origin").or(remotes.first())?;
        crate::credentials::server_of(address)
    }

    /// The last commits of the branch checked out in the repository at
    /// `root`, newest first.
    pub async fn git_log(&self, root: String, limit: u32) -> Result<Vec<crate::gitlog::Commit>, GitError> {
        codeg_lib::commands::folders::git_log(root, Some(limit), None, None, None, None, None, Some(false))
            .await
            .map(|log| {
                log.entries
                    .into_iter()
                    .map(|entry| crate::gitlog::Commit {
                        hash: entry.hash,
                        full: entry.full_hash,
                        author: entry.author,
                        date: entry.date,
                        message: entry.message,
                        // Without a branch it tracks there is no saying.
                        pushed: entry.pushed.filter(|_| log.has_upstream),
                    })
                    .collect()
            })
            .map_err(|error| match format!("{:?}", error.code).as_str() {
                "NotAGitRepository" => GitError::NotARepository,
                _ => GitError::Other(error.to_string()),
            })
    }

    /// The files a commit changed, with how many lines it added to and
    /// took from each.
    pub async fn git_commit_files(&self, root: String, commit: String) -> Result<Vec<crate::gitlog::FileChange>, String> {
        codeg_lib::commands::folders::git_commit_files(root, commit)
            .await
            .map(|files| {
                files
                    .into_iter()
                    .map(|file| crate::gitlog::FileChange { status: file.status, path: file.path, added: file.additions, removed: file.deletions })
                    .collect()
            })
            .map_err(|error| error.to_string())
    }

    /// What a commit changed in one file, as a unified diff.
    pub async fn git_show(&self, root: String, commit: String, file: String) -> Result<String, String> {
        codeg_lib::commands::folders::git_show_diff(root, commit, Some(file)).await.map_err(words!())
    }

    /// Put one file back to what the last commit has. What was changed in
    /// it is lost.
    pub async fn git_rollback(&self, root: String, file: String) -> Result<(), String> {
        codeg_lib::commands::folders::git_rollback_file(root, file).await.map_err(words!())
    }

    /// Every file and directory under `root` that a search of the folder
    /// should find, as paths from `root`: what its ignore files leave out
    /// (`node_modules`, `target`, …) is left out. Directories end in `/`.
    pub async fn workspace_files(&self, root: String) -> Result<Vec<String>, String> {
        use codeg_lib::commands::folders::WorkspaceEntryKind;
        codeg_lib::commands::folders::list_workspace_files(root)
            .await
            .map(|entries| {
                entries
                    .into_iter()
                    .map(|entry| match entry.kind {
                        WorkspaceEntryKind::Dir => format!("{}/", entry.path),
                        WorkspaceEntryKind::File => entry.path,
                    })
                    .collect()
            })
            .map_err(|error| error.to_string())
    }

    /// What is directly in the directory at `dir`, as `(name, is a
    /// directory)`, in the core's order and without what the core leaves
    /// out of its file tree (`.git` and the like). A link to a directory
    /// counts as a directory.
    pub async fn directory(&self, dir: String) -> Result<Vec<(String, bool)>, String> {
        use codeg_lib::commands::folders::FileTreeNode;
        codeg_lib::commands::folders::get_file_tree(dir, Some(1))
            .await
            .map(|nodes| {
                nodes
                    .into_iter()
                    .map(|node| match node {
                        FileTreeNode::File { name, .. } => (name, false),
                        FileTreeNode::Dir { name, .. } => (name, true),
                    })
                    .collect()
            })
            .map_err(|error| error.to_string())
    }

    /// The text of the file at `path` under `root`. The core refuses what
    /// is not text and what leaves the folder.
    pub async fn file_text(&self, root: String, path: String) -> Result<String, String> {
        codeg_lib::commands::folders::read_file_preview(root, path)
            .await
            .map(|preview| preview.content)
            .map_err(|error| error.to_string())
    }

    /// Make an empty file or a directory called `name` in `parent` (a
    /// directory of the folder, or a file, whose directory is then meant).
    /// Returns its path from the folder's root.
    pub async fn create_entry(&self, root: String, parent: String, name: String, dir: bool) -> Result<String, String> {
        let kind = if dir { "dir" } else { "file" };
        codeg_lib::commands::folders::create_file_tree_entry(root, parent, name, kind.to_string()).await.map_err(words!())
    }

    /// Give a file or directory another name, where it is. Returns its new path.
    pub async fn rename_entry(&self, root: String, path: String, name: String) -> Result<String, String> {
        codeg_lib::commands::folders::rename_file_tree_entry(root, path, name).await.map_err(words!())
    }

    /// Delete a file, or a directory with everything in it. Not to the
    /// wastebasket: it is gone.
    pub async fn delete_entry(&self, root: String, path: String) -> Result<(), String> {
        codeg_lib::commands::folders::delete_file_tree_entry(root, path).await.map_err(words!())
    }

    /// What the sessions cost over `range`, from the core's table of it.
    pub async fn usage_report(&self, range: crate::usage::Range) -> Result<crate::usage::Report, String> {
        use codeg_lib::models::token_usage::{TokenUsageBreakdownItem, TokenUsageFilter};
        use crate::usage::{Costly, Point, Range, Report, Share};
        let conn = &self.state.db.conn;
        let now = chrono::Utc::now();
        let offset = chrono::Local::now().offset().local_minus_utc() / 60;
        let filter = TokenUsageFilter {
            start: match range {
                Range::Days(days) => Some(now - chrono::Duration::days(i64::from(days))),
                Range::All => None,
            },
            end: Some(now),
            tz_offset_minutes: offset,
            ..Default::default()
        };
        let report = codeg_lib::commands::token_usage::token_usage_report_core(conn, filter).await.map_err(words!())?;
        let status = codeg_lib::commands::token_usage::token_usage_status_core(conn).await.ok();
        let shares = |items: Vec<TokenUsageBreakdownItem>| -> Vec<Share> {
            items.into_iter().map(|item| Share { label: item.label, tokens: item.total_tokens, conversations: item.conversation_count }).collect()
        };
        // An agent by the name it is shown under, not the one it is stored under.
        let shown = |agent: &str| AgentType::from_wire(agent).map_or_else(|| agent.to_string(), |agent| agent.to_string());
        let totals = report.totals;
        Ok(Report {
            tokens: [totals.input_tokens, totals.output_tokens, totals.cache_read_tokens, totals.cache_creation_tokens],
            total: totals.total_tokens,
            turns: totals.turn_count,
            conversations: totals.conversation_count,
            active_days: totals.active_days,
            took_ms: totals.duration_ms,
            trend: report.series.into_iter().map(|point| Point { label: point.bucket_key, tokens: point.total_tokens }).collect(),
            by_agent: shares(report.by_agent).into_iter().map(|share| Share { label: shown(&share.label), ..share }).collect(),
            by_model: shares(report.by_model),
            by_folder: shares(report.by_folder),
            costly: report
                .top_conversations
                .into_iter()
                .map(|item| Costly { conversation: item.conversation_id, title: item.title, agent: shown(&item.agent_type), tokens: item.total_tokens })
                .collect(),
            counted_at: status.and_then(|status| status.last_synced_at),
        })
    }

    /// Bring the core's table of what sessions cost up to date: reads the
    /// agents' session records for the conversations that moved since.
    /// Returns how many were counted, and how many could not be read.
    pub async fn usage_count(&self) -> Result<(u32, u32), String> {
        use codeg_lib::commands::token_usage::{token_usage_sync_core, TokenUsageSyncMode};
        token_usage_sync_core(&self.state.db.conn, &self.state.emitter, TokenUsageSyncMode::Incremental)
            .await
            .map(|result| (result.synced, result.failed))
            .map_err(words!())
    }

    /// The MCP servers in the agents' own configuration files, the agents
    /// whose file could not be read (and why), and the agents a server can
    /// be given to: `(the core's name for it, the name it is shown under)`.
    pub async fn mcp_servers(&self) -> (Vec<crate::mcp::Server>, Vec<(String, String)>, Vec<(String, String)>) {
        use codeg_lib::commands::mcp::McpAppType;
        let wire = |app: &McpAppType| serde_json::to_value(app).ok().and_then(|value| value.as_str().map(str::to_string)).unwrap_or_default();
        let shown = |name: &str| AgentType::from_wire(name).map_or_else(|| name.to_string(), |agent| agent.to_string());
        let scan = codeg_lib::commands::mcp::mcp_scan_local().await;
        let servers = scan
            .servers
            .into_iter()
            .map(|server| crate::mcp::Server { id: server.id, spec: server.spec, apps: server.apps.iter().map(wire).collect() })
            .collect();
        let unreadable = scan.warnings.into_iter().map(|warning| (shown(&wire(&warning.app)), warning.message)).collect();
        // Every agent the core can write a server for, in the order new conversations offer agents in.
        let apps = self
            .agents()
            .into_iter()
            .map(|agent| agent.as_wire().to_string())
            .filter(|name| serde_json::from_value::<McpAppType>(serde_json::Value::String(name.clone())).is_ok())
            .map(|name| (name.clone(), shown(&name)))
            .collect();
        (servers, unreadable, apps)
    }

    /// Say which agents have a server: it is written into the files of
    /// those named and taken out of the others'.
    pub async fn mcp_set_apps(&self, id: String, apps: Vec<String>) -> Result<(), String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::mcp::mcp_set_server_apps(id, mcp_apps(apps)?).await.map(drop).map_err(words!())
    }

    /// Write a server into the files of the agents named, as given.
    pub async fn mcp_upsert(&self, id: String, spec: serde_json::Value, apps: Vec<String>) -> Result<(), String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::mcp::mcp_upsert_local_server(id, spec, mcp_apps(apps)?).await.map(drop).map_err(words!())
    }

    /// Take a server out of every agent's file.
    pub async fn mcp_remove(&self, id: String) -> Result<(), String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::mcp::mcp_remove_server(id, None).await.map(drop).map_err(words!())
    }

    /// How much the log records, and whether that is set from outside
    /// (the environment), where it cannot be changed from here.
    pub async fn log_level(&self) -> Result<(codeg_lib::logging::LogLevel, bool), String> {
        codeg_lib::commands::logging::get_log_settings_core(&self.state.db.conn)
            .await
            .map(|settings| (settings.level, settings.env_locked))
            .map_err(|error| error.to_string())
    }

    /// Record at this level from now on. What is set for single modules stays.
    pub async fn set_log_level(&self, level: codeg_lib::logging::LogLevel) -> Result<(), String> {
        let conn = &self.state.db.conn;
        let targets = codeg_lib::commands::logging::get_log_settings_core(conn).await.map(|settings| settings.targets).unwrap_or_default();
        codeg_lib::commands::logging::set_log_settings_core(conn, codeg_lib::logging::LogSettings { level, targets }, &self.state.emitter)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// The latest of the log held in memory (at least `at_least` grave),
    /// the log files with their sizes, newest first, and the directory
    /// they are in.
    pub fn recent_logs(&self, limit: usize, at_least: Option<codeg_lib::logging::LogLevel>) -> (Vec<crate::logs::Line>, Vec<(String, u64)>, String) {
        let lines = codeg_lib::commands::logging::get_recent_logs_core(limit, at_least, None)
            .into_iter()
            .map(|record| crate::logs::Line {
                at_ms: record.timestamp_ms,
                level: record.level.into(),
                target: record.target.into(),
                message: record.message.into(),
            })
            .collect();
        let files = codeg_lib::commands::logging::list_log_files_core().into_iter().map(|file| (file.name, file.size_bytes)).collect();
        // Where they are: said, not made. (Only opening it makes it.)
        let directory = codeg_lib::paths::codeg_logs_root().to_string_lossy().into_owned();
        (lines, files, directory)
    }

    /// The directory the log files are in, made if it is not there: for
    /// opening it in the file manager.
    pub fn logs_directory(&self) -> Result<String, String> {
        codeg_lib::commands::logging::open_logs_dir_core().map_err(|error| error.to_string())
    }

    /// The quick messages, in the order they are kept in.
    pub async fn quick_messages(&self) -> Result<Vec<crate::quick::Quick>, String> {
        codeg_lib::db::service::quick_message_service::list(&self.state.db.conn)
            .await
            .map(|items| items.into_iter().map(|item| crate::quick::Quick { id: item.id, title: item.title, content: item.content }).collect())
            .map_err(|error| error.to_string())
    }

    /// Keep a new quick message. Returns its id.
    pub async fn quick_create(&self, title: String, content: String) -> Result<i32, String> {
        codeg_lib::db::service::quick_message_service::create(&self.state.db.conn, &title, &content)
            .await
            .map(|item| item.id)
            .map_err(|error| error.to_string())
    }

    pub async fn quick_update(&self, id: i32, title: String, content: String) -> Result<(), String> {
        codeg_lib::db::service::quick_message_service::update(&self.state.db.conn, id, Some(title), Some(content))
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    pub async fn quick_delete(&self, id: i32) -> Result<(), String> {
        codeg_lib::db::service::quick_message_service::delete(&self.state.db.conn, id).await.map_err(|error| error.to_string())
    }

    /// Open a file or directory in Visual Studio Code, where the core finds one.
    pub async fn open_in_code(&self, path: String) -> Result<(), String> {
        codeg_lib::commands::open_in::open_in_code_core(path).await.map_err(words!())
    }

    /// A file's text for editing, with what the core needs back to tell
    /// whether the file changed meanwhile, and how its lines end.
    pub async fn file_for_edit(&self, root: String, path: String) -> Result<FileForEdit, String> {
        codeg_lib::commands::folders::read_file_for_edit(root, path)
            .await
            .map(|file| FileForEdit { text: file.content, etag: file.etag, readonly: file.readonly, crlf: file.line_ending == "crlf" })
            .map_err(|error| error.to_string())
    }

    /// Write a file. With `expected`, only if the file is still what was
    /// read under that tag. Returns the tag of what is there now.
    pub async fn save_file(&self, root: String, path: String, text: String, expected: Option<String>) -> Result<String, SaveError> {
        codeg_lib::commands::folders::save_file_content(root, path, text, expected).await.map(|saved| saved.etag).map_err(|error| {
            let said = error.to_string();
            // The core has no code of its own for this one.
            match said.contains("changed on disk") {
                true => SaveError::ChangedOnDisk,
                false => SaveError::Other(said),
            }
        })
    }

    /// Add the directory at `path` to the folders conversations are started
    /// in, or bring it back if it was there. Returns the folder's id.
    pub async fn open_folder(&self, path: String) -> Result<i32, String> {
        codeg_lib::commands::folders::open_folder_core(&self.state.db, path)
            .await
            .map(|folder| folder.id)
            .map_err(|error| error.to_string())
    }

    pub async fn rename_conversation(&self, id: i32, title: String) -> Result<(), String> {
        let state = &self.state;
        native_api::rename_conversation(&state.db.conn, &state.emitter, &state.chat_channel_manager, id, title)
            .await
            .map_err(|error| error.to_string())
    }

    /// The commands kept for a folder, to be run in a terminal there:
    /// `(id, name, command line)`, in their own order.
    pub async fn folder_commands(&self, folder: i32) -> Result<Vec<(i32, String, String)>, String> {
        codeg_lib::db::service::folder_command_service::list_by_folder(&self.state.db.conn, folder)
            .await
            .map(|commands| commands.into_iter().map(|command| (command.id, command.name, command.command)).collect())
            .map_err(|error| error.to_string())
    }

    pub async fn add_folder_command(&self, folder: i32, name: String, command: String) -> Result<(), String> {
        codeg_lib::db::service::folder_command_service::create(&self.state.db.conn, folder, &name, &command)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    pub async fn delete_folder_command(&self, id: i32) -> Result<(), String> {
        codeg_lib::db::service::folder_command_service::delete(&self.state.db.conn, id).await.map_err(|error| error.to_string())
    }

    /// Start a conversation that belongs to no folder: the core gives it a
    /// directory of its own to work in, and a hidden folder row for that.
    /// Returns the conversation's id.
    pub async fn new_chat(&self, agent: AgentType) -> Result<i32, String> {
        codeg_lib::commands::conversations::create_chat_conversation_core(&self.state.db.conn, &self.state.data_dir, agent, None, None)
            .await
            .map(|made| made.conversation_id)
            .map_err(|error| error.to_string())
    }

    /// Make a tag any conversation can be given. Returns its id.
    pub async fn create_tag(&self, name: String, colour: String) -> Result<i32, String> {
        codeg_lib::commands::conversation_tags::create_conversation_tag_core(&self.state.emitter, &self.state.db, None, name, colour)
            .await
            .map(|tag| tag.id)
            .map_err(|error| error.to_string())
    }

    /// Delete a tag: it comes off every conversation that has it.
    pub async fn delete_tag(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::conversation_tags::delete_conversation_tag_core(&self.state.emitter, &self.state.db, id)
            .await
            .map_err(|error| error.to_string())
    }

    /// Give a conversation a tag, or take it off it.
    pub async fn set_tag(&self, conversation: i32, tag: i32, on: bool) -> Result<(), String> {
        let (add, remove) = if on { (vec![tag], vec![]) } else { (vec![], vec![tag]) };
        codeg_lib::commands::conversation_tags::update_conversation_tags_core(&self.state.emitter, &self.state.db, conversation, add, remove)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Say where a conversation stands: `completed`, `pending_review`, ….
    pub async fn set_conversation_status(&self, id: i32, status: &str) -> Result<(), String> {
        codeg_lib::commands::conversations::update_conversation_status_core(&self.state.db.conn, id, status.to_string())
            .await
            .map_err(|error| error.to_string())
    }

    // ---- the arrangement of the list ---------------------------------------

    /// Make a group for folders to be gathered into. It goes after everything.
    pub async fn create_folder_group(&self, name: String) -> Result<i32, String> {
        codeg_lib::commands::folders::create_folder_group_core(&self.state.emitter, &self.state.db, name, None)
            .await
            .map(|group| group.id)
            .map_err(|error| error.to_string())
    }

    /// Give a group another name, another colour, or both.
    pub async fn update_folder_group(&self, id: i32, name: Option<String>, colour: Option<String>) -> Result<(), String> {
        codeg_lib::commands::folders::update_folder_group_core(&self.state.emitter, &self.state.db, id, name, colour)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Remove a group. Its folders stay on the list, outside any group.
    pub async fn delete_folder_group(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::folders::delete_folder_group_core(&self.state.emitter, &self.state.db, id).await.map_err(|error| error.to_string())
    }

    /// Put a folder in a group, at its end, or with `None` outside any.
    pub async fn set_folder_group(&self, folder: i32, group: Option<i32>) -> Result<(), String> {
        codeg_lib::commands::folders::set_folder_group_core(&self.state.emitter, &self.state.db, folder, group).await.map_err(|error| error.to_string())
    }

    /// The colour a folder's name is drawn in: one of the core's names for
    /// them, or `inherit` for none of its own.
    pub async fn set_folder_colour(&self, folder: i32, colour: String) -> Result<(), String> {
        codeg_lib::commands::folders::update_folder_color_core(&self.state.db, folder, colour).await.map(drop).map_err(|error| error.to_string())
    }

    /// Write down the whole order of the list, as [`crate::groups::entries`] gives it.
    pub async fn arrange_folders(&self, entries: Vec<codeg_lib::models::folder::SidebarLayoutEntry>) -> Result<(), String> {
        codeg_lib::commands::folders::apply_sidebar_layout_core(&self.state.emitter, &self.state.db, entries).await.map_err(|error| error.to_string())
    }

    /// The name a folder goes by in the list, beside its own; `None` or
    /// an empty one takes it away.
    pub async fn set_folder_alias(&self, id: i32, alias: Option<String>) -> Result<(), String> {
        codeg_lib::commands::folders::update_folder_alias_core(&self.state.db, id, alias).await.map(drop).map_err(|error| error.to_string())
    }

    /// The agent a new conversation in the folder starts with.
    pub async fn set_folder_default_agent(&self, id: i32, agent: Option<AgentType>) -> Result<(), String> {
        codeg_lib::commands::folders::update_folder_default_agent_core(&self.state.emitter, &self.state.db, id, agent)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Take a folder off the list. Its conversations are kept, and are back
    /// when the folder is opened again; the tabs stored for it are not.
    pub async fn remove_folder(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::folders::remove_folder_from_workspace_core(&self.state.emitter, &self.state.db, id)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn pin_conversation(&self, id: i32, pinned: bool) -> Result<(), String> {
        native_api::pin_conversation(&self.state.db.conn, &self.state.emitter, id, pinned)
            .await
            .map_err(|error| error.to_string())
    }

    /// Delete a conversation: it leaves the list and loses its tab. The
    /// agent's own session file is not touched.
    pub async fn delete_conversation(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::conversations::delete_conversation_with_cleanup_core(
            &self.state.emitter,
            &self.state.db.conn,
            id,
        )
        .await
        .map_err(|error| error.to_string())
    }

    /// The tabs left open by the last run, and the version of that set.
    pub async fn opened_tabs(&self) -> (Vec<OpenedTab>, i64) {
        match codeg_lib::commands::conversations::list_opened_tabs_core(&self.state.db.conn).await {
            Ok(snapshot) => (snapshot.items, snapshot.version),
            Err(error) => {
                tracing::warn!("[native] the stored tabs could not be read: {error}");
                (Vec::new(), 0)
            }
        }
    }

    /// Store the tab set, if `version` is still the stored set's. Returns
    /// whether it was stored, and the version the set has now.
    pub async fn save_tabs(&self, tabs: Vec<OpenedTab>, version: i64) -> Result<(bool, i64), String> {
        let state = &self.state;
        codeg_lib::commands::conversations::save_opened_tabs_core(
            &state.db.conn,
            &state.emitter,
            tabs,
            version,
            "native".to_string(),
        )
        .await
        .map(|outcome| (outcome.accepted, outcome.version))
        .map_err(|error| match &error.detail {
            Some(detail) => format!("{error}: {detail}"),
            None => error.to_string(),
        })
    }

    /// Every agent a conversation can be started with: the built-in ones
    /// and those the user registered.
    pub fn agents(&self) -> Vec<AgentType> {
        codeg_lib::acp::registry::all_acp_agents()
    }

    /// Close every session and end its agent process, and end every
    /// terminal's shell. For shutdown. Returns how many of each there were.
    pub async fn shut_down(&self) -> (usize, usize) {
        let sessions = self.state.connection_manager.disconnect_all().await;
        // The bots stop listening with the application.
        self.state.chat_channel_manager.stop_all().await;
        let terminals = self.state.terminal_manager.kill_all();
        // The core ends the shells; what they were running goes with them here.
        let shells: Vec<i32> = self.terminal_shells.lock().map(|mut shells| shells.drain().map(|(_, pid)| pid).collect()).unwrap_or_default();
        let _ = tokio::task::spawn_blocking(move || shells.into_iter().for_each(end_terminal_session)).await;
        (sessions, terminals)
    }

    /// Answer the questions an agent asked through the companion, or
    /// decline them: the tool call it is held in returns.
    pub async fn answer_question(
        &self,
        connection_id: &str,
        question_id: &str,
        answer: codeg_lib::acp::question::QuestionAnswer,
    ) -> Result<(), String> {
        self.state.connection_manager.answer_question(connection_id, question_id, answer).await.map_err(|error| error.to_string())
    }

    /// Whether the session's agent was given the tool to look for notes.
    /// Settled while the session is being opened, and announced by no
    /// event: asked for once the session is up.
    pub async fn takes_notes(&self, connection_id: &str) -> bool {
        match self.state.connection_manager.get_state(connection_id).await {
            Some(session) => session.read().await.feedback_tool_available,
            None => false,
        }
    }

    /// Leave a note for the agent while it works: it gets it the next time
    /// it looks. Refused when no turn is running.
    pub async fn leave_note(&self, connection_id: &str, text: String) -> Result<(), String> {
        self.state.connection_manager.submit_feedback(connection_id, text, None).await.map(|_| ()).map_err(|error| error.to_string())
    }

    /// How the companion's service stands. The listener is really asked
    /// (one round trip on its socket), so this is not a field read.
    pub async fn companion(&self) -> Companion {
        use codeg_lib::commands::mcp_service::{codeg_mcp_service_status_core, CodegMcpServiceState, CodegMcpStatusSources};
        let state = &self.state;
        let status = codeg_mcp_service_status_core(CodegMcpStatusSources {
            broker: &state.delegation_broker,
            tokens: &state.delegation_tokens,
            feedback: &state.feedback_config,
            question: &state.question_config,
            session_info: &state.session_info_config,
            authoring: &state.chat_authoring_config,
            browser: &state.browser_tools_config,
            computer: &state.computer_tools_config,
        })
        .await;
        Companion {
            // The core names a dead listener first, as the one thing it can
            // mend. With no program on disk there is no listener to mend
            // (none is started here without it), so that is what is said.
            state: match status.state {
                _ if status.binary_path.is_none() => CompanionState::Missing,
                CodegMcpServiceState::Running => CompanionState::Running,
                CodegMcpServiceState::Stopped => CompanionState::Stopped,
                CodegMcpServiceState::Disabled => CompanionState::Disabled,
                CodegMcpServiceState::Unavailable => CompanionState::Missing,
            },
            socket: status.socket_path,
            program: status.binary_path,
            sessions: status.session_count,
            delegations: status.active_delegations,
            depth_limit: status.depth_limit,
            last_error: status.last_error,
            can_start: status.can_start,
        }
    }

    /// Start the listener again when it has stopped.
    pub async fn start_companion(&self) -> Result<(), String> {
        codeg_lib::commands::mcp_service::start_codeg_mcp_service_core().await.map_err(words!())
    }

    /// Which groups of the companion's tools agents are given.
    pub async fn tool_groups(&self) -> crate::tools_setting::ToolGroups {
        use codeg_lib::commands::{delegation, feedback, question, session_info};
        let conn = &self.state.db.conn;
        let authoring = codeg_lib::commands::chat_authoring::load_chat_authoring_settings(conn).await;
        crate::tools_setting::ToolGroups {
            delegation: delegation::load_delegation_settings(conn).await.enabled,
            feedback: feedback::load_feedback_settings(conn).await.enabled,
            ask: question::load_question_settings(conn).await.enabled,
            sessions: session_info::load_session_info_settings(conn).await.enabled,
            automations: authoring.automations_enabled,
            taskboard: authoring.work_tasks_enabled,
        }
    }

    /// Give agents a group of the companion's tools, or stop giving it.
    /// Stored and applied by the core; a session that is open keeps what
    /// it was launched with.
    pub async fn set_tool_group(&self, group: crate::tools_setting::Group, enabled: bool) -> Result<(), String> {
        use crate::tools_setting::Group;
        use codeg_lib::commands::{delegation, feedback, question, session_info};
        let state = &self.state;
        let (conn, emitter) = (&state.db.conn, &state.emitter);
        match group {
            Group::Delegation => delegation::set_delegation_enabled_core(conn, &state.delegation_broker, emitter, enabled)
                .await
                .map(|_| ())
                .map_err(|error| error.to_string()),
            Group::Feedback => {
                feedback::set_feedback_settings_core(conn, &state.feedback_config, emitter, feedback::FeedbackSettings { enabled })
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            Group::Ask => {
                question::set_question_settings_core(conn, &state.question_config, emitter, question::QuestionSettings { enabled })
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            Group::Sessions => session_info::set_session_info_settings_core(
                conn,
                &state.session_info_config,
                emitter,
                session_info::SessionInfoSettings { enabled },
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string()),
            Group::Automations | Group::Taskboard => {
                use codeg_lib::commands::chat_authoring::{set_chat_authoring_flag_core, ChatAuthoringFlag};
                let flag = if group == Group::Automations { ChatAuthoringFlag::Automations } else { ChatAuthoringFlag::WorkTasks };
                set_chat_authoring_flag_core(conn, &state.chat_authoring_config, emitter, flag, enabled).await.map(|_| ()).map_err(|error| error.to_string())
            }
        }
    }

    /// How many tasks wait for the user: up for review, waiting for an
    /// answer, or failed.
    pub async fn tasks_waiting(&self) -> u64 {
        codeg_lib::commands::work_task::work_task_attention_count_core(&self.state.db).await.unwrap_or(0)
    }

    /// Tell the idle sweep this connection is still wanted.
    pub async fn touch(&self, connection_id: &str) -> bool {
        self.state.connection_manager.touch(connection_id).await
    }

    pub async fn disconnect(&self, connection_id: &str) {
        let _ = self.state.connection_manager.disconnect(connection_id).await;
    }

    /// Install an agent at the version the registry pins; with `replace`,
    /// in place of what is installed. Progress comes as events on
    /// [`native_api::AGENT_INSTALL_EVENT`] under `task`. Returns the version
    /// found afterwards.
    pub async fn install_agent(&self, agent: AgentType, replace: bool, task: String) -> Result<Option<String>, String> {
        if !self.may_use(agent) {
            return Err(format!("{agent} {NO_BUILT_IN_AGENTS}"));
        }
        native_api::install_agent(agent, replace, task, &self.state.db, &self.state.emitter)
            .await
            .map_err(|error| error.to_string())
    }

    /// Remove what is installed of an agent. For one installed with npm
    /// that is the global package, which other programs may be using too.
    pub async fn uninstall_agent(&self, agent: AgentType, task: String) -> Result<(), String> {
        if !self.may_use(agent) {
            return Err(format!("{agent} {NO_BUILT_IN_AGENTS}"));
        }
        native_api::uninstall_agent(agent, task, &self.state.db, &self.state.emitter)
            .await
            .map_err(|error| error.to_string())
    }

    // ---- accounts on git servers ---------------------------------------------

    /// The accounts git servers are signed in to through the application.
    /// Their tokens are not among what is returned, here or anywhere.
    pub async fn accounts(&self) -> Vec<crate::accounts::Account> {
        let stored = codeg_lib::git_credential::load_github_accounts(&self.state.db.conn).await.unwrap_or_default();
        stored
            .accounts
            .into_iter()
            .map(|account| crate::accounts::Account {
                id: account.id,
                kind: crate::accounts::Kind::of(account.provider.as_deref(), &account.server_url),
                server: account.server_url,
                username: account.username,
                scopes: account.scopes,
                default: account.is_default,
            })
            .collect()
    }

    /// Sign in to a git server: the token is tried against the server (for
    /// the kinds that have a way to try it), kept where tokens are kept,
    /// and the account listed. An account there already is, by its server
    /// and name, gets the new token. Returns the name it is listed under.
    pub async fn add_account(&self, kind: crate::accounts::Kind, server: String, username: String, token: String) -> Result<String, String> {
        use crate::accounts::Kind;
        use codeg_lib::commands::version_control as core;
        let server = match server.trim().trim_end_matches('/') {
            "" => kind.home().ok_or("a server address is needed")?.to_string(),
            given => given.to_string(),
        };
        let token = token.trim().to_string();
        if token.is_empty() {
            return Err("a token is needed".to_string());
        }
        // Tried against the server, which also says whose it is.
        let tried = match kind {
            Kind::GitHub => Some(core::validate_github_token(server.clone(), token.clone()).await),
            Kind::GitLab => Some(core::validate_gitlab_token(server.clone(), token.clone()).await),
            Kind::Gitea => Some(core::validate_gitea_token(server.clone(), token.clone()).await),
            Kind::Plain => None,
        };
        let (username, scopes, avatar) = match tried {
            Some(tried) => {
                let tried = tried.map_err(words!())?;
                if !tried.success {
                    return Err(tried.message.unwrap_or_else(|| "the server did not accept the token".to_string()));
                }
                (tried.username.unwrap_or_default(), tried.scopes, tried.avatar_url)
            }
            None => (username.trim().to_string(), Vec::new(), None),
        };
        if username.is_empty() {
            return Err("a user name is needed".to_string());
        }
        let conn = &self.state.db.conn;
        let mut stored = codeg_lib::git_credential::load_github_accounts(conn).await.unwrap_or_default();
        let known = stored.accounts.iter().position(|account| account.server_url == server && account.username == username);
        let id = match known {
            Some(at) => {
                stored.accounts[at].scopes = scopes;
                stored.accounts[at].avatar_url = avatar;
                stored.accounts[at].id.clone()
            }
            None => {
                let id = format!("{:x}-{:x}", chrono::Utc::now().timestamp_micros(), std::process::id());
                stored.accounts.push(codeg_lib::models::GitHubAccount {
                    id: id.clone(),
                    // The first for its server is the one used there.
                    is_default: !stored.accounts.iter().any(|account| account.server_url == server),
                    server_url: server,
                    username: username.clone(),
                    scopes,
                    avatar_url: avatar,
                    created_at: chrono::Utc::now().to_rfc3339(),
                    provider: kind.provider().map(str::to_string),
                });
                id
            }
        };
        core::save_account_token(id.clone(), token).await.map_err(words!())?;
        if let Err(error) = native_api::save_accounts(conn, &stored).await {
            // Not listed after all: its token is not left behind.
            let _ = core::delete_account_token(id).await;
            return Err(error.to_string());
        }
        Ok(username)
    }

    /// Sign out of an account: off the list, and its token forgotten.
    pub async fn remove_account(&self, id: String) -> Result<(), String> {
        let conn = &self.state.db.conn;
        let mut stored = codeg_lib::git_credential::load_github_accounts(conn).await.unwrap_or_default();
        let Some(at) = stored.accounts.iter().position(|account| account.id == id) else { return Ok(()) };
        let gone = stored.accounts.remove(at);
        // Another for the same server takes its place as the one used there.
        if gone.is_default {
            if let Some(next) = stored.accounts.iter_mut().find(|account| account.server_url == gone.server_url) {
                next.is_default = true;
            }
        }
        native_api::save_accounts(conn, &stored).await.map_err(|error| error.to_string())?;
        codeg_lib::commands::version_control::delete_account_token(id).await.map_err(words!())
    }

    /// Make an account the one used for its server.
    pub async fn set_default_account(&self, id: String) -> Result<(), String> {
        let conn = &self.state.db.conn;
        let mut stored = codeg_lib::git_credential::load_github_accounts(conn).await.unwrap_or_default();
        let Some(server) = stored.accounts.iter().find(|account| account.id == id).map(|account| account.server_url.clone()) else { return Ok(()) };
        for account in stored.accounts.iter_mut().filter(|account| account.server_url == server) {
            account.is_default = account.id == id;
        }
        native_api::save_accounts(conn, &stored).await.map_err(|error| error.to_string())
    }

    /// The git this machine has: its version and where it is.
    pub async fn git_found(&self) -> Option<(String, String)> {
        let found = native_api::detect_git(&self.state.db.conn).await.ok()?;
        found.installed.then(|| (found.version.unwrap_or_default(), found.path.unwrap_or_default()))
    }

    // ---- the agents' skills ------------------------------------------------------

    /// Let this core read and write the built-in agents' own files (their
    /// skills, and the MCP servers in their configuration, under the home
    /// directory) although it may not start them.
    ///
    /// For a test that has made the home directory its own: there the
    /// agents' directories are the test's, and there is something to be
    /// tested in them. A window opened in the developer's real home never
    /// says this, so nothing it does can reach the developer's skills. The
    /// program itself need not say it: [`Self::allow_built_in_agents`]
    /// covers it.
    pub fn allow_agent_files(&self) {
        self.agent_files.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn may_touch_agent_files(&self) -> Result<(), String> {
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        match self.built_in_agents.load(relaxed) || self.agent_files.load(relaxed) {
            true => Ok(()),
            false => Err("this run does not look into the agents' own directories".into()),
        }
    }

    /// The skills an agent has: its own (under the home directory), and
    /// with `workspace` those kept in that folder for it.
    pub async fn agent_skills(&self, agent: AgentType, workspace: Option<String>) -> Result<codeg_lib::acp::types::AgentSkillsListResult, String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::acp::acp_list_agent_skills(agent, workspace).await.map_err(skill_words)
    }

    /// A skill's text.
    pub async fn read_agent_skill(&self, agent: AgentType, scope: SkillScope, id: String, workspace: Option<String>) -> Result<codeg_lib::acp::types::AgentSkillContent, String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::acp::acp_read_agent_skill(agent, scope, id, workspace).await.map_err(skill_words)
    }

    /// Write a skill's text: over the one there is, or as a new one.
    pub async fn save_agent_skill(&self, agent: AgentType, scope: SkillScope, id: String, content: String, workspace: Option<String>) -> Result<codeg_lib::acp::types::AgentSkillItem, String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::acp::acp_save_agent_skill(agent, scope, id, content, workspace, None).await.map_err(skill_words)
    }

    /// Remove a skill. One that came with the agent itself is refused by the core.
    pub async fn delete_agent_skill(&self, agent: AgentType, scope: SkillScope, id: String, workspace: Option<String>) -> Result<(), String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::acp::acp_delete_agent_skill(agent, scope, id, workspace).await.map_err(skill_words)
    }

    // ---- backing up, and putting a backup back ---------------------------------

    /// Pack the application's data into one file at `dest`: the database
    /// and the application's own directories, with the agents' own sessions
    /// if asked (which reads their directories), encrypted if a passphrase
    /// is given.
    pub async fn backup_to(&self, dest: PathBuf, with_sessions: bool, passphrase: Option<String>) -> Result<(), Failure> {
        if with_sessions {
            self.may_touch_agent_files().map_err(Failure::plainly)?;
        }
        let state = &self.state;
        native_api::create_backup(&state.db, &state.data_dir, with_sessions, passphrase, &dest, &state.emitter).await.map(drop).map_err(failure!())
    }

    /// Open a backup (with its passphrase where it has one) and say what
    /// it is. Opened, it is kept ready under a name until it is laid ready
    /// to be put back, or until the application next starts.
    pub async fn backup_preview(&self, path: PathBuf, passphrase: Option<String>) -> Result<crate::backup::Preview, Failure> {
        let opened = codeg_lib::commands::backup::source::prepare_source_core(&path, &self.state.data_dir, passphrase.as_deref(), false).await.map_err(failure!())?;
        let manifest = opened.preview.manifest;
        Ok(crate::backup::Preview {
            source: opened.source_id,
            encrypted: opened.preview.encrypted,
            needs_passphrase: opened.preview.needs_passphrase,
            compatible: opened.preview.compatible,
            created: manifest.as_ref().map(|manifest| manifest.created_at.clone()),
            version: manifest.as_ref().map(|manifest| manifest.app_version.clone()),
            with_sessions: manifest.as_ref().is_some_and(|manifest| manifest.includes_external_transcripts),
        })
    }

    /// Lay an opened backup ready to take the place of what is there the
    /// next time the application starts. Nothing changes until then. The
    /// agents' sessions in it are left in the archive, or with
    /// `sessions_beside` put in a directory of their own: where, comes back.
    pub async fn stage_restore(&self, source: String, sessions_beside: bool) -> Result<Option<String>, Failure> {
        let state = &self.state;
        let staged = native_api::stage_restore(&source, sessions_beside, &state.data_dir, &state.connection_manager, &state.emitter).await.map_err(failure!())?;
        Ok(staged.restored_external_path)
    }

    /// Whether something is laid ready to take the place of the data at the next start.
    pub fn restore_pending(&self) -> bool {
        self.state.data_dir.join(codeg_lib::commands::backup::restore::PENDING_MARKER).exists()
    }

    /// Throw away what is laid ready. `false` when nothing was.
    pub fn discard_restore(&self) -> Result<bool, Failure> {
        codeg_lib::commands::backup::restore::discard_pending_restore_core(&self.state.data_dir).map_err(failure!())
    }

    /// What was there before each of the last times something was put back.
    pub fn safety_snapshots(&self) -> Vec<crate::backup::Snapshot> {
        codeg_lib::commands::backup::restore::list_safety_snapshots_core(&self.state.data_dir)
            .into_iter()
            .map(|snapshot| crate::backup::Snapshot { id: snapshot.id, created: snapshot.created_at, bytes: snapshot.size_bytes, can_go_back: snapshot.rollback_supported })
            .collect()
    }

    /// Lay a snapshot ready to take the place of what is there at the next start.
    pub fn roll_back(&self, snapshot: &str) -> Result<(), Failure> {
        codeg_lib::commands::backup::restore::rollback_to_snapshot_core(&self.state.data_dir, snapshot).map(drop).map_err(failure!())
    }

    // ---- the agents' own config files --------------------------------------------

    /// An agent's own config: its file's text, where the file is, and for
    /// Codex the two settings that have switches of their own.
    pub async fn agent_config(&self, agent: AgentType) -> Result<crate::agent_config::AgentConfig, String> {
        use crate::agent_config::{AgentConfig, Sandbox};
        self.may_touch_agent_files()?;
        let agents = native_api::list_agents(&self.state.db).await.map_err(|error| error.to_string())?;
        let info = agents.into_iter().find(|info| info.agent_type == agent).ok_or_else(|| format!("{agent} is not among the agents"))?;
        let text = match agent {
            AgentType::Codex => info.codex_config_toml,
            AgentType::Grok => info.grok_config_toml,
            AgentType::Cursor => info.cursor_cli_config_json,
            _ => info.config_json,
        };
        let sandbox = info.codex_sandbox_settings.filter(|_| agent == AgentType::Codex).map(|settings| Sandbox {
            approval: settings.approval_policy,
            mode: settings.sandbox_mode,
            network: settings.workspace_write.network_access,
        });
        let text = text.unwrap_or_default();
        let (mut sign_in, mut switches) = (None, None);
        if agent == AgentType::Codex {
            // The provider it is bound to, by name; the key in `auth.json` stays where it is.
            let provider = match info.model_provider_id {
                Some(id) => codeg_lib::commands::model_provider::list_model_providers_core(&self.state.db)
                    .await
                    .map_err(words!())?
                    .into_iter()
                    .find(|provider| provider.id == id)
                    .map(|provider| provider.name),
                None => None,
            };
            sign_in = Some(crate::agent_config::sign_in_of(info.codex_auth_json.as_deref().unwrap_or_default(), provider));
            switches = Some(crate::agent_config::switches_of(&text));
        }
        let env = (crate::agent_env::env_form(agent) || matches!(agent, AgentType::Grok | AgentType::KimiCode | AgentType::Pi | AgentType::Antigravity | AgentType::OpenClaw)).then(|| info.env.clone());
        // What pi's files say, read from the directory its runtime points at.
        let pi = match agent {
            AgentType::Pi => Some(native_api::load_pi_config(&self.state.db).await.map_err(|error| error.to_string())?),
            _ => None,
        };
        // What the core makes of Kimi's file, which is what its listing carries as Kimi's config.
        let kimi = (agent == AgentType::KimiCode).then(|| crate::kimi::managed_of(&text));
        // Hermes's: what the core makes of its two files, and its config.yaml as text.
        let hermes = (agent == AgentType::Hermes).then(|| (crate::hermes::projection_of(&text), info.hermes_config_yaml.clone().unwrap_or_default()));
        // DeepSeek's list of models, which the core reads from the harness's settings document.
        let deepseek = match agent {
            AgentType::DeepSeek => Some(tokio::task::spawn_blocking(codeg_lib::commands::deepseek_settings::load_deepseek_model_catalog_core).await.map_err(|error| error.to_string())?),
            _ => None,
        };
        // Cline's: the provider it uses as the core reads it, and each in its store as the file has it.
        let cline = (agent == AgentType::Cline).then(|| crate::cline::Stored {
            projection: crate::cline::projection_of(&text),
            providers: dirs::home_dir().and_then(|home| std::fs::read_to_string(crate::cline::providers_path(&home)).ok()).map(|file| crate::cline::providers_of(&file)).unwrap_or_default(),
        });
        // A file that is not there yet (each writes its own on first use) has nothing set.
        let grok = (agent == AgentType::Grok).then(|| info.grok_settings.unwrap_or_default());
        let cursor = (agent == AgentType::Cursor).then(|| info.cursor_settings.unwrap_or_default());
        Ok(AgentConfig { path: info.config_file_path, text, sandbox, sign_in, switches, env, grok, cursor, kimi, pi, hermes, cline, deepseek })
    }

    /// Set one of Codex's switches in its `config.toml`, as the file is on
    /// disk now. Returns how many running sessions are left on what they
    /// were started with.
    pub async fn set_codex_switch(&self, switch: crate::agent_config::Switch, on: bool) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        let agents = native_api::list_agents(&state.db).await.map_err(|error| error.to_string())?;
        let now = agents.into_iter().find(|info| info.agent_type == AgentType::Codex).and_then(|info| info.codex_config_toml).unwrap_or_default();
        let text = crate::agent_config::switched(&now, switch, on)?;
        native_api::update_agent_config(AgentType::Codex, None, None, Some(text), None, None, None, None, None, None, &state.db, &state.connection_manager, &state.data_dir, &state.emitter)
            .await
            .map_err(|error| error.to_string())
    }

    /// Write Grok's settings into its `config.toml`, merged by the core into
    /// the file as it is on disk (each one that is `None` taken out), then
    /// its environment. The file first: what it will not take fails before
    /// the key is touched.
    pub async fn set_grok(&self, structured: codeg_lib::acp::types::GrokStructuredConfig, env: BTreeMap<String, String>) -> Result<(), String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        native_api::update_agent_config(AgentType::Grok, None, None, None, None, None, None, Some(structured), None, None, &state.db, &state.connection_manager, &state.data_dir, &state.emitter)
            .await
            .map_err(|error| error.to_string())?;
        self.set_agent_env(AgentType::Grok, env).await
    }

    /// Write Cursor's sandbox and rules into its `cli-config.json`, merged by
    /// the core into the file as it is on disk. Returns how many running
    /// sessions are left on what they were started with.
    pub async fn set_cursor(&self, structured: codeg_lib::acp::types::CursorStructuredConfig) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        native_api::update_agent_config(AgentType::Cursor, None, None, None, None, None, None, None, None, Some(structured), &state.db, &state.connection_manager, &state.data_dir, &state.emitter)
            .await
            .map_err(|error| error.to_string())
    }

    /// Write Kimi Code's config and the token `kimi acp` wants, the way the
    /// core does it for its settings page. Returns how many running Kimi
    /// sessions are left on what they were started with.
    pub async fn set_kimi(&self, config: native_api::KimiConfig) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        native_api::update_kimi_config(config, &state.db, &state.connection_manager, &state.data_dir, &state.emitter).await.map_err(|error| error.to_string())
    }

    /// Write Pi's provider, model, thinking level and key, through the core.
    pub async fn set_pi(&self, config: native_api::PiConfig) -> Result<(), String> {
        self.may_touch_agent_files()?;
        native_api::update_pi_config(config, &self.state.db, &self.state.emitter).await.map_err(|error| error.to_string())
    }

    /// Whether a command for Pi is found, and what version it says it is.
    /// That runs it: only the program does.
    pub async fn check_pi_command(&self, command: String) -> Result<codeg_lib::commands::acp::PiCommandValidation, String> {
        if !self.built_in_agents.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(format!("Pi {NO_BUILT_IN_AGENTS}"));
        }
        tokio::task::spawn_blocking(move || native_api::validate_pi_command(command)).await.map_err(|error| error.to_string())
    }

    /// The directories pi has been told to trust (`true`) or not, by path.
    pub async fn pi_trust(&self) -> Result<Vec<(String, bool)>, String> {
        self.may_touch_agent_files()?;
        let entries = native_api::pi_trust_entries(&self.state.db).await.map_err(|error| error.to_string())?;
        Ok(entries.into_iter().map(|entry| (entry.path, entry.trusted)).collect())
    }

    /// Take back pi's decision about a directory.
    pub async fn revoke_pi_trust(&self, path: String) -> Result<(), String> {
        self.may_touch_agent_files()?;
        native_api::set_pi_trust(&self.state.db, path, None).await.map_err(|error| error.to_string())
    }

    /// Install pi into the global npm directory, or take it out. Only the program does.
    pub async fn install_pi(&self, install: bool) -> Result<(), String> {
        if !self.may_use(AgentType::Pi) {
            return Err(format!("Pi {NO_BUILT_IN_AGENTS}"));
        }
        let task = format!("pi-binary-{}", chrono::Utc::now().timestamp_millis());
        native_api::install_pi_binary(install, task, &self.state.emitter).await.map_err(|error| error.to_string())
    }

    /// What pi says of its models: which reason and at which levels. That
    /// runs pi: only the program does.
    pub async fn pi_catalog(&self) -> Result<codeg_lib::commands::acp::PiModelCatalog, String> {
        if !self.may_use(AgentType::Pi) {
            return Err(format!("Pi {NO_BUILT_IN_AGENTS}"));
        }
        Ok(codeg_lib::commands::acp::list_pi_model_catalog_core(&self.state.db, &self.state.data_dir).await)
    }

    /// Store Antigravity's sign-in method and its credentials, and write
    /// the method into the `settings.json` its server reads: what that came to.
    pub async fn set_antigravity(&self, env: BTreeMap<String, String>) -> Result<codeg_lib::acp::connection::AntigravitySyncReport, String> {
        self.may_touch_agent_files()?;
        self.set_agent_env(AgentType::Antigravity, env).await?;
        native_api::sync_antigravity_settings(&self.state.db).await.map_err(|error| error.to_string())
    }

    /// Begin a Google sign-in for Antigravity without a browser here. It
    /// starts the agent and reaches Google: only the program does.
    pub async fn antigravity_login_start(&self, method: String) -> Result<codeg_lib::acp::antigravity_login::AntigravityLoginStart, String> {
        if !self.may_use(AgentType::Antigravity) {
            return Err(format!("Antigravity {NO_BUILT_IN_AGENTS}"));
        }
        native_api::antigravity_login_start(&self.state.db, method).await.map_err(|error| error.to_string())
    }

    /// Deliver the address the user's browser was sent to.
    pub async fn antigravity_login_finish(&self, handle: String, redirect: String) -> Result<codeg_lib::acp::antigravity_login::AntigravityLoginOutcome, String> {
        if !self.may_use(AgentType::Antigravity) {
            return Err(format!("Antigravity {NO_BUILT_IN_AGENTS}"));
        }
        native_api::antigravity_login_finish(handle, redirect).await.map_err(|error| error.to_string())
    }

    pub async fn antigravity_login_cancel(&self, handle: String) -> Result<(), String> {
        native_api::antigravity_login_cancel(handle).await.map_err(|error| error.to_string())
    }

    /// Take Antigravity's saved credential away, ending its sessions first.
    pub async fn antigravity_sign_out(&self) -> Result<codeg_lib::acp::connection::AntigravitySyncReport, String> {
        self.may_touch_agent_files()?;
        native_api::antigravity_sign_out(&self.state.db, &self.state.connection_manager).await.map_err(|error| error.to_string())
    }

    /// What older versions of Antigravity left in the system's temporary
    /// directory. It is the machine's, not this run's: only the program looks.
    pub async fn leaked_temp(&self) -> Result<codeg_lib::acp::temp_reclaim::LeakedTempScan, String> {
        if !self.may_use(AgentType::Antigravity) {
            return Err(format!("Antigravity {NO_BUILT_IN_AGENTS}"));
        }
        codeg_lib::commands::acp::acp_scan_leaked_temp().await.map_err(|error| error.to_string())
    }

    /// Delete those of them named, each looked at again by the core first.
    pub async fn reclaim_temp(&self, paths: Vec<String>) -> Result<codeg_lib::acp::temp_reclaim::LeakedTempReclaim, String> {
        if !self.may_use(AgentType::Antigravity) {
            return Err(format!("Antigravity {NO_BUILT_IN_AGENTS}"));
        }
        codeg_lib::commands::acp::acp_reclaim_leaked_temp(paths).await.map_err(|error| error.to_string())
    }

    /// Write Cline's provider, its key, its model and its address, given as
    /// the core's projection of its store (see `cline.rs`). Returns how many
    /// running sessions are left on what they were started with.
    pub async fn set_cline(&self, config: String) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        native_api::update_agent_config(AgentType::Cline, Some(config), None, None, None, None, None, None, None, None, &state.db, &state.connection_manager, &state.data_dir, &state.emitter).await.map_err(|error| error.to_string())
    }

    /// Store DeepSeek's list of models, or with `None` take it out, so that
    /// the agent's own is used again. The core checks it by the agent's rules
    /// and leaves the rest of the document as it is.
    pub async fn set_deepseek_models(&self, models: Option<Vec<codeg_lib::commands::deepseek_settings::DeepSeekCatalogModel>>) -> Result<(), String> {
        self.may_touch_agent_files()?;
        let emitter = self.state.emitter.clone();
        tokio::task::spawn_blocking(move || codeg_lib::commands::deepseek_settings::update_deepseek_model_catalog_core(models, &emitter)).await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())
    }

    /// Write Hermes's provider, key, model and address, or its config.yaml whole.
    pub async fn set_hermes(&self, config: native_api::HermesConfig) -> Result<(), String> {
        self.may_touch_agent_files()?;
        let emitter = self.state.emitter.clone();
        tokio::task::spawn_blocking(move || native_api::update_hermes_config(config, &emitter)).await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())
    }

    /// The models a key may use at an endpoint, asked of the endpoint the
    /// user typed.
    pub async fn kimi_models(&self, address: String, key: String) -> Result<Vec<String>, String> {
        native_api::fetch_kimi_models(&address, &key).await.map_err(|error| error.to_string())
    }

    /// Begin signing Codex in with a ChatGPT account: a code for the user
    /// to type at an address of OpenAI's, the name the sign-in goes by, and
    /// how many seconds to wait between askings whether it was done. Asked
    /// of OpenAI itself, at an address that is not this run's to choose:
    /// only the program asks.
    pub async fn codex_device_code(&self) -> Result<(String, String, String, u64), String> {
        if !self.built_in_agents.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("this run does not sign agents in".into());
        }
        let code = codeg_lib::commands::acp::codex_request_device_code().await.map_err(|error| error.to_string())?;
        Ok((code.user_code, code.verification_url, code.device_auth_id, code.interval))
    }

    /// Whether the user has typed the code yet. Once they have, what came
    /// of it is already in Codex's `auth.json`: the tokens never leave the
    /// core. An error is a line that did not get through, to be asked again.
    pub async fn codex_device_poll(&self, device: String, code: String) -> Result<crate::agent_config::Polled, String> {
        use crate::agent_config::Polled;
        if !self.built_in_agents.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("this run does not sign agents in".into());
        }
        let polled = codeg_lib::commands::acp::codex_poll_device_code(device, code).await.map_err(|error| error.to_string())?;
        match polled.status.as_str() {
            "success" => {
                let tokens = crate::agent_config::Tokens {
                    id: polled.id_token.unwrap_or_default(),
                    access: polled.access_token.unwrap_or_default(),
                    refresh: polled.refresh_token.unwrap_or_default(),
                    account: polled.account_id,
                };
                Ok(match self.keep_codex_sign_in(tokens).await {
                    Ok(_) => Polled::Done,
                    Err(error) => Polled::Refused(error),
                })
            }
            "error" => Ok(Polled::Refused(polled.message.unwrap_or_else(|| "the sign-in was refused".into()))),
            _ => Ok(Polled::Waiting),
        }
    }

    /// Keep what a ChatGPT sign-in handed over: Codex's `auth.json` is
    /// written as the web front end writes it, and a key and an address of
    /// its own are taken out of Codex's environment here (they would send
    /// it elsewhere than the account). Returns how many running sessions
    /// are left on what they were started with.
    pub async fn keep_codex_sign_in(&self, tokens: crate::agent_config::Tokens) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let auth = crate::agent_config::signed_in_auth(&tokens, &chrono::Utc::now().to_rfc3339());
        for name in ["OPENAI_API_KEY", "OPENAI_BASE_URL"] {
            if self.agent_envs().await.get(&AgentType::Codex).is_some_and(|env| env.contains_key(name)) {
                self.set_agent_env_var(AgentType::Codex, name.to_string(), None).await?;
            }
        }
        let state = &self.state;
        let stale = native_api::update_agent_config(AgentType::Codex, None, Some(auth), None, None, None, None, None, None, None, &state.db, &state.connection_manager, &state.data_dir, &state.emitter)
            .await
            .map_err(|error| error.to_string())?;
        tracing::info!("[native] codex signed in with a ChatGPT account; sessions left stale={stale}");
        Ok(stale)
    }

    /// Write an agent's config file from text: checked and written by the
    /// core, the way that agent's file is written. `before` is the text as
    /// it was read, which is what tells a merged file what was taken out.
    /// Returns how many running sessions are left on what they were started with.
    pub async fn save_agent_config(&self, agent: AgentType, text: String, before: String) -> Result<usize, String> {
        use crate::agent_config::{edited, patch_between, Writing};
        self.may_touch_agent_files()?;
        let (_, writing) = edited(agent).ok_or_else(|| format!("{agent}'s config is not changed from here"))?;
        let (mut json, mut codex, mut grok, mut cursor) = (None, None, None, None);
        match (agent, writing) {
            (AgentType::Codex, _) => codex = Some(text),
            (AgentType::Grok, _) => grok = Some(text),
            (AgentType::Cursor, _) => cursor = Some(text),
            (_, Writing::Whole) => json = Some(text),
            (_, Writing::Merged) => {
                let after: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
                let before: serde_json::Value = serde_json::from_str(&before).unwrap_or_else(|_| serde_json::json!({}));
                json = Some(patch_between(&before, &after).to_string());
            }
        }
        let state = &self.state;
        native_api::update_agent_config(agent, json, None, codex, None, None, grok, None, cursor, None, &state.db, &state.connection_manager, &state.data_dir, &state.emitter).await.map_err(|error| error.to_string())
    }

    /// Change when Codex asks before it runs a command, how far its
    /// sandbox reaches, or whether it may use the network in a workspace
    /// it may write in. Each is left alone with `None`; the first two are
    /// taken out of the file with `Some(None)`. The core merges them into
    /// the file as it is on disk.
    pub async fn set_codex_sandbox(&self, approval: Option<Option<String>>, mode: Option<Option<String>>, network: Option<bool>) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        // What is `None` is left as the file has it. When Codex asks is one
        // key of two forms in its file (a word, or a table of finer
        // choices): taking it out takes out either.
        let sandbox = codeg_lib::acp::types::CodexSandboxStructuredConfig {
            granular: approval.as_ref().filter(|approval| approval.is_none()).map(|_| None),
            approval_policy: approval,
            sandbox_mode: mode,
            network_access: network,
            ..Default::default()
        };
        let state = &self.state;
        native_api::update_agent_config(AgentType::Codex, None, None, None, None, Some(sandbox), None, None, None, None, &state.db, &state.connection_manager, &state.data_dir, &state.emitter).await.map_err(|error| error.to_string())
    }

    // ---- the packs of skills ---------------------------------------------------

    /// Put the packs the application comes with (the experts, the science
    /// skills) into the store they are kept in, under the home directory:
    /// what is not there is written, what the application has a newer
    /// copy of is renewed, and what the user changed is left. Returns how
    /// many were written, how many renewed, and how many failed.
    pub async fn install_bundled_packs(&self) -> Result<(usize, usize, usize), String> {
        self.may_touch_agent_files()?;
        let experts = codeg_lib::commands::experts::ensure_central_experts_installed().await;
        let science = codeg_lib::commands::science::ensure_central_science_installed().await;
        Ok((
            experts.installed_count + science.installed_count,
            experts.updated_count + science.updated_count,
            experts.errors.len() + science.errors.len(),
        ))
    }

    /// The skills of a pack, named in `language` (the core's tag for it)
    /// where the pack has names in several.
    pub async fn pack_skills(&self, pack: Pack, language: &str) -> Result<Vec<PackSkill>, String> {
        self.may_touch_agent_files()?;
        let said = |names: &BTreeMap<String, String>| names.get(language).or_else(|| names.get("en")).cloned();
        Ok(match pack {
            Pack::Experts => codeg_lib::commands::experts::experts_list()
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|item| PackSkill {
                    name: said(&item.metadata.display_name).unwrap_or_else(|| item.metadata.id.clone()),
                    description: said(&item.metadata.description),
                    category: Some(item.metadata.category),
                    id: item.metadata.id,
                    stored: item.installed_centrally,
                    changed: item.user_modified,
                })
                .collect(),
            Pack::Science => codeg_lib::commands::science::science_list()
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|item| PackSkill {
                    name: said(&item.metadata.display_name).unwrap_or_else(|| item.metadata.id.clone()),
                    description: said(&item.metadata.description),
                    category: Some(item.metadata.category),
                    id: item.metadata.id,
                    stored: item.installed_centrally,
                    changed: item.user_modified,
                })
                .collect(),
            Pack::Custom => codeg_lib::commands::custom_skills::custom_list()
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|item| PackSkill { id: item.id, name: item.name, description: item.description, category: None, stored: true, changed: false })
                .collect(),
        })
    }

    /// For every skill of a pack and every agent that takes skills: whether
    /// the agent has it, and if not, what stands in the way.
    pub async fn pack_links(&self, pack: Pack) -> Result<Vec<PackLink>, String> {
        use codeg_lib::commands::experts::ExpertLinkState as State;
        self.may_touch_agent_files()?;
        let all = match pack {
            Pack::Experts => codeg_lib::commands::experts::experts_list_all_install_statuses().await.map_err(|error| error.to_string())?,
            Pack::Science => codeg_lib::commands::science::science_list_all_install_statuses().await.map_err(|error| error.to_string())?,
            Pack::Custom => codeg_lib::commands::custom_skills::custom_list_all_install_statuses().await.map_err(|error| error.to_string())?,
        };
        Ok(all
            .into_iter()
            .map(|status| PackLink {
                skill: status.expert_id,
                agent: status.agent_type,
                link: match status.state {
                    State::NotLinked => Link::Off,
                    State::LinkedToCodeg => Link::On,
                    State::LinkedElsewhere => Link::Elsewhere,
                    State::BlockedByRealDirectory => Link::Blocked,
                    State::Broken => Link::Broken,
                },
            })
            .collect())
    }

    /// A pack's skill, as its `SKILL.md` reads.
    pub async fn pack_skill_text(&self, pack: Pack, id: String) -> Result<String, String> {
        self.may_touch_agent_files()?;
        match pack {
            Pack::Experts => codeg_lib::commands::experts::experts_read_content(id).await.map_err(|error| error.to_string()),
            Pack::Science => codeg_lib::commands::science::science_read_content(id).await.map_err(|error| error.to_string()),
            Pack::Custom => codeg_lib::commands::custom_skills::custom_read_skill(id).await.map_err(|error| error.to_string()),
        }
    }

    /// Give an agent a pack's skill (a link from the agent's skills into
    /// the store), or take it away again.
    pub async fn set_pack_link(&self, pack: Pack, id: String, agent: AgentType, on: bool) -> Result<(), String> {
        self.may_touch_agent_files()?;
        let asked = vec![codeg_lib::commands::experts::LinkOp { expert_id: id, agent_type: agent, enable: on }];
        let done = match pack {
            Pack::Experts => codeg_lib::commands::experts::experts_apply_links(asked).await.map_err(|error| error.to_string())?,
            Pack::Science => codeg_lib::commands::science::science_apply_links(asked).await.map_err(|error| error.to_string())?,
            Pack::Custom => codeg_lib::commands::custom_skills::custom_apply_links(asked).await.map_err(|error| error.to_string())?,
        };
        match done.into_iter().next() {
            Some(one) if one.ok => Ok(()),
            Some(one) => Err(one.error.unwrap_or_else(|| "the link was not made".to_string())),
            None => Err("nothing was done".to_string()),
        }
    }

    /// Write a skill of the user's own into the store: a new one, or with
    /// `over` the one there is.
    pub async fn write_custom_skill(&self, id: String, content: String, over: bool) -> Result<(), String> {
        self.may_touch_agent_files()?;
        let written = match over {
            true => codeg_lib::commands::custom_skills::custom_save_skill(id, content).await,
            false => codeg_lib::commands::custom_skills::custom_create_skill(id, content).await,
        };
        written.map(drop).map_err(|error| error.to_string())
    }

    /// A copy of one of the user's skills, under another id.
    pub async fn duplicate_custom_skill(&self, from: String, to: String) -> Result<(), String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::custom_skills::custom_duplicate_skill(from, to).await.map(drop).map_err(|error| error.to_string())
    }

    /// Take a skill from a directory that holds a `SKILL.md` (or from the
    /// file itself) into the store. Returns the id it was given.
    pub async fn import_custom_skill(&self, path: String) -> Result<String, String> {
        self.may_touch_agent_files()?;
        codeg_lib::commands::custom_skills::custom_import_skill(path, None).await.map(|item| item.id).map_err(|error| error.to_string())
    }

    /// Remove one of the user's skills from the store, and from every agent that had it.
    pub async fn delete_custom_skill(&self, id: String) -> Result<(), String> {
        self.may_touch_agent_files()?;
        let done = codeg_lib::commands::custom_skills::custom_delete_skills(vec![id]).await.map_err(|error| error.to_string())?;
        match done.into_iter().next() {
            Some(one) if one.ok => Ok(()),
            Some(one) => Err(one.error.unwrap_or_else(|| "the skill was not removed".to_string())),
            None => Err("nothing was done".to_string()),
        }
    }

    // ---- the repository panel ----------------------------------------------------

    /// Which repository a folder's `origin` is, and on which forge. `None`
    /// for a folder without one that can be told. Nothing leaves the
    /// machine for this: git is asked for the address.
    pub async fn forge_remote(&self, folder: i32) -> Result<Option<codeg_lib::commands::forge::ForgeRemote>, Failure> {
        codeg_lib::commands::forge::folder_forge_remote_core(&self.state.db, folder).await.map_err(failure!())
    }

    /// A page of the issues, or of the pull requests, of a folder's
    /// repository, read with the account stored for its host.
    #[allow(clippy::too_many_arguments)]
    pub async fn forge_items(&self, folder: i32, tab: ForgeTab, state: String, mine: bool, labels: Vec<String>, search: Option<String>, sort: ForgeSort, page: u32) -> Result<ForgeIssueList, Failure> {
        let filters = codeg_lib::forge::ListFilters { tab, state, assigned_me: mine, labels, search, sort, page, per_page: codeg_lib::forge::DEFAULT_PER_PAGE, account_id: None };
        codeg_lib::commands::forge::forge_list_issues_core(&self.state.db, folder, filters).await.map_err(failure!())
    }

    /// How many items a tab holds under the same narrowing, where the forge says.
    pub async fn forge_count(&self, folder: i32, tab: ForgeTab, state: String, mine: bool, labels: Vec<String>, search: Option<String>) -> Option<i64> {
        let filters = codeg_lib::forge::CountFilters { state, assigned_me: mine, labels, search, account_id: None };
        codeg_lib::commands::forge::forge_tab_count_core(&self.state.db, folder, tab, filters).await.ok().flatten()
    }

    /// A page of the comments on an item (`kind`: `issue` or `pr`).
    pub async fn forge_comments(&self, folder: i32, kind: &str, number: i64, page: u32) -> Result<codeg_lib::forge::ForgeCommentList, Failure> {
        let filters = codeg_lib::forge::CommentFilters { kind: kind.to_string(), number, page, per_page: codeg_lib::forge::DEFAULT_COMMENT_PER_PAGE, account_id: None };
        codeg_lib::commands::forge::forge_list_comments_core(&self.state.db, folder, filters).await.map_err(failure!())
    }

    /// Post a comment on an item. What comes back is the comment as the forge stored it.
    pub async fn forge_comment(&self, folder: i32, kind: &str, number: i64, body: String) -> Result<ForgeComment, Failure> {
        let draft = codeg_lib::forge::CommentDraft { kind: kind.to_string(), number, body, account_id: None };
        codeg_lib::commands::forge::forge_create_comment_core(&self.state.db, folder, draft).await.map_err(failure!())
    }

    /// Close an item, or reopen it. What comes back is the row the forge now serves.
    pub async fn forge_set_state(&self, folder: i32, kind: &str, number: i64, close: bool) -> Result<ForgeIssueRow, Failure> {
        let action = match close {
            true => codeg_lib::forge::ForgeStateAction::Close,
            false => codeg_lib::forge::ForgeStateAction::Reopen,
        };
        let request = codeg_lib::forge::StateChangeRequest { kind: kind.to_string(), number, action, account_id: None };
        codeg_lib::commands::forge::forge_set_item_state_core(&self.state.db, folder, request).await.map_err(failure!())
    }

    /// Open a new issue on a folder's repository.
    pub async fn forge_new_issue(&self, folder: i32, title: String, body: Option<String>) -> Result<ForgeIssueRow, Failure> {
        let draft = codeg_lib::forge::NewIssueDraft { title, body, labels: Vec::new(), account_id: None };
        codeg_lib::commands::forge::forge_create_issue_core(&self.state.db, folder, draft).await.map_err(failure!())
    }

    /// Make a task of an item of a folder's forge: the item goes with it
    /// as what is to be worked on, with how it is to be handled, by which
    /// agent, anything the user adds, and whether the outcome is written
    /// back as a comment. One that is already being worked on is not made a
    /// second task of unless `force` says so. The task waits on the board
    /// until it is started there.
    #[allow(clippy::too_many_arguments)]
    pub async fn forge_start_task(
        &self,
        folder: i32,
        remote: &codeg_lib::commands::forge::ForgeRemote,
        row: &ForgeIssueRow,
        way: &str,
        agent: Option<String>,
        instruction: Option<String>,
        writeback: bool,
        force: bool,
    ) -> Result<crate::forge::Started, Failure> {
        use codeg_lib::commands::forge::{ForgeCreateResult, ForgeTaskDraft, ForgeTaskSourceInput};
        let draft = ForgeTaskDraft {
            folder_id: folder,
            source: ForgeTaskSourceInput {
                kind: if row.is_pr { "pr" } else { "issue" }.to_string(),
                provider: remote.provider.as_str().to_string(),
                server_host: remote.server_host.clone(),
                account_id: None,
                owner_repo: remote.owner_repo.clone(),
                number: row.number,
            },
            snapshot: codeg_lib::forge::envelope::ForgeSnapshot {
                title: row.title.clone(),
                body: row.body.clone(),
                labels: row.labels.iter().map(|label| label.name.clone()).collect(),
                author: row.author.clone(),
            },
            scenario: Some(way.to_string()),
            instruction,
            writeback: Some(writeback),
            agent_type: agent,
            force,
        };
        let made = codeg_lib::commands::forge::work_task_create_from_forge_core(&self.state.emitter, &self.state.db, draft).await.map_err(failure!())?;
        Ok(match made {
            ForgeCreateResult::Created { task } => crate::forge::Started::Made(task.id),
            ForgeCreateResult::Duplicate { existing } => crate::forge::Started::Already { task: existing.id, title: existing.title, status: status_name(existing.status) },
            ForgeCreateResult::FolderMismatch { folder_remote } => crate::forge::Started::Elsewhere(folder_remote.map(|remote| remote.remote_url)),
        })
    }

    /// The latest task made from each of these items (a pull request or
    /// not, and its number), with how it stands, for those that have one.
    pub async fn forge_tasks(&self, remote: &codeg_lib::commands::forge::ForgeRemote, items: Vec<(bool, i64)>) -> Vec<((bool, i64), (i32, String))> {
        let key = |(change, number): &(bool, i64)| codeg_lib::forge::source_key(remote.provider.as_str(), &remote.server_host, &remote.owner_repo, if *change { "pr" } else { "issue" }, *number).ok();
        let keyed: Vec<(String, (bool, i64))> = items.iter().filter_map(|item| Some((key(item)?, *item))).collect();
        let found = codeg_lib::commands::forge::work_task_lookup_by_source_core(&self.state.db, keyed.iter().map(|(key, _)| key.clone()).collect()).await.unwrap_or_default();
        found.into_iter().filter_map(|link| Some((keyed.iter().find(|(key, _)| *key == link.source_key)?.1, (link.task_id, status_name(link.status))))).collect()
    }

    /// The repository panel's settings: those for every folder, and those
    /// of the folders that have their own.
    pub async fn forge_settings(&self) -> Result<codeg_lib::forge::settings::ForgeSettingsStore, Failure> {
        codeg_lib::commands::forge::forge_settings_get_core(&self.state.db).await.map_err(failure!())
    }

    /// Store the panel's settings for a folder, or with `None` for every
    /// folder. A folder given no settings follows those for every folder again.
    pub async fn set_forge_settings(&self, folder: Option<i32>, settings: Option<codeg_lib::forge::settings::ForgePanelSettings>) -> Result<codeg_lib::forge::settings::ForgeSettingsStore, Failure> {
        codeg_lib::commands::forge::forge_settings_set_core(&self.state.db, folder, settings).await.map_err(failure!())
    }

    /// How items of a folder's forge are handled unless told otherwise:
    /// the panel's settings for the folder, or the ones for every folder.
    pub async fn forge_defaults(&self, folder: i32) -> codeg_lib::forge::settings::ForgePanelSettings {
        codeg_lib::forge::settings::load_effective(&self.state.db.conn, folder).await.unwrap_or_default()
    }

    /// The labels a folder's repository has, for narrowing the list by them.
    pub async fn forge_labels(&self, folder: i32) -> Result<Vec<codeg_lib::forge::ForgeLabel>, Failure> {
        codeg_lib::commands::forge::forge_list_labels_core(&self.state.db, folder, None).await.map(|list| list.labels).map_err(failure!())
    }

    /// A pull request's branches, its size, whether it can be merged, and
    /// what its checks say.
    pub async fn forge_change(&self, folder: i32, number: i64) -> Result<codeg_lib::forge::ForgeChangeDetail, Failure> {
        let query = codeg_lib::forge::ChangeQuery { number, account_id: None };
        codeg_lib::commands::forge::forge_change_detail_core(&self.state.db, folder, query).await.map_err(failure!())
    }

    /// A page of the files a pull request changes, each with its changes
    /// where the forge gives them.
    pub async fn forge_change_files(&self, folder: i32, number: i64, page: u32) -> Result<codeg_lib::forge::ForgeChangedFileList, Failure> {
        let query = codeg_lib::forge::ChangeFilesQuery { number, page, per_page: codeg_lib::forge::DEFAULT_FILES_PER_PAGE, account_id: None };
        codeg_lib::commands::forge::forge_change_files_core(&self.state.db, folder, query).await.map_err(failure!())
    }

    /// The ways the folder's repository lets a pull request be merged.
    pub async fn forge_merge_options(&self, folder: i32) -> Result<codeg_lib::forge::ForgeMergeOptions, Failure> {
        codeg_lib::commands::forge::forge_merge_options_core(&self.state.db, folder, None).await.map_err(failure!())
    }

    /// Merge a pull request, as long as its head is still the commit that
    /// was looked at. What comes back is the row the forge now serves,
    /// where it could be read again.
    pub async fn forge_merge(&self, folder: i32, number: i64, method: codeg_lib::forge::ForgeMergeMethod, head: Option<String>) -> Result<Option<ForgeIssueRow>, Failure> {
        let request = codeg_lib::forge::ChangeMergeRequest { number, method, head_sha: head, account_id: None };
        codeg_lib::commands::forge::forge_merge_change_core(&self.state.db, folder, request).await.map_err(failure!())
    }

    /// The name the account for a folder's forge goes by there: who a
    /// comment is written as. Nothing is asked of the forge for it.
    pub async fn forge_identity(&self, folder: i32) -> Option<String> {
        codeg_lib::commands::forge::forge_identity_core(&self.state.db, folder, None).await.ok().map(|who| who.username)
    }

    // ---- chat channels -------------------------------------------------------------

    /// Let this core connect its chat channels although it may not start
    /// the agents the application comes knowing.
    ///
    /// A channel that is connected speaks to a chat service, and what runs
    /// behind the channels posts the agents' events to the addresses that
    /// are stored for them. A test says this when what it has stored
    /// points at a stand-in of its own; a window opened on anything else
    /// never does. The program itself need not say it:
    /// [`Self::allow_built_in_agents`] covers it.
    pub fn allow_channels(&self) {
        self.channels.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn may_reach_channels(&self) -> Result<(), String> {
        let relaxed = std::sync::atomic::Ordering::Relaxed;
        match self.built_in_agents.load(relaxed) || self.channels.load(relaxed) {
            true => Ok(()),
            false => Err("this run does not reach the chat services".into()),
        }
    }

    /// Start what runs behind the chat channels, once: the channels that
    /// are switched on are connected, what they are written is taken as
    /// commands, the agents' events are told to them and posted to the
    /// webhooks, and the day's report is sent where one is asked for.
    pub async fn start_channels(&self) -> Result<(), String> {
        self.may_reach_channels()?;
        if self.channels_started.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return Ok(());
        }
        let state = &self.state;
        state
            .chat_channel_manager
            .start_background(state.event_broadcaster.clone(), state.acp_event_bus.clone(), state.db.conn.clone(), state.data_dir.clone(), state.connection_manager.clone_ref(), state.emitter.clone())
            .await;
        Ok(())
    }

    /// The chat channels that are stored, each with how it is connected
    /// and whether it has a token. The tokens stay behind in the core.
    pub async fn channels(&self) -> Result<Vec<Channel>, String> {
        use codeg_lib::commands::chat_channel as core;
        let stored = core::list_chat_channels_core(&self.state.db).await.map_err(words!())?;
        let live = core::get_chat_channel_status_core(&self.state.chat_channel_manager).await.unwrap_or_default();
        Ok(stored
            .into_iter()
            .filter_map(|channel| {
                let kind = ChannelKind::parse(&channel.channel_type)?;
                Some(Channel {
                    status: live.iter().find(|live| live.channel_id == channel.id).map_or(ChannelStatus::Disconnected, |live| ChannelStatus::parse(&live.status)),
                    has_token: core::get_chat_channel_has_token_core(channel.id).unwrap_or(false),
                    place: Place::read(kind, &channel.config_json),
                    daily: channel.daily_report_enabled.then(|| channel.daily_report_time.unwrap_or_else(|| "18:00".to_string())),
                    id: channel.id,
                    name: channel.name,
                    enabled: channel.enabled,
                })
            })
            .collect())
    }

    /// Store a new channel, switched on, with its token where one is
    /// given. Returns its id.
    pub async fn add_channel(&self, draft: ChannelDraft, token: Option<String>) -> Result<i32, String> {
        use codeg_lib::commands::chat_channel as core;
        let (kind, place) = (draft.place.kind().wire().to_string(), draft.place.stored());
        let made = core::create_chat_channel_core(&self.state.db, draft.name, kind, place, true, draft.daily.is_some(), draft.daily).await.map_err(words!())?;
        if let Some(token) = token.filter(|token| !token.is_empty()) {
            core::save_chat_channel_token_core(made.id, &token).map_err(words!())?;
        }
        Ok(made.id)
    }

    /// Change a stored channel. A token of `None` keeps the one there is.
    pub async fn change_channel(&self, id: i32, draft: ChannelDraft, token: Option<String>) -> Result<(), String> {
        use codeg_lib::commands::chat_channel as core;
        let place = draft.place.stored();
        core::update_chat_channel_core(&self.state.db, id, Some(draft.name), None, Some(place), None, Some(draft.daily.is_some()), Some(draft.daily)).await.map_err(words!())?;
        if let Some(token) = token.filter(|token| !token.is_empty()) {
            core::save_chat_channel_token_core(id, &token).map_err(words!())?;
        }
        Ok(())
    }

    /// Switch a channel on or off. One that is switched off is disconnected first.
    pub async fn enable_channel(&self, id: i32, enabled: bool) -> Result<(), String> {
        use codeg_lib::commands::chat_channel as core;
        if !enabled {
            core::disconnect_chat_channel_core(&self.state.chat_channel_manager, id).await.map_err(words!())?;
        }
        core::update_chat_channel_core(&self.state.db, id, None, Some(enabled), None, None, None, None).await.map(drop).map_err(words!())
    }

    /// Remove a channel: it is disconnected, and its token and its log go with it.
    pub async fn remove_channel(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::chat_channel::delete_chat_channel_core(&self.state.db, &self.state.chat_channel_manager, id).await.map_err(words!())
    }

    /// Connect a channel: its bot begins to listen, and to be told.
    pub async fn connect_channel(&self, id: i32) -> Result<(), String> {
        self.may_reach_channels()?;
        codeg_lib::commands::chat_channel::connect_chat_channel_core(&self.state.db, &self.state.chat_channel_manager, id).await.map_err(words!())
    }

    pub async fn disconnect_channel(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::chat_channel::disconnect_chat_channel_core(&self.state.chat_channel_manager, id).await.map_err(words!())
    }

    /// Try a channel's token where it speaks, without connecting it.
    pub async fn test_channel(&self, id: i32) -> Result<(), String> {
        self.may_reach_channels()?;
        codeg_lib::commands::chat_channel::test_chat_channel_core(&self.state.db, id).await.map_err(words!())
    }

    /// The latest of what went through a channel, newest first.
    pub async fn channel_log(&self, id: i32, lines: u64) -> Result<Vec<Logged>, String> {
        let logged = codeg_lib::commands::chat_channel::list_chat_channel_messages_core(&self.state.db, id, Some(lines), None).await.map_err(words!())?;
        Ok(logged
            .into_iter()
            .map(|line| Logged { inbound: line.direction == "inbound", kind: line.message_type, text: line.content_preview, status: line.status, error: line.error_detail, at: line.created_at })
            .collect())
    }

    /// What holds for all the channels.
    pub async fn channel_settings(&self) -> Result<ChannelSettings, String> {
        use codeg_lib::commands::chat_channel as core;
        let db = &self.state.db;
        let stored = core::get_chat_event_filter_core(db).await.map_err(words!())?;
        let webhooks = core::get_chat_event_webhooks_core(db).await.map_err(words!())?;
        Ok(ChannelSettings {
            prefix: core::get_chat_command_prefix_core(db).await.map_err(words!())?,
            language: core::get_chat_message_language_core(db).await.map_err(words!())?,
            events: crate::channels::events_on(stored.as_deref()),
            webhooks: webhooks.into_iter().map(|hook| Webhook { address: hook.url, on: hook.enabled }).collect(),
        })
    }

    /// What a command written to a channel begins with.
    pub async fn set_channel_prefix(&self, prefix: String) -> Result<(), String> {
        codeg_lib::commands::chat_channel::set_chat_command_prefix_core(&self.state.db, prefix).await.map_err(words!())
    }

    /// The language the channels are written to in.
    pub async fn set_channel_language(&self, language: String) -> Result<(), String> {
        codeg_lib::commands::chat_channel::set_chat_message_language_core(&self.state.db, language).await.map_err(words!())
    }

    /// The events the channels and the webhooks are told of.
    pub async fn set_channel_events(&self, on: Vec<String>) -> Result<(), String> {
        codeg_lib::commands::chat_channel::set_chat_event_filter_core(&self.state.db, crate::channels::events_stored(&on)).await.map_err(words!())
    }

    /// The addresses the events are posted to: all of them, as they are to be.
    pub async fn set_channel_webhooks(&self, webhooks: Vec<Webhook>) -> Result<(), String> {
        let webhooks = webhooks.into_iter().map(|hook| codeg_lib::chat_channel::webhook::WebhookConfig { url: hook.address, enabled: hook.on }).collect();
        codeg_lib::commands::chat_channel::set_chat_event_webhooks_core(&self.state.db, webhooks).await.map_err(words!())
    }

    /// A code to sign a WeChat channel in with: its name, and its picture
    /// as the core hands it over. Asked of WeChat itself, at an address
    /// that is not this run's to choose: only the program asks.
    pub async fn weixin_code(&self) -> Result<(String, String), String> {
        if !self.built_in_agents.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("this run does not reach the chat services".into());
        }
        let code = codeg_lib::commands::chat_channel::weixin_get_qrcode_core().await.map_err(words!())?;
        Ok((code.qrcode_id, code.qrcode_img_content))
    }

    /// Whether the code was scanned: the core's word for how far that has
    /// come. Once it is `confirmed`, the core has kept the token and the
    /// address that came of it with the channel.
    pub async fn weixin_scanned(&self, channel: i32, code: String) -> Result<String, String> {
        if !self.built_in_agents.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("this run does not reach the chat services".into());
        }
        codeg_lib::commands::chat_channel::weixin_check_qrcode_core(&self.state.db, channel, &code).await.map(|scanned| scanned.status).map_err(words!())
    }

    // ---- model providers ---------------------------------------------------------

    /// The model providers that are stored, each with whether the agent it
    /// is for is bound to it. The keys stay behind in the core: what comes
    /// out carries only their masked form.
    pub async fn model_providers(&self) -> Result<Vec<Provider>, String> {
        let stored = codeg_lib::commands::model_provider::list_model_providers_core(&self.state.db).await.map_err(words!())?;
        let settings = codeg_lib::db::service::agent_setting_service::list_map_by_agent_type(&self.state.db.conn).await.map_err(|error| error.to_string())?;
        Ok(stored
            .into_iter()
            .filter_map(|provider| {
                let agent: AgentType = serde_json::from_value(serde_json::Value::String(provider.agent_type)).ok()?;
                Some(Provider {
                    bound: settings.get(&agent).is_some_and(|setting| setting.model_provider_id == Some(provider.id)),
                    models: crate::providers::models_of(agent, provider.model.as_deref()),
                    stored: provider.model,
                    id: provider.id,
                    name: provider.name,
                    address: provider.api_url,
                    key_masked: provider.api_key_masked,
                    agent,
                })
            })
            .collect())
    }

    /// Codex's catalog of models: what the installed Codex printed when it
    /// was last asked (kept under the application's home), else the list the
    /// application comes with. With `again`, the installed Codex is run and
    /// asked; only the program runs it.
    pub async fn codex_models(&self, again: bool) -> Result<Vec<serde_json::Value>, String> {
        if again {
            if !self.may_use(AgentType::Codex) {
                return Err(format!("Codex {NO_BUILT_IN_AGENTS}"));
            }
            return Ok(codeg_lib::acp::codex_catalog_source::runtime_catalog(true).await);
        }
        tokio::task::spawn_blocking(codeg_lib::acp::codex_catalog_source::cached_or_bundled_snapshot).await.map_err(|error| error.to_string())
    }

    /// Store a new model provider. Returns its id.
    pub async fn add_model_provider(&self, agent: AgentType, name: String, address: String, key: String, models: Option<String>) -> Result<i32, String> {
        let made = codeg_lib::commands::model_provider::create_model_provider_core(&self.state.db, name, address, key, agent.as_wire().to_string(), models).await;
        made.map(|provider| provider.id).map_err(words!())
    }

    /// Change a stored provider. A key of `None` keeps the one there is;
    /// models of `None` keep those there are, and of `""` clear them. An
    /// agent that is bound to the provider has its own config rewritten
    /// from it, which is why this is not for a run that has not said the
    /// agents' files are its own. Returns how many running sessions are
    /// left on what they were started with.
    pub async fn change_model_provider(&self, id: i32, name: String, address: String, key: Option<String>, models: Option<String>) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        let changed = codeg_lib::commands::model_provider::update_model_provider_and_refresh(
            &state.db,
            &state.connection_manager,
            &state.data_dir,
            id,
            Some(name),
            Some(address),
            key,
            None,
            models,
            &state.emitter,
        )
        .await;
        changed.map(|done| done.affected_running_sessions).map_err(words!())
    }

    /// Forget a provider. One an agent is bound to is not forgotten: the
    /// names of the agents that are come back in place of a reason.
    pub async fn remove_model_provider(&self, id: i32) -> Result<(), InUse> {
        let removed = codeg_lib::commands::model_provider::delete_model_provider_core(&self.state.db, id).await;
        removed.map_err(words!()).map_err(|said| match said.split_once("PROVIDER_IN_USE:") {
            Some((_, agents)) => InUse::By(agents.trim().to_string()),
            None => InUse::Failed(said),
        })
    }

    /// Bind an agent to a provider: the provider's address, key and models
    /// become what the agent is started with, and go into the agent's own
    /// config file where it has one for them. Returns how many running
    /// sessions are left on what they were started with.
    pub async fn bind_model_provider(&self, agent: AgentType, id: i32) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        native_api::bind_model_provider(agent, id, &state.db, &state.connection_manager, &state.data_dir, &state.emitter).await.map_err(|error| error.to_string())
    }

    /// Take an agent off its provider: what binding put into its
    /// environment and its own config file is taken out again.
    pub async fn unbind_model_provider(&self, agent: AgentType) -> Result<usize, String> {
        self.may_touch_agent_files()?;
        let state = &self.state;
        native_api::unbind_model_provider(agent, &state.db, &state.connection_manager, &state.data_dir, &state.emitter).await.map_err(|error| error.to_string())
    }

    // ---- the browser the agents borrow -----------------------------------------

    /// Where BrowserSkill's command (`bsk`) is, when it is on this machine.
    ///
    /// It is looked for on the search path only where the machine's own
    /// agents may be used ([`Self::allow_built_in_agents`]): `bsk` writes
    /// into those agents' directories and starts a service of its own, and
    /// a run that only tests the application is to find none but the
    /// stand-in it names with [`Self::set_browser_tool`].
    pub fn browser_tool(&self) -> Option<PathBuf> {
        if let Some(named) = self.browser_tool.lock().ok().and_then(|named| named.clone()) {
            return Some(named);
        }
        if !self.built_in_agents.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).map(|dir| dir.join("bsk")).find(|candidate| is_program(candidate))
    }

    /// Name the program to run as `bsk`, or with `None` go back to looking for it.
    pub fn set_browser_tool(&self, tool: Option<PathBuf>) {
        if let Ok(mut named) = self.browser_tool.lock() {
            *named = tool;
        }
    }

    /// Run `bsk` with `args` and wait for it, for no longer than `within`.
    /// Nothing is typed into it, and it is asked for no colours.
    pub async fn run_browser_tool(&self, args: &[&str], within: std::time::Duration) -> Result<Ran, String> {
        let tool = self.browser_tool().ok_or_else(|| "bsk is not on this machine".to_string())?;
        let child = tokio::process::Command::new(tool)
            .args(args)
            .env("NO_COLOR", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| error.to_string())?;
        let output = tokio::time::timeout(within, child.wait_with_output())
            .await
            .map_err(|_| format!("bsk {} did not finish within {} s", args.join(" "), within.as_secs()))?
            .map_err(|error| error.to_string())?;
        Ok(Ran {
            ok: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    // ---- watching a folder ---------------------------------------------------

    /// Have the core watch a folder: what changes in it is announced on
    /// `folder://workspace-state-event`, a burst of changes as one event.
    /// Only that something changed is asked for, not the tree or git's
    /// view of it: the panels read those themselves.
    pub async fn watch(&self, root: String) -> Result<(), String> {
        codeg_lib::workspace_state::start_workspace_state_stream_core(self.state.emitter.clone(), root, false).await.map(drop).map_err(words!())
    }

    /// Stop watching a folder [`Self::watch`] was asked to.
    pub async fn unwatch(&self, root: String) {
        let _ = codeg_lib::workspace_state::stop_workspace_state_stream_core(root, false).await;
    }

    // ---- the tasks of the board ----------------------------------------------

    /// Every task that is not archived, in the board's order.
    pub async fn tasks(&self) -> Result<Vec<crate::tasks::Task>, String> {
        Ok(self.all_tasks().await?.into_iter().filter(|task| !task.archived).collect())
    }

    /// Every task, those put away among them.
    pub async fn all_tasks(&self) -> Result<Vec<crate::tasks::Task>, String> {
        let listed = codeg_lib::commands::work_task::work_task_list_core(&self.state.db, None).await.map_err(task_words)?;
        Ok(listed.into_iter().map(task_of).collect())
    }

    /// What became of a task, step by step, oldest first.
    pub async fn task_steps(&self, id: i32) -> Vec<crate::tasks::Step> {
        let events = codeg_lib::commands::work_task::work_task_events_core(&self.state.db, id, 200).await.unwrap_or_default();
        events
            .into_iter()
            .map(|event| crate::tasks::Step { note: event.payload.as_ref().and_then(step_note), kind: event.kind, actor: event.actor, at: event.created_at.timestamp_millis() })
            .collect()
    }

    /// Have a task that is still to do start by itself at a moment (in
    /// milliseconds since 1970), or with `None` not by itself any more.
    pub async fn schedule_task(&self, id: i32, at: Option<i64>) -> Result<(), String> {
        let state = &self.state;
        let at = at.and_then(chrono::DateTime::from_timestamp_millis).map(|at| at.to_rfc3339());
        codeg_lib::commands::work_task::work_task_schedule_core(&state.emitter, &state.db, id, at).await.map_err(task_words)
    }

    /// Deliver a task that was made of an item of a forge and is up for
    /// review: its branch is pushed, and for an issue a pull request is
    /// opened under `title` (as a draft, if so asked); for a pull request
    /// the work goes back to that pull request's own branch. Returns where
    /// the pull request is.
    pub async fn deliver_task(&self, id: i32, title: Option<String>, draft: bool, delete_worktree: bool) -> Result<String, String> {
        codeg_lib::commands::work_task::work_task_deliver_pr_core(id, title, draft, delete_worktree).await.map_err(task_words)
    }

    /// Bring a task that was put away back onto the board.
    pub async fn unarchive_task(&self, id: i32) -> Result<(), String> {
        let state = &self.state;
        codeg_lib::commands::work_task::work_task_archive_core(&state.emitter, &state.db, id, false).await.map_err(task_words)
    }

    /// Store a task: a new one in `folder`, or with `id` the one there is,
    /// with another title, description or agent. Its other settings (the
    /// mode and options its agent runs with, pictures in its description,
    /// the branch it starts from) are kept. Returns its id.
    pub async fn save_task(&self, id: Option<i32>, folder: i32, title: String, prompt: String, agent: Option<String>, base: Option<String>) -> Result<i32, String> {
        use codeg_lib::commands::work_task::{work_task_create_core, work_task_get_core, work_task_update_core};
        use serde_json::json;
        let state = &self.state;
        let stored = match id {
            Some(id) => Some(work_task_get_core(&state.db, id).await.map_err(|error| error.to_string())?),
            None => None,
        };
        let mut config = stored.as_ref().map_or_else(|| json!({}), |stored| stored.config.clone());
        if stored.as_ref().map(|stored| automation_prompt(&stored.config)).as_deref() != Some(prompt.as_str()) {
            config["prompt_blocks"] = json!([{ "type": "text", "text": prompt }]);
            config["display_text"] = json!(prompt);
        }
        config["agent_type"] = json!(agent);
        // The branch it starts from and lands on; none means whichever the folder has out when it starts.
        config["base_branch"] = json!(base);
        let draft = serde_json::from_value(json!({ "folder_id": folder, "title": title, "config": config })).map_err(|error| error.to_string())?;
        let saved = match id {
            Some(id) => work_task_update_core(&state.emitter, &state.db, &state.chat_channel_manager, id, draft).await,
            None => work_task_create_core(&state.emitter, &state.db, draft).await,
        };
        saved.map(|info| info.id).map_err(|error| error.to_string())
    }

    /// How tasks are run unless a task says otherwise: the settings for
    /// every folder, and with a folder, that folder's own where it has any.
    pub async fn task_settings(&self, folder: Option<i32>) -> Result<(TaskSettings, Option<TaskSettings>), String> {
        use codeg_lib::commands::work_task::{work_task_settings_get_core, work_task_settings_get_own_core};
        let everywhere = work_task_settings_get_core(&self.state.db, codeg_lib::db::service::work_task_service::GLOBAL_SETTINGS_FOLDER_ID).await.map_err(task_words)?;
        let own = match folder {
            Some(folder) => work_task_settings_get_own_core(&self.state.db, folder).await.map_err(task_words)?,
            None => None,
        };
        Ok((everywhere, own))
    }

    /// Store the settings for every folder (`folder` of `None`), or a
    /// folder's own; a folder given none follows those for every folder again.
    pub async fn set_task_settings(&self, folder: Option<i32>, settings: Option<TaskSettings>) -> Result<(), String> {
        use codeg_lib::commands::work_task::{work_task_settings_delete_core, work_task_settings_set_core};
        let state = &self.state;
        let everywhere = codeg_lib::db::service::work_task_service::GLOBAL_SETTINGS_FOLDER_ID;
        match (folder, settings) {
            (folder, Some(settings)) => work_task_settings_set_core(&state.emitter, &state.db, folder.unwrap_or(everywhere), settings).await.map_err(task_words),
            (Some(folder), None) => work_task_settings_delete_core(&state.emitter, &state.db, folder).await.map_err(task_words),
            (None, None) => Err("the settings for every folder have nothing to fall back to".into()),
        }
    }

    /// The tasks kept to make others from.
    pub async fn task_templates(&self) -> Vec<crate::tasks::Template> {
        let kept = codeg_lib::commands::work_task::work_task_template_list_core(&self.state.db).await.unwrap_or_default();
        kept.into_iter()
            .map(|kept| crate::tasks::Template {
                id: kept.id,
                name: kept.name,
                title: kept.title,
                prompt: automation_prompt(&kept.config),
                agent: kept.config.get("agent_type").and_then(|agent| agent.as_str()).map(str::to_string),
            })
            .collect()
    }

    /// Keep a title, a description and an agent under a name, to make tasks from.
    pub async fn save_task_template(&self, name: String, title: String, prompt: String, agent: Option<String>) -> Result<i32, String> {
        use serde_json::json;
        let config = json!({ "prompt_blocks": [{ "type": "text", "text": prompt }], "display_text": prompt, "agent_type": agent });
        let draft = serde_json::from_value(json!({ "name": name, "title": title, "config": config })).map_err(|error| error.to_string())?;
        codeg_lib::commands::work_task::work_task_template_save_core(&self.state.db, draft).await.map(|kept| kept.id).map_err(task_words)
    }

    pub async fn delete_task_template(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::work_task::work_task_template_delete_core(&self.state.db, id).await.map_err(task_words)
    }

    /// Have a task done: it waits its turn, gets a worktree of its own,
    /// and its agent is started there.
    pub async fn start_task(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::work_task::work_task_start_core(id).await.map_err(task_words)
    }

    /// Stop a task. Its worktree is kept, so that it can be queued again.
    pub async fn cancel_task(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::work_task::work_task_cancel_core(id, None, false).await.map_err(task_words)
    }

    /// Try a task that failed once more.
    pub async fn retry_task(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::work_task::work_task_retry_core(id, None, Vec::new(), false).await.map_err(task_words)
    }

    /// Put a cancelled task back among those to do.
    pub async fn requeue_task(&self, id: i32) -> Result<(), String> {
        let state = &self.state;
        codeg_lib::commands::work_task::work_task_requeue_core(&state.emitter, &state.db, id, None, Vec::new(), false).await.map_err(task_words)
    }

    /// Hand a task that is up for review back to its agent, with what is
    /// still to be done. It goes on in the same conversation.
    pub async fn return_task(&self, id: i32, feedback: String) -> Result<(), String> {
        codeg_lib::commands::work_task::work_task_return_core(id, feedback, None, Vec::new()).await.map_err(task_words)
    }

    /// Accept a task: what it changed is committed under `message` and
    /// merged into the branch it started from, and its worktree removed.
    /// `true` when the merge waits for another of the same folder.
    pub async fn merge_task(&self, id: i32, message: String) -> Result<bool, String> {
        codeg_lib::commands::work_task::work_task_merge_core(id, Some(message), true, None).await.map_err(task_words)
    }

    /// Accept a task without merging anything: its branch and worktree stay.
    pub async fn complete_task(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::work_task::work_task_complete_core(id, false).await.map_err(task_words)
    }

    /// Put a finished task out of sight.
    pub async fn archive_task(&self, id: i32) -> Result<(), String> {
        let state = &self.state;
        codeg_lib::commands::work_task::work_task_archive_core(&state.emitter, &state.db, id, true).await.map_err(task_words)
    }

    /// Delete a task; with `worktree`, its worktree and branch with it. A
    /// worktree that holds work nobody committed is not deleted: the core
    /// says so, and the task stays until it is deleted without it.
    pub async fn delete_task(&self, id: i32, worktree: bool) -> Result<(), String> {
        let state = &self.state;
        codeg_lib::commands::work_task::work_task_delete_core(&state.emitter, &state.db, id, worktree).await.map_err(task_words)
    }

    /// The files a task changed against where it started, with how many
    /// lines came and went in each.
    pub async fn task_changed(&self, id: i32) -> Result<Vec<(String, i32, i32)>, String> {
        codeg_lib::commands::work_task::work_task_changed_files_core(&self.state.db, id)
            .await
            .map(|files| files.into_iter().map(|file| (file.file, file.additions, file.deletions)).collect())
            .map_err(words!())
    }

    /// What a task changed in one file, as a diff.
    pub async fn task_diff(&self, id: i32, file: String) -> Result<String, String> {
        codeg_lib::commands::work_task::work_task_diff_core(&self.state.db, id, Some(file)).await.map_err(words!())
    }

    // ---- automations --------------------------------------------------------

    /// Every automation, the one changed last first.
    pub async fn automations(&self) -> Result<Vec<crate::automations::Automation>, String> {
        let listed = codeg_lib::commands::automation::automation_list_core(&self.state.db).await.map_err(|error| error.to_string())?;
        Ok(listed.into_iter().map(automation_of).collect())
    }

    /// The last runs of an automation, the latest first.
    pub async fn automation_runs(&self, id: i32) -> Result<Vec<crate::automations::Run>, String> {
        use crate::automations::{Run, RunStatus};
        let runs = codeg_lib::commands::automation::automation_runs_core(&self.state.db, id, 30).await.map_err(|error| error.to_string())?;
        Ok(runs
            .into_iter()
            .map(|run| Run {
                id: run.id,
                // By the name the core writes it under, so that its type need not be named here.
                status: serde_json::to_value(&run.status).ok().and_then(|status| RunStatus::parse(status.as_str()?)).unwrap_or(RunStatus::Failed),
                by_hand: run.trigger == "manual",
                began: run.started_at.or(Some(run.created_at)).map(|at| at.timestamp_millis()),
                ended: run.ended_at.map(|at| at.timestamp_millis()),
                conversation: run.conversation_id,
                said: run.error.or(run.summary),
            })
            .collect())
    }

    /// Store an automation: a new one, or with `id` the one there is with
    /// what the form holds. What the form has no place for (the mode and
    /// options the agent runs with, a branch, pictures in the prompt) is
    /// kept as it was. Returns its id.
    pub async fn save_automation(&self, id: Option<i32>, wanted: crate::automations::Wanted) -> Result<i32, String> {
        use codeg_lib::commands::automation::{automation_create_core, automation_get_core, automation_update_core};
        use serde_json::json;
        let state = &self.state;
        let stored = match id {
            Some(id) => Some(automation_get_core(&state.db, id).await.map_err(|error| error.to_string())?),
            None => None,
        };
        let mut config = stored.as_ref().map_or_else(|| json!({ "action": "launch_session" }), |stored| stored.config.clone());
        let was = stored.as_ref().map(|stored| automation_prompt(&stored.config));
        if was.as_deref() != Some(wanted.prompt.as_str()) {
            config["prompt_blocks"] = json!([{ "type": "text", "text": wanted.prompt }]);
            config["display_text"] = json!(wanted.prompt);
        }
        let draft = json!({
            "name": wanted.name,
            "enabled": wanted.enabled,
            "trigger_kind": if wanted.cron.is_some() { "schedule" } else { "manual" },
            "cron": wanted.cron,
            "timezone": stored.as_ref().map_or_else(local_timezone, |stored| stored.timezone.clone()),
            "agent_type": wanted.agent,
            "root_folder_id": wanted.folder,
            "isolation": if wanted.own_worktree { "worktree_per_run" } else { "shared_in_root" },
            "branch": stored.as_ref().and_then(|stored| stored.branch.clone()),
            "is_remote_branch": stored.as_ref().is_some_and(|stored| stored.is_remote_branch),
            "config": config,
        });
        let draft = serde_json::from_value(draft).map_err(|error| error.to_string())?;
        let saved = match id {
            Some(id) => automation_update_core(&state.emitter, &state.db, id, draft).await,
            None => automation_create_core(&state.emitter, &state.db, draft).await,
        };
        saved.map(|info| info.id).map_err(|error| error.to_string())
    }

    /// Switch an automation on or off. Off, it keeps its schedule and runs
    /// only when started by hand.
    pub async fn set_automation_enabled(&self, id: i32, enabled: bool) -> Result<(), String> {
        codeg_lib::commands::automation::automation_set_enabled_core(&self.state.emitter, &self.state.db, id, enabled)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Delete an automation. What it has run so far is kept.
    pub async fn delete_automation(&self, id: i32) -> Result<(), String> {
        codeg_lib::commands::automation::automation_delete_core(&self.state.emitter, &self.state.db, id).await.map_err(|error| error.to_string())
    }

    /// Start an automation now, whatever its schedule. Returns the run's id.
    pub async fn run_automation(&self, id: i32) -> Result<i32, String> {
        codeg_lib::commands::automation::automation_run_now_core(id).await.map_err(|error| error.to_string())
    }

    /// Stop a run that is under way.
    pub async fn cancel_automation_run(&self, run: i32) -> Result<(), String> {
        codeg_lib::commands::automation::automation_cancel_run_core(run).await.map_err(|error| error.to_string())
    }

    /// When a cron line next comes due in this machine's time zone
    /// (milliseconds since the epoch), by the scheduler's own reckoning;
    /// `None` when never, and the core's words when it is no cron line.
    pub fn automation_next_run(&self, cron: &str) -> Result<Option<i64>, String> {
        codeg_lib::commands::automation::automation_compute_next_run_core(cron, &local_timezone())
            .map(|next| next.map(|at| at.timestamp_millis()))
            .map_err(|error| error.to_string())
    }

    /// The agents the user registered, with their whole definitions (which
    /// the form shows for changing).
    pub async fn custom_agents(&self) -> Result<Vec<crate::custom::Custom>, String> {
        let listed = codeg_lib::commands::custom_agents::acp_list_custom_agents_core(&self.state.db).await.map_err(|error| error.to_string())?;
        Ok(listed
            .into_iter()
            .map(|info| crate::custom::Custom {
                id: info.registry_id,
                agent: info.agent_type,
                name: info.name,
                version: info.version,
                kind: crate::custom::Kind::parse(&info.distribution_kind).unwrap_or(crate::custom::Kind::Npx),
                spec: serde_json::to_value(&info.spec).unwrap_or_default(),
                mcp: info.supports_mcp,
                probe: info.version_probe,
                problem: info.problem,
            })
            .collect())
    }

    /// Register an agent, or store a registered one again with what the
    /// form holds. What the form has no place for (its icon, what it says
    /// of skills, where it came from) is kept as it was.
    pub async fn save_custom_agent(&self, wanted: crate::custom::Custom) -> Result<(), String> {
        use codeg_lib::commands::custom_agents::{acp_list_custom_agents_core, acp_save_custom_agent_params_core, SaveCustomAgentParams};
        let state = &self.state;
        let stored = acp_list_custom_agents_core(&state.db).await.map_err(|error| error.to_string())?.into_iter().find(|info| info.registry_id == wanted.id);
        let params = SaveCustomAgentParams {
            registry_id: wanted.id,
            name: wanted.name,
            description: stored.as_ref().map(|info| info.description.clone()).unwrap_or_default(),
            version: wanted.version,
            distribution_kind: wanted.kind.key().to_string(),
            spec: serde_json::from_value(wanted.spec).map_err(|error| error.to_string())?,
            icon_url: stored.as_ref().and_then(|info| info.icon_url.clone()),
            skills_shared_store: stored.as_ref().is_some_and(|info| info.skills_shared_store),
            skills_dir: stored.as_ref().and_then(|info| info.skills_dir.clone()),
            // Left to the core: what is stored, or "by hand" for a new one.
            source: None,
            version_probe: wanted.probe,
            supports_mcp: Some(wanted.mcp),
        };
        acp_save_custom_agent_params_core(params, &state.db, &state.emitter).await.map_err(|error| error.to_string())
    }

    /// Take a registered agent off the list. Conversations had with it
    /// are kept, with what was said in them; it can only no longer be started.
    pub async fn remove_custom_agent(&self, id: String) -> Result<(), String> {
        codeg_lib::commands::custom_agents::acp_delete_custom_agent_core(id, false, &self.state.db, &self.state.emitter)
            .await
            .map_err(|error| error.to_string())
    }

    /// The name the core has for this platform in a definition's `binary` part.
    pub fn platform(&self) -> String {
        codeg_lib::commands::custom_agents::acp_current_platform_core()
    }

    /// The environment stored for each agent, as the application keeps it
    /// (not what the agent's own config files add to it).
    pub async fn agent_envs(&self) -> std::collections::HashMap<AgentType, BTreeMap<String, String>> {
        codeg_lib::db::service::agent_setting_service::list_map_by_agent_type(&self.state.db.conn)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(agent, setting)| {
                let env = setting.env_json.as_deref().and_then(|raw| serde_json::from_str::<BTreeMap<String, serde_json::Value>>(raw).ok());
                let env = env.unwrap_or_default().into_iter().filter_map(|(key, value)| Some((key, value.as_str()?.to_string()))).collect();
                (agent, env)
            })
            .collect()
    }

    /// Set the whole environment an agent is started with. Sessions that are
    /// open keep what they started with.
    pub async fn set_agent_env(&self, agent: AgentType, env: BTreeMap<String, String>) -> Result<(), String> {
        native_api::set_agent_env(agent, env, &self.state.db, &self.state.emitter).await.map_err(|error| error.to_string())
    }

    /// Set a variable of the environment an agent is started with, or with
    /// `None` take it out. Sessions that are open keep what they started with.
    pub async fn set_agent_env_var(&self, agent: AgentType, name: String, value: Option<String>) -> Result<(), String> {
        let mut env = self.agent_envs().await.remove(&agent).unwrap_or_default();
        match value {
            Some(value) => env.insert(name, value),
            None => env.remove(&name),
        };
        native_api::set_agent_env(agent, env, &self.state.db, &self.state.emitter).await.map_err(|error| error.to_string())
    }

    /// Offer an agent for new conversations, or stop offering it.
    pub async fn set_agent_enabled(&self, agent: AgentType, enabled: bool) -> Result<(), String> {
        native_api::set_agent_enabled(agent, enabled, &self.state.db, &self.state.emitter)
            .await
            .map_err(|error| error.to_string())
    }

    /// Every agent with what is installed of it, in the user's order. The
    /// core looks at the machine for this (npm's global directory, its own
    /// cache, programs on the PATH), so it is not instant. What the core
    /// knows of an agent's environment and config is left behind here: it
    /// can hold keys, and nothing on this side needs it yet.
    pub async fn agent_rows(&self) -> Result<Vec<crate::agents::AgentRow>, String> {
        use crate::agents::{AgentRow, Kind};
        let mut envs = self.agent_envs().await;
        let mut rows: Vec<AgentRow> = native_api::list_agents(&self.state.db)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|info| AgentRow {
                agent: info.agent_type,
                name: info.name,
                kind: Kind::parse(&info.distribution_type),
                available: info.available,
                enabled: info.enabled,
                order: info.sort_order,
                installed: info.installed_version,
                pinned: info.registry_version,
                adapter: info.is_acp_adapter,
                custom: info.custom_source.is_some(),
                // What looks like a secret is not handed on, only that it is there.
                env: envs
                    .remove(&info.agent_type)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(name, value)| {
                        let shown = crate::agents::shown_value(&name, &value);
                        (name, shown)
                    })
                    .collect(),
            })
            .collect();
        rows.sort_by_key(|row| row.order);
        Ok(rows)
    }

    /// The agents a new conversation is offered: those switched on, in the
    /// user's order. Read from the settings alone, without looking at what
    /// is installed.
    pub async fn agent_choices(&self) -> Vec<AgentType> {
        let settings = codeg_lib::db::service::agent_setting_service::list_map_by_agent_type(&self.state.db.conn)
            .await
            .unwrap_or_default();
        let mut agents: Vec<(i32, usize, AgentType)> = self
            .agents()
            .into_iter()
            .enumerate()
            // An agent with no settings yet is as the core would make it: on.
            .filter(|(_, agent)| settings.get(agent).is_none_or(|setting| setting.enabled))
            .map(|(index, agent)| (settings.get(&agent).map_or(index as i32, |setting| setting.sort_order), index, agent))
            .collect();
        agents.sort();
        agents.into_iter().map(|(_, _, agent)| agent).collect()
    }

    pub async fn language_settings(&self) -> SystemLanguageSettings {
        native_api::load_system_language_settings(&self.state.db.conn)
            .await
            .unwrap_or_default()
    }

    /// Store the language settings in the form the Tauri build reads.
    pub async fn set_language_settings(&self, settings: SystemLanguageSettings) -> Result<(), String> {
        let raw = serde_json::to_string(&settings).map_err(|error| error.to_string())?;
        app_metadata_service::upsert_value(&self.state.db.conn, native_api::SYSTEM_LANGUAGE_SETTINGS_KEY, &raw)
            .await
            .map_err(|error| error.to_string())?;
        codeg_lib::web::event_bridge::emit_event(
            &self.state.emitter,
            native_api::LANGUAGE_SETTINGS_UPDATED_EVENT,
            &settings,
        );
        Ok(())
    }

    /// Whether desktop notifications are sent: on until switched off.
    pub async fn notifications_enabled(&self) -> bool {
        !matches!(app_metadata_service::get_value(&self.state.db.conn, NOTIFICATIONS_KEY).await, Ok(Some(raw)) if raw == "off")
    }

    pub async fn set_notifications_enabled(&self, enabled: bool) -> Result<(), String> {
        app_metadata_service::upsert_value(&self.state.db.conn, NOTIFICATIONS_KEY, if enabled { "on" } else { "off" })
            .await
            .map_err(|error| error.to_string())
    }

    /// The fonts the user chose. What cannot be read is no choice.
    /// The chords the user has given actions in place of their defaults.
    pub async fn shortcuts(&self) -> crate::keys::Chosen {
        match app_metadata_service::get_value(&self.state.db.conn, SHORTCUTS_KEY).await {
            Ok(Some(raw)) => serde_json::from_str(&raw).unwrap_or_default(),
            _ => Default::default(),
        }
    }

    pub async fn set_shortcuts(&self, chosen: &crate::keys::Chosen) -> Result<(), String> {
        let raw = serde_json::to_string(chosen).map_err(|error| error.to_string())?;
        app_metadata_service::upsert_value(&self.state.db.conn, SHORTCUTS_KEY, &raw).await.map_err(|error| error.to_string())
    }

    /// Whether changes are shown side by side (else as one column).
    pub async fn diff_side_by_side(&self) -> bool {
        matches!(app_metadata_service::get_value(&self.state.db.conn, DIFF_SIDE_BY_SIDE_KEY).await, Ok(Some(stored)) if stored == "true")
    }

    pub async fn set_diff_side_by_side(&self, side_by_side: bool) -> Result<(), String> {
        let stored = if side_by_side { "true" } else { "false" };
        app_metadata_service::upsert_value(&self.state.db.conn, DIFF_SIDE_BY_SIDE_KEY, stored).await.map_err(|error| error.to_string())
    }

    pub async fn fonts(&self) -> crate::fonts::Fonts {
        match app_metadata_service::get_value(&self.state.db.conn, FONTS_KEY).await {
            Ok(Some(raw)) => serde_json::from_str(&raw).unwrap_or_default(),
            _ => Default::default(),
        }
    }

    pub async fn set_fonts(&self, fonts: &crate::fonts::Fonts) -> Result<(), String> {
        let raw = serde_json::to_string(fonts).map_err(|error| error.to_string())?;
        app_metadata_service::upsert_value(&self.state.db.conn, FONTS_KEY, &raw).await.map_err(|error| error.to_string())
    }

    pub async fn appearance(&self) -> Appearance {
        match app_metadata_service::get_value(&self.state.db.conn, APPEARANCE_MODE_KEY).await {
            Ok(Some(raw)) => Appearance::parse(&raw),
            _ => Appearance::System,
        }
    }

    pub async fn set_appearance(&self, appearance: Appearance) -> Result<(), String> {
        app_metadata_service::upsert_value(&self.state.db.conn, APPEARANCE_MODE_KEY, appearance.as_str())
            .await
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The core comes up against an empty directory, and what the shell
    /// writes can be read back the way the Tauri build would read it.
    #[tokio::test(flavor = "multi_thread")]
    async fn boots_on_an_empty_directory_and_round_trips_settings() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::boot(dir.path().to_path_buf()).await.expect("the core boots");
        assert!(dir.path().join("codeg.db").exists() || std::fs::read_dir(dir.path()).unwrap().count() > 0);

        let sidebar = core.sidebar().await.expect("an empty sidebar");
        assert!(sidebar.folders.is_empty() && sidebar.conversations.is_empty());

        assert_eq!(core.appearance().await, Appearance::System);
        core.set_appearance(Appearance::Dark).await.unwrap();
        assert_eq!(core.appearance().await, Appearance::Dark);

        use codeg_lib::models::system::{AppLocale, LanguageMode};
        let mut events = core.take_events().expect("the first take");
        // A later taker (a window opened again) hears what is said from then on.
        let mut later = core.take_events().expect("another, starting now");
        core.set_language_settings(SystemLanguageSettings { mode: LanguageMode::Manual, language: AppLocale::ZhCn })
            .await
            .unwrap();
        let stored = core.language_settings().await;
        assert_eq!((stored.mode, stored.language), (LanguageMode::Manual, AppLocale::ZhCn));
        let event = events.try_recv().expect("the change is announced");
        assert_eq!(event.channel, native_api::LANGUAGE_SETTINGS_UPDATED_EVENT);
        assert_eq!(later.try_recv().expect("to the later taker too").channel, native_api::LANGUAGE_SETTINGS_UPDATED_EVENT);
        // One who comes after the change does not hear of it.
        assert!(core.take_events().expect("a third").try_recv().is_err());
    }

    /// A core that has been told nothing keeps out of what is the
    /// machine's: it reads and writes none of the agents' own files, and
    /// finds no `bsk`. (This test runs in the developer's real home, which
    /// is the point: every call here is refused before it looks anywhere.)
    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_told_nothing_keeps_out_of_the_agents_own_files() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::boot(dir.path().to_path_buf()).await.expect("the core boots");
        let refused = "this run does not look into the agents' own directories";
        let (agent, scope) = (AgentType::ClaudeCode, SkillScope::Global);
        assert_eq!(core.agent_skills(agent, None).await.err().as_deref(), Some(refused));
        assert_eq!(core.read_agent_skill(agent, scope, "anything".into(), None).await.err().as_deref(), Some(refused));
        assert_eq!(core.save_agent_skill(agent, scope, "codeg-native-test".into(), "# no".into(), None).await.err().as_deref(), Some(refused));
        assert_eq!(core.delete_agent_skill(agent, scope, "anything".into(), None).await.err().as_deref(), Some(refused));
        assert_eq!(core.mcp_upsert("codeg-native-test".into(), serde_json::json!({ "command": "true" }), vec!["claude".into()]).await.err().as_deref(), Some(refused));
        assert_eq!(core.mcp_set_apps("codeg-native-test".into(), Vec::new()).await.err().as_deref(), Some(refused));
        assert_eq!(core.mcp_remove("codeg-native-test".into()).await.err().as_deref(), Some(refused));
        assert_eq!(core.browser_tool(), None);
        assert!(core.run_browser_tool(&["--version"], std::time::Duration::from_secs(1)).await.is_err());
    }
}
