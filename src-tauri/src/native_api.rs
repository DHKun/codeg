//! Entry points for the native desktop shell in `native/`.
//!
//! The native shell links this crate and calls it in-process. Nearly all of
//! what it needs is already `pub`. This module wraps the few pieces that are
//! crate-private, so that their visibility never has to change in the files
//! the upstream project maintains: one new file and one `pub mod` line are
//! the whole footprint. Nothing here adds behaviour of its own.
//!
//! Each addition is listed in `docs/native/CORE_PATCHES.md`.

use std::collections::BTreeMap;
use std::path::Path;

use sea_orm::DatabaseConnection;

use crate::acp::error::AcpError;
use crate::db::AppDatabase;

use crate::chat_channel::manager::ChatChannelManager;
use crate::commands::conversations::{self, ListAllConversationsOptions};
use crate::commands::system_settings;
use crate::models::system::SystemLanguageSettings;
use crate::models::{AgentType, DbConversationSummary};
use crate::web::event_bridge::EventEmitter;

/// The `app_metadata` key the language settings are stored under.
pub const SYSTEM_LANGUAGE_SETTINGS_KEY: &str = system_settings::SYSTEM_LANGUAGE_SETTINGS_KEY;

/// The `app_metadata` key what closing the window does is stored under, as
/// `{"behavior": "ask" | "minimize" | "exit"}`. The constant it repeats is in
/// `commands::system_settings` and exists only in the desktop build, so it
/// cannot be named here; the test at the end of this file, which the desktop
/// build runs, fails if the two ever differ.
pub const SYSTEM_CLOSE_BEHAVIOR_SETTINGS_KEY: &str = "system_close_behavior_settings";

/// `db::database_file_name`: the database's file in the data directory.
/// Whoever runs on a data directory holds a lock on `<this>.lock` beside it
/// for as long as it runs (see `automation::engine`).
pub fn database_file_name() -> &'static str {
    crate::db::database_file_name()
}

/// The event announcing that the language settings changed.
pub const LANGUAGE_SETTINGS_UPDATED_EVENT: &str = system_settings::LANGUAGE_SETTINGS_UPDATED_EVENT;

/// What the conversation list can be narrowed by; all optional.
#[derive(Default)]
pub struct ConversationFilter {
    pub folder_ids: Option<Vec<i32>>,
    pub agent_type: Option<AgentType>,
    pub search: Option<String>,
    pub sort_by: Option<String>,
    pub status: Option<String>,
    pub include_children: bool,
}

/// `commands::conversations::list_all_conversations_core`: the sidebar's
/// conversation list, including its refresh of Codex-generated titles.
pub async fn list_all_conversations(
    conn: &DatabaseConnection,
    emitter: &EventEmitter,
    chat_channel_manager: &ChatChannelManager,
    filter: ConversationFilter,
) -> Result<Vec<DbConversationSummary>, crate::app_error::AppCommandError> {
    conversations::list_all_conversations_core(
        conn,
        emitter,
        chat_channel_manager,
        ListAllConversationsOptions {
            folder_ids: filter.folder_ids,
            agent_type: filter.agent_type,
            search: filter.search,
            sort_by: filter.sort_by,
            status: filter.status,
            include_children: filter.include_children,
        },
    )
    .await
}

/// `commands::folders::git_commit_core`: stage `files` and commit them with
/// `message`, announcing the commit to whoever follows the folder. Returns
/// how many files were committed.
pub async fn git_commit(
    emitter: &EventEmitter,
    conn: &DatabaseConnection,
    folder_id: Option<i32>,
    path: &str,
    message: &str,
    files: &[String],
) -> Result<usize, crate::app_error::AppCommandError> {
    crate::commands::folders::git_commit_core(emitter, folder_id, conn, path, message, files)
        .await
        .map(|result| result.committed_files)
}

/// Start a shell in a pseudo-terminal, the way the web handler
/// `terminal_spawn` does: with the environment that lets git in it find the
/// accounts stored in Codeg, plus whatever the caller adds in `extra_env`.
/// The `terminal` module is private, so its spawn options cannot be named
/// from outside the crate.
pub fn spawn_terminal(
    manager: &crate::terminal::manager::TerminalManager,
    emitter: &EventEmitter,
    data_dir: &Path,
    terminal_id: String,
    working_dir: String,
    shell: Option<String>,
    extra_env: std::collections::HashMap<String, String>,
) -> Result<String, String> {
    let mut env = crate::commands::terminal::prepare_credential_env(data_dir).unwrap_or_default();
    env.extend(extra_env);
    manager
        .spawn_with_id(
            crate::terminal::manager::SpawnOptions {
                terminal_id,
                working_dir,
                owner_window_label: "main".to_string(),
                shell,
                initial_command: None,
                extra_env: Some(env),
                temp_files: Vec::new(),
            },
            emitter.clone(),
        )
        .map_err(|error| error.to_string())
}

/// Rename a conversation, the way the web handler `update_conversation_title`
/// does: store the title, broadcast the row, and pass the name on to any
/// chat channel thread bound to it.
pub async fn rename_conversation(
    conn: &DatabaseConnection,
    emitter: &EventEmitter,
    chat_channel_manager: &ChatChannelManager,
    conversation_id: i32,
    title: String,
) -> Result<(), crate::app_error::AppCommandError> {
    conversations::update_conversation_title_core(conn, conversation_id, title).await?;
    conversations::emit_conversation_upsert(emitter, conn, conversation_id).await;
    conversations::sync_conversation_title_to_channels_core(conn, chat_channel_manager, conversation_id).await;
    Ok(())
}

/// Pin or unpin a conversation, the way the web handler
/// `update_conversation_pinned` does: store it and broadcast the row.
pub async fn pin_conversation(
    conn: &DatabaseConnection,
    emitter: &EventEmitter,
    conversation_id: i32,
    pinned: bool,
) -> Result<(), crate::app_error::AppCommandError> {
    conversations::update_conversation_pinned_core(conn, conversation_id, pinned).await?;
    conversations::emit_conversation_upsert(emitter, conn, conversation_id).await;
    Ok(())
}

/// `commands::system_settings::load_system_language_settings`.
pub async fn load_system_language_settings(
    conn: &DatabaseConnection,
) -> Result<SystemLanguageSettings, crate::app_error::AppCommandError> {
    system_settings::load_system_language_settings(conn).await
}

/// `commands::acp::verify_agent_installed`: the guard a session runs before
/// connecting. A session must never trigger a download or an install.
pub async fn verify_agent_installed(agent_type: AgentType) -> Result<(), AcpError> {
    crate::commands::acp::verify_agent_installed(agent_type).await
}

/// `commands::acp::build_session_runtime_env`: the environment an agent
/// process is started with (provider keys, proxy, git credential helper).
pub async fn build_session_runtime_env(
    db: &AppDatabase,
    agent_type: AgentType,
    session_id: Option<&str>,
    data_dir: &Path,
) -> Result<BTreeMap<String, String>, AcpError> {
    crate::commands::acp::build_session_runtime_env(db, agent_type, session_id, data_dir).await
}

/// `commands::folders::clone_repository_core`: clone the repository at `url`
/// into `target_dir`, with the accounts stored in the app standing in for a
/// prompt.
pub async fn git_clone(
    url: &str,
    target_dir: &str,
    credentials: Option<crate::models::system::GitCredentials>,
    db: &AppDatabase,
    data_dir: &Path,
) -> Result<(), crate::app_error::AppCommandError> {
    crate::commands::folders::clone_repository_core(url, target_dir, credentials.as_ref(), db, data_dir).await
}

/// For a call to a git server that nobody is there to answer for (no
/// credentials were given, and no stored account is for that server): keep
/// git's own question from going to the desktop.
///
/// The core switches the terminal prompt off for these calls, so that a
/// server wanting credentials makes the call fail and the application can
/// ask in its own way. But git asks a third place before it gives up: the
/// program `SSH_ASKPASS` names, which a desktop session sets (KDE's is
/// `ksshaskpass`). There the question came up as a dialog of the desktop's,
/// with the call waiting on it for as long as nobody looked, and for ever
/// when the call was one nobody was watching (an automation's push).
///
/// Git is given the core's own answering script instead, with nothing to
/// answer with: the server refuses the empty name, and the call fails as
/// one that wants credentials. The user's credential helpers are asked
/// before any of this and are left as they are, and so is `SSH_ASKPASS`
/// itself, which ssh still needs for the passphrase of a key.
pub(crate) fn keep_git_from_asking_the_desktop(cmd: &mut tokio::process::Command, data_dir: &Path) {
    if let Ok(askpass) = crate::git_credential::ensure_askpass_script(data_dir) {
        cmd.env("GIT_ASKPASS", askpass).env("CODEG_GIT_USERNAME", "").env("CODEG_GIT_PASSWORD", "");
    }
}

/// Whether a call to a git server failed because the server wanted to know
/// who was asking and nothing it was told satisfied it: the core's own
/// classing of git's words (`classify_remote_git_error`), read off the
/// error's code, which cannot be named outside this crate.
pub fn wants_credentials(error: &crate::app_error::AppCommandError) -> bool {
    matches!(error.code, crate::app_error::AppErrorCode::AuthenticationFailed)
}

/// `commands::folders::git_fetch_core`: fetch every remote of the repository
/// at `path`, with the accounts stored in the app standing in for a prompt.
///
/// With `credentials` (here and in the two calls below) those are used
/// for this one call, in place of whatever account is stored.
pub async fn git_fetch(
    path: &str,
    credentials: Option<crate::models::system::GitCredentials>,
    db: &AppDatabase,
    data_dir: &Path,
) -> Result<String, crate::app_error::AppCommandError> {
    crate::commands::folders::git_fetch_core(path, credentials.as_ref(), db, data_dir).await
}

/// `commands::folders::git_pull_core`: fetch and bring the checked-out branch
/// up to its upstream. Returns how many files changed, and the conflict when
/// there is one, as `(files, files in conflict)`.
pub async fn git_pull(
    path: &str,
    credentials: Option<crate::models::system::GitCredentials>,
    db: &AppDatabase,
    data_dir: &Path,
) -> Result<(usize, Vec<String>), crate::app_error::AppCommandError> {
    let pulled = crate::commands::folders::git_pull_core(path, credentials.as_ref(), db, data_dir).await?;
    let conflicts = pulled.conflict.filter(|conflict| conflict.has_conflicts).map(|conflict| conflict.conflicted_files);
    Ok((pulled.updated_files, conflicts.unwrap_or_default()))
}

/// `commands::folders::git_push_core`: push the checked-out branch to the
/// remote it tracks (setting one up on the first push). Returns how many
/// commits went, and whether the tracking was set up by this push.
pub async fn git_push(
    data_dir: &Path,
    emitter: &EventEmitter,
    folder_id: Option<i32>,
    path: &str,
    credentials: Option<crate::models::system::GitCredentials>,
    db: &AppDatabase,
) -> Result<(usize, bool), crate::app_error::AppCommandError> {
    let pushed = crate::commands::folders::git_push_core(data_dir, emitter, folder_id, path, None, None, credentials.as_ref(), db).await?;
    Ok((pushed.pushed_commits, pushed.upstream_set))
}

/// `commands::system_settings::load_system_terminal_settings`: the shell new
/// terminals start (`None` for the system's own) and the command-colour
/// switch stored beside it.
pub async fn load_terminal_settings(
    conn: &DatabaseConnection,
) -> Result<crate::models::system::SystemTerminalSettings, crate::app_error::AppCommandError> {
    system_settings::load_system_terminal_settings(conn).await
}

/// `commands::system_settings::set_system_terminal_settings_core`: store the
/// terminal settings, hand the shell to the runtime that runs command lines
/// for agents, and announce the change.
pub async fn set_terminal_settings(
    conn: &DatabaseConnection,
    manager: &crate::acp::manager::ConnectionManager,
    emitter: &EventEmitter,
    settings: crate::models::system::SystemTerminalSettings,
) -> Result<crate::models::system::SystemTerminalSettings, crate::app_error::AppCommandError> {
    let config = manager.terminal_shell_config();
    system_settings::set_system_terminal_settings_core(conn, &config, emitter, settings).await
}

/// `commands::system_settings::load_system_proxy_settings`: the proxy the
/// app's requests and the agents it starts go through, as stored.
pub async fn load_proxy_settings(
    conn: &DatabaseConnection,
) -> Result<crate::models::system::SystemProxySettings, crate::app_error::AppCommandError> {
    system_settings::load_system_proxy_settings(conn).await
}

/// Store the proxy settings and put them into this process's environment,
/// the way the web handler `update_system_proxy_settings` does: checked and
/// given an explicit scheme first, so that what is stored, what is shown
/// back and what a child process inherits are the same string.
pub async fn set_proxy_settings(
    conn: &DatabaseConnection,
    settings: crate::models::system::SystemProxySettings,
) -> Result<crate::models::system::SystemProxySettings, crate::app_error::AppCommandError> {
    use crate::app_error::AppCommandError;
    let settings = system_settings::normalize_proxy_settings(settings)?;
    let serialized = serde_json::to_string(&settings)
        .map_err(|e| AppCommandError::invalid_input("Failed to serialize proxy settings").with_detail(e.to_string()))?;
    crate::db::service::app_metadata_service::upsert_value(conn, system_settings::SYSTEM_PROXY_SETTINGS_KEY, &serialized)
        .await
        .map_err(AppCommandError::from)?;
    crate::network::proxy::apply_system_proxy_settings(&settings)?;
    Ok(settings)
}

/// `commands::version_control::detect_git_core`: the git this machine has
/// (or the one the settings name), with its version.
pub async fn detect_git(conn: &DatabaseConnection) -> Result<crate::models::GitDetectResult, crate::app_error::AppCommandError> {
    crate::commands::version_control::detect_git_core(conn).await
}

/// Store the list of accounts git servers are signed in to, the way the
/// desktop command `update_github_accounts` does (it exists only in the
/// desktop build): as JSON under the `github_accounts` key, which is where
/// `git_credential::load_github_accounts` and the forge code read it. The
/// tokens are not in it; they are kept by `keyring_store`.
pub async fn save_accounts(
    conn: &DatabaseConnection,
    settings: &crate::models::GitHubAccountsSettings,
) -> Result<(), crate::app_error::AppCommandError> {
    use crate::app_error::AppCommandError;
    let serialized = serde_json::to_string(settings)
        .map_err(|e| AppCommandError::invalid_input("Failed to serialize GitHub accounts").with_detail(e.to_string()))?;
    crate::db::service::app_metadata_service::upsert_value(conn, "github_accounts", &serialized)
        .await
        .map_err(AppCommandError::from)
}

/// `commands::system_settings::resolve_effective_shell`: what a terminal
/// opened with this stored choice would start.
pub fn effective_terminal_shell(default_shell: Option<&str>) -> String {
    system_settings::resolve_effective_shell(default_shell)
}

/// `commands::system_settings::probe_terminal_shell_path_core`: whether a
/// path, or a name looked up on the search path, is a program on this host.
pub fn terminal_shell_exists(path: &str) -> bool {
    system_settings::probe_terminal_shell_path_core(path)
}

/// The channel install and uninstall progress is reported on, as
/// `{task_id, kind: started | log | completed | failed, payload}`.
pub const AGENT_INSTALL_EVENT: &str = "app://agent-install";

/// The channel that says the agents' settings or installed state changed.
pub const AGENTS_UPDATED_EVENT: &str = "app://acp-agents-updated";

/// `commands::acp::acp_list_agents_core`: every agent with what is installed
/// of it and how it is set up. The entries carry the agent's environment,
/// which can hold API keys.
pub async fn list_agents(db: &AppDatabase) -> Result<Vec<crate::acp::types::AcpAgentInfo>, AcpError> {
    crate::commands::acp::acp_list_agents_core(db).await
}

/// Install an agent at the version the registry pins, the way the settings
/// page does for each kind of distribution: the npm package
/// (`acp_prepare_npx_agent_core`), the downloaded binary
/// (`acp_download_agent_binary_core`), or, for an agent run through `uvx`,
/// the `uv` tool itself (`acp_install_uv_tool_core`). With `replace`, what is
/// there is removed first (an upgrade). Returns the version found afterwards.
/// Progress is reported on [`AGENT_INSTALL_EVENT`] under `task_id`.
pub async fn install_agent(
    agent_type: AgentType,
    replace: bool,
    task_id: String,
    db: &AppDatabase,
    emitter: &EventEmitter,
) -> Result<Option<String>, AcpError> {
    use crate::acp::registry::{self, AgentDistribution};
    use crate::commands::acp;
    match registry::get_agent_meta(agent_type).distribution {
        AgentDistribution::Npx { .. } => {
            acp::acp_prepare_npx_agent_core(agent_type, None, None, replace, task_id, db, emitter).await.map(Some)
        }
        AgentDistribution::Binary { .. } => {
            if replace {
                acp::acp_clear_binary_cache(agent_type).await?;
            }
            acp::acp_download_agent_binary_core(agent_type, None, task_id, emitter).await?;
            acp::acp_detect_agent_local_version_core(agent_type, &db.conn, emitter).await
        }
        AgentDistribution::Uvx { .. } => {
            acp::acp_install_uv_tool_core(task_id, emitter).await?;
            acp::acp_detect_agent_local_version_core(agent_type, &db.conn, emitter).await
        }
    }
}

/// `commands::acp::acp_uninstall_agent_core`: remove what was installed of an
/// agent (the global npm package, the downloaded binary, or the prepared
/// `uvx` environment).
pub async fn uninstall_agent(
    agent_type: AgentType,
    task_id: String,
    db: &AppDatabase,
    emitter: &EventEmitter,
) -> Result<(), AcpError> {
    crate::commands::acp::acp_uninstall_agent_core(agent_type, task_id, db, emitter).await
}

/// Turn an agent on or off, leaving the rest of its settings as they are.
///
/// The settings page does this through `acp_update_agent_preferences_core`,
/// which takes the whole of an agent's preferences and also rewrites the
/// agent's own config files from them. The native shell has no editor for
/// those yet, so it writes the one column, through the same service, and
/// announces it the same way.
pub async fn set_agent_enabled(
    agent_type: AgentType,
    enabled: bool,
    db: &AppDatabase,
    emitter: &EventEmitter,
) -> Result<(), AcpError> {
    patch_agent_setting(agent_type, db, |patch| patch.enabled = enabled).await?;
    crate::commands::acp::emit_acp_agents_updated(emitter, "preferences_updated", Some(agent_type));
    Ok(())
}

/// Store the environment an agent is started with, leaving the rest of its
/// settings as they are.
///
/// The settings page does this through `acp_update_agent_env_core`, which
/// with a model provider bound to the agent also rewrites the agent's own
/// config files from that provider. So does this, for an agent that is
/// bound: the provider's models stay what the provider says. For one that
/// is not it writes the one column, through the same service and in the
/// same form (`None` for an empty map), and announces it the same way. A
/// session that is running keeps the environment it was started with.
pub async fn set_agent_env(
    agent_type: AgentType,
    env: BTreeMap<String, String>,
    db: &AppDatabase,
    emitter: &EventEmitter,
) -> Result<(), AcpError> {
    let stored = stored_agent_setting(agent_type, db).await?;
    if stored.model_provider_id.is_some() {
        return crate::commands::acp::acp_update_agent_env_core(
            agent_type,
            stored.enabled,
            env,
            stored.model_provider_id,
            db,
            emitter,
        )
        .await;
    }
    let env_json = if env.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&env).map_err(|error| AcpError::protocol(error.to_string()))?)
    };
    patch_agent_setting(agent_type, db, |patch| patch.env_json = env_json).await?;
    crate::commands::acp::emit_acp_agents_updated(emitter, "env_updated", Some(agent_type));
    Ok(())
}

/// `commands::backup::core::create_backup_core`, called the way the desktop
/// command `backup_create` calls it (that command exists only in the build
/// with Tauri): the live places of every part the application keeps are
/// resolved here, and the archive is written to `dest` (to a `.part` beside
/// it first). With a passphrase the archive is encrypted. Not cancellable
/// from here.
pub async fn create_backup(
    db: &AppDatabase,
    data_dir: &Path,
    include_external_transcripts: bool,
    passphrase: Option<String>,
    dest: &Path,
    emitter: &EventEmitter,
) -> Result<crate::commands::backup::manifest::BackupManifest, crate::app_error::AppCommandError> {
    use crate::commands::backup::core::{create_backup_core, BackupInputs, BackupOptions};
    let inputs = BackupInputs {
        conn: &db.conn,
        data_dir,
        live_roots: crate::commands::backup::sections::LiveRoots::resolve(data_dir),
        app_version: env!("CARGO_PKG_VERSION"),
        runtime_label: "desktop",
    };
    let options = BackupOptions { include_external_transcripts, passphrase };
    let cancel = tokio_util::sync::CancellationToken::new();
    create_backup_core(inputs, options, dest, emitter, &uuid::Uuid::new_v4().to_string(), &cancel).await
}

/// The desktop command `backup_restore_stage`, step for step: the archive
/// that was opened under `source_id` is extracted, checked and laid ready
/// (`stage_restore_core`), the agents' own sessions in it are left where
/// they are in the archive or put in a directory of their own beside the
/// data (`dispatch_external_after_stage`; putting them over the agents' own
/// files is not offered from here), and the opened copy is let go. Nothing
/// that is live changes: what was laid ready takes its place when the
/// database is next opened (`db::init_database`).
pub async fn stage_restore(
    source_id: &str,
    sessions_beside: bool,
    data_dir: &Path,
    connections: &crate::acp::manager::ConnectionManager,
    emitter: &EventEmitter,
) -> Result<crate::commands::backup::restore::StagedRestore, crate::app_error::AppCommandError> {
    use crate::commands::backup::restore::{dispatch_external_after_stage, stage_restore_core, ExternalRestoreMode};
    use crate::commands::backup::source::{release_source_core, resolve_prepared_zip};
    let zip = resolve_prepared_zip(data_dir, source_id)?;
    let cancel = tokio_util::sync::CancellationToken::new();
    let mut staged = stage_restore_core(&zip, data_dir, emitter, &uuid::Uuid::new_v4().to_string(), &cancel).await?;
    let mode = match sessions_beside {
        true => ExternalRestoreMode::SideLocation,
        false => ExternalRestoreMode::Skip,
    };
    dispatch_external_after_stage(&mut staged, data_dir, connections, mode, &cancel).await;
    let _ = release_source_core(data_dir, source_id);
    Ok(staged)
}

/// `commands::acp::acp_update_agent_config_and_refresh`: write an agent's own
/// config file through the core, which checks the text and writes it the
/// way that agent's file is written (merged for Claude Code and Gemini,
/// whole for the others), then tells the sessions of that agent that are
/// running that what they were started with is stale. Returns how many
/// those are. Only the texts and Codex's structured settings that the
/// native shell has an editor for are taken; the rest of that function's
/// arguments are passed as "nothing to write". `codex_auth_json` replaces
/// Codex's `auth.json` whole (a sign-in); `codex_model_catalog` is the
/// compact list of Codex's models the core expands into its catalog file.
/// `grok_structured` and `cursor_structured` are the settings the core
/// merges into Grok's and Cursor's files, as their panels send them.
#[allow(clippy::too_many_arguments)]
pub async fn update_agent_config(
    agent_type: AgentType,
    config_json: Option<String>,
    codex_auth_json: Option<String>,
    codex_config_toml: Option<String>,
    codex_model_catalog: Option<String>,
    codex_sandbox: Option<crate::acp::types::CodexSandboxStructuredConfig>,
    grok_config_toml: Option<String>,
    grok_structured: Option<crate::acp::types::GrokStructuredConfig>,
    cursor_cli_config_json: Option<String>,
    cursor_structured: Option<crate::acp::types::CursorStructuredConfig>,
    db: &AppDatabase,
    manager: &crate::acp::manager::ConnectionManager,
    data_dir: &Path,
    emitter: &EventEmitter,
) -> Result<usize, AcpError> {
    crate::commands::acp::acp_update_agent_config_and_refresh(
        agent_type,
        config_json,
        None,
        codex_auth_json,
        codex_config_toml,
        codex_model_catalog,
        codex_sandbox,
        grok_config_toml,
        grok_structured,
        cursor_cli_config_json,
        cursor_structured,
        db,
        manager,
        data_dir,
        emitter,
    )
    .await
}

/// What the native shell's form for Kimi Code sends: the fields of
/// `commands::acp::KimiCodeConfigUpdate` (`pub(crate)`), one for one.
/// `mode` is `apikey` (a codeg-managed provider block, and the gate token
/// `kimi acp` wants seeded), `login` (both taken out, so a real `kimi
/// login` governs) or `raw` (`raw_config_toml` written whole).
#[derive(Debug, Clone, Default)]
pub struct KimiConfig {
    pub mode: String,
    pub interface_type: Option<String>,
    pub auth_type: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub max_context_size: Option<i64>,
    pub vertex_project: Option<String>,
    pub vertex_location: Option<String>,
    pub raw_config_toml: Option<String>,
    pub reasoning_enabled: Option<bool>,
    pub always_thinking: Option<bool>,
    pub support_efforts: Option<Vec<String>>,
    pub default_effort: Option<String>,
}

/// `commands::acp::acp_update_kimi_code_config_and_refresh` (`pub(crate)`):
/// write Kimi Code's config and gate token as the settings page does, and
/// say how many running Kimi sessions are left on what they were started with.
pub async fn update_kimi_config(
    config: KimiConfig,
    db: &AppDatabase,
    manager: &crate::acp::manager::ConnectionManager,
    data_dir: &Path,
    emitter: &EventEmitter,
) -> Result<usize, AcpError> {
    let update = crate::commands::acp::KimiCodeConfigUpdate {
        mode: config.mode,
        interface_type: config.interface_type,
        auth_type: config.auth_type,
        base_url: config.base_url,
        api_key: config.api_key,
        model: config.model,
        max_context_size: config.max_context_size,
        vertex_project: config.vertex_project,
        vertex_location: config.vertex_location,
        raw_config_toml: config.raw_config_toml,
        reasoning_enabled: config.reasoning_enabled,
        always_thinking: config.always_thinking,
        support_efforts: config.support_efforts,
        default_effort: config.default_effort,
    };
    crate::commands::acp::acp_update_kimi_code_config_and_refresh(update, db, manager, data_dir, emitter).await
}

/// `commands::acp::acp_fetch_kimi_models_core` (`pub(crate)`): the models an
/// API key may use at an endpoint, by asking the endpoint (`<base>/models`).
pub async fn fetch_kimi_models(base_url: &str, api_key: &str) -> Result<Vec<String>, AcpError> {
    crate::commands::acp::acp_fetch_kimi_models_core(base_url, api_key).await
}

/// What the native shell's form for Pi sends: `commands::acp::PiConfigUpdate`
/// (`pub(crate)`), field for field.
#[derive(Debug, Clone, Default)]
pub struct PiConfig {
    pub provider: String,
    pub model: String,
    pub thinking_level: Option<String>,
    pub api_key: Option<String>,
    pub custom_base_url: Option<String>,
    pub custom_api: Option<String>,
    pub model_reasoning: Option<crate::commands::acp::PiModelReasoningSpec>,
}

/// `commands::acp::acp_update_pi_config_core` (`pub(crate)`): Pi's provider,
/// model and thinking level into its `settings.json`, a key into its
/// `auth.json`, a provider of one's own into its `models.json`, in the
/// directory its runtime points at.
pub async fn update_pi_config(config: PiConfig, db: &AppDatabase, emitter: &EventEmitter) -> Result<(), AcpError> {
    let update = crate::commands::acp::PiConfigUpdate {
        provider: config.provider,
        model: config.model,
        thinking_level: config.thinking_level,
        api_key: config.api_key,
        custom_base_url: config.custom_base_url,
        custom_api: config.custom_api,
        model_reasoning: config.model_reasoning,
    };
    crate::commands::acp::acp_update_pi_config_core(update, db, emitter).await
}

/// `commands::acp::load_pi_config_for_db` (`pub(crate)`): what Pi's files
/// say, read from the directory its runtime points at.
pub async fn load_pi_config(db: &AppDatabase) -> Result<crate::commands::acp::PiConfigProjection, AcpError> {
    crate::commands::acp::load_pi_config_for_db(db).await
}

/// `commands::acp::acp_validate_pi_command_core` (`pub(crate)`): whether a
/// command for Pi is found, where, and what version it says it is (which
/// runs it).
pub fn validate_pi_command(command: String) -> crate::commands::acp::PiCommandValidation {
    crate::commands::acp::acp_validate_pi_command_core(command)
}

/// `commands::acp::acp_pi_list_trust_entries_core` (`pub(crate)`): the
/// directories pi has been told to trust or not, from its `trust.json`.
pub async fn pi_trust_entries(db: &AppDatabase) -> Result<Vec<crate::commands::acp::PiTrustEntry>, AcpError> {
    crate::commands::acp::acp_pi_list_trust_entries_core(db).await
}

/// `commands::acp::acp_pi_set_project_trust_core` (`pub(crate)`): trust a
/// directory, refuse it, or with `None` take the decision back.
pub async fn set_pi_trust(db: &AppDatabase, workspace: String, trusted: Option<bool>) -> Result<(), AcpError> {
    crate::commands::acp::acp_pi_set_project_trust_core(db, workspace, trusted).await
}

/// `commands::acp::acp_install_pi_binary_core` and
/// `acp_uninstall_pi_binary_core` (`pub(crate)`): the pi package installed
/// into the global npm directory, or taken out of it, reported on the
/// agents' install channel under `task_id`.
pub async fn install_pi_binary(install: bool, task_id: String, emitter: &EventEmitter) -> Result<(), AcpError> {
    match install {
        true => crate::commands::acp::acp_install_pi_binary_core(task_id, emitter).await,
        false => crate::commands::acp::acp_uninstall_pi_binary_core(task_id, emitter).await,
    }
}

/// `commands::acp::acp_sync_antigravity_settings_core` (`pub(crate)`): write
/// the sign-in method Antigravity's environment records into the
/// `settings.json` its server reads, and say whether that was done.
pub async fn sync_antigravity_settings(db: &AppDatabase) -> Result<crate::acp::connection::AntigravitySyncReport, AcpError> {
    crate::commands::acp::acp_sync_antigravity_settings_core(db).await
}

/// `commands::acp::acp_antigravity_login_start_core` (`pub(crate)`): begin a
/// Google sign-in for Antigravity whose link can be opened anywhere.
pub async fn antigravity_login_start(db: &AppDatabase, method: String) -> Result<crate::acp::antigravity_login::AntigravityLoginStart, AcpError> {
    crate::commands::acp::acp_antigravity_login_start_core(db, method).await
}

/// `commands::acp::acp_antigravity_login_finish_core` (`pub(crate)`): deliver
/// the address the user's browser was sent to.
pub async fn antigravity_login_finish(handle: String, redirect: String) -> Result<crate::acp::antigravity_login::AntigravityLoginOutcome, AcpError> {
    crate::commands::acp::acp_antigravity_login_finish_core(handle, redirect).await
}

/// `commands::acp::acp_antigravity_login_cancel_core` (`pub(crate)`).
pub async fn antigravity_login_cancel(handle: String) -> Result<(), AcpError> {
    crate::commands::acp::acp_antigravity_login_cancel_core(handle).await
}

/// `commands::acp::acp_antigravity_sign_out_core` (`pub(crate)`): the saved
/// credential taken away, after the Antigravity sessions that would write it
/// back are ended.
pub async fn antigravity_sign_out(db: &AppDatabase, manager: &crate::acp::manager::ConnectionManager) -> Result<crate::acp::connection::AntigravitySyncReport, AcpError> {
    crate::commands::acp::acp_antigravity_sign_out_core(db, manager).await
}

/// What the native shell's form for Hermes sends:
/// `commands::acp::HermesConfigUpdate` (`pub(crate)`), field for field.
#[derive(Debug, Clone, Default)]
pub struct HermesConfig {
    pub provider: String,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub raw_config_yaml: Option<String>,
}

/// `commands::acp::acp_update_hermes_config_core` (`pub(crate)`): Hermes's
/// provider and model into its `config.yaml`, its key into its `.env` (or a
/// custom endpoint's inline), or the `config.yaml` written whole.
pub fn update_hermes_config(config: HermesConfig, emitter: &EventEmitter) -> Result<(), AcpError> {
    let update = crate::commands::acp::HermesConfigUpdate {
        provider: config.provider,
        api_key: config.api_key,
        model: config.model,
        base_url: config.base_url,
        raw_config_yaml: config.raw_config_yaml,
    };
    crate::commands::acp::acp_update_hermes_config_core(update, emitter)
}

/// The names an agent's environment carries a model provider's address and
/// key under, for the agents the native shell binds providers to. They
/// repeat two rows of `commands::acp::agent_env_keys`, which is private;
/// `native/tests/settings.rs` binds, changes and unbinds a provider and
/// fails if anything of it is left behind under some other name.
fn provider_address_and_key_names(agent_type: AgentType) -> Option<[&'static str; 2]> {
    match agent_type {
        AgentType::ClaudeCode => Some(["ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"]),
        AgentType::Gemini => Some(["GOOGLE_GEMINI_BASE_URL", "GEMINI_API_KEY"]),
        AgentType::Codex => Some(["OPENAI_BASE_URL", "OPENAI_API_KEY"]),
        _ => None,
    }
}

/// Whether the native shell binds model providers to this agent, and takes
/// them off again: the three agents a provider can be made for.
pub fn binds_model_providers(agent_type: AgentType) -> bool {
    provider_address_and_key_names(agent_type).is_some()
}

/// The name Codex's `config.toml` knows the provider of the application's
/// making by (`model_provider = "codeg"`, `[model_providers.codeg]`). The
/// core writes it in `commands::acp::cascade_update_agent_config`, where it
/// is a literal.
const CODEX_PROVIDER: &str = "codeg";

/// Codex's `auth.json` as text, with the key of a provider signing in:
/// the mark that says "sign in through ChatGPT" is taken out, which is what
/// the web front end does when a key or a provider is chosen. Text that is
/// no JSON object is returned as it came.
pub(crate) fn codex_auth_with_key(auth: &str) -> String {
    let Ok(serde_json::Value::Object(mut auth)) = serde_json::from_str(auth) else {
        return auth.to_string();
    };
    auth.remove("auth_mode");
    serde_json::to_string_pretty(&serde_json::Value::Object(auth)).unwrap_or_default()
}

/// Codex's `auth.json` as text, signed in through ChatGPT again: the mark
/// is put back and the key is null, as Codex itself writes the file for a
/// ChatGPT sign-in and as the web front end leaves it when "official
/// subscription" is chosen. The tokens of that sign-in, and whatever else
/// the file holds, are left.
pub(crate) fn codex_auth_without_key(auth: &str) -> String {
    let mut auth = match serde_json::from_str(auth) {
        Ok(serde_json::Value::Object(auth)) => auth,
        _ => serde_json::Map::new(),
    };
    auth.insert("auth_mode".to_string(), serde_json::Value::String("chatgpt".to_string()));
    auth.insert("OPENAI_API_KEY".to_string(), serde_json::Value::Null);
    for other in ["OPENAI_API_TOKEN", "API_KEY"] {
        auth.remove(other);
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(auth)).unwrap_or_default()
}

/// Codex's `config.toml` as text, without the provider of the
/// application's making: the root `model_provider` where it names that
/// provider, its table under `model_providers`, and the root `model` where
/// it is the one the provider gave. The rest keeps its comments and its
/// layout, as far as binding left any (the core's own writer reflows the
/// file); a comment that stands directly above a line taken out goes with it.
pub(crate) fn codex_config_without_provider(config: &str, provider_model: Option<&str>) -> Result<String, AcpError> {
    let mut document = config
        .parse::<toml_edit::Document>()
        .map_err(|error| AcpError::protocol(format!("codex config.toml cannot be read: {error}")))?;
    if document.get("model_provider").and_then(|name| name.as_str()) == Some(CODEX_PROVIDER) {
        document.remove("model_provider");
    }
    let emptied = match document.get_mut("model_providers").and_then(|providers| providers.as_table_like_mut()) {
        Some(providers) => {
            providers.remove(CODEX_PROVIDER);
            providers.is_empty()
        }
        None => false,
    };
    if emptied {
        document.remove("model_providers");
    }
    let given = provider_model.map(str::trim).filter(|model| !model.is_empty());
    if given.is_some() && document.get("model").and_then(|model| model.as_str()) == given {
        document.remove("model");
    }
    Ok(document.to_string())
}

/// Codex's own files as they are now: `auth.json` and `config.toml`, as
/// text. Read through the core's listing of the agents, which is the one
/// place that knows where Codex keeps them.
async fn codex_files(db: &AppDatabase) -> Result<(String, String), AcpError> {
    let agents = crate::commands::acp::acp_list_agents_core(db).await?;
    let codex = agents
        .into_iter()
        .find(|agent| agent.agent_type == AgentType::Codex)
        .ok_or_else(|| AcpError::protocol("codex is not among the agents"))?;
    Ok((codex.codex_auth_json.unwrap_or_default(), codex.codex_config_toml.unwrap_or_default()))
}

/// Write Codex's own files: either text, both, or with `forget_catalog`
/// the model catalog a provider had generated as well.
async fn write_codex_files(
    auth: Option<String>,
    config: Option<String>,
    forget_catalog: bool,
    emitter: &EventEmitter,
) -> Result<(), AcpError> {
    crate::commands::acp::acp_update_agent_config_core(
        AgentType::Codex,
        None,
        None,
        auth,
        config,
        forget_catalog.then(String::new),
        None,
        None,
        None,
        None,
        None,
        emitter,
    )
    .await
}

/// Bind an agent to a model provider, leaving the rest of its settings as
/// they are: `commands::acp::acp_update_agent_env_and_refresh` with the
/// stored switch and environment. The core makes the provider's models the
/// agent's, writes what the agent's own config file needs of the provider
/// (for Claude Code the address, the key and the models, into the `env` of
/// `~/.claude/settings.json`), and tells the sessions of that agent that are
/// running that what they were started with is stale. Returns how many
/// those are.
pub async fn bind_model_provider(
    agent_type: AgentType,
    provider_id: i32,
    db: &AppDatabase,
    manager: &crate::acp::manager::ConnectionManager,
    data_dir: &Path,
    emitter: &EventEmitter,
) -> Result<usize, AcpError> {
    if !binds_model_providers(agent_type) {
        return Err(AcpError::protocol(format!(
            "model providers are not bound to {agent_type} from here"
        )));
    }
    let stored = stored_agent_setting(agent_type, db).await?;
    let stale = crate::commands::acp::acp_update_agent_env_and_refresh(
        agent_type,
        stored.enabled,
        env_of(&stored),
        Some(provider_id),
        db,
        manager,
        data_dir,
        emitter,
    )
    .await?;
    if agent_type == AgentType::Codex {
        // Binding leaves Codex's models as the provider's. Its address and
        // key go into Codex's own files the way a change to a bound provider
        // puts them there (`model_provider = "codeg"` with its table, and the
        // key in `auth.json`): the web front end writes the same from its
        // Codex panel. Then the key is what signs in, not ChatGPT.
        let provider = crate::db::service::model_provider_service::get_by_id(&db.conn, provider_id)
            .await
            .map_err(|error| AcpError::protocol(error.to_string()))?
            .ok_or_else(|| AcpError::protocol(format!("model provider not found: {provider_id}")))?;
        crate::commands::acp::cascade_update_model_provider(
            db,
            provider_id,
            &provider.api_url,
            &provider.api_key,
            provider.model.as_deref(),
            emitter,
        )
        .await?;
        let (auth, _) = codex_files(db).await?;
        write_codex_files(Some(codex_auth_with_key(&auth)), None, false, emitter).await?;
    }
    Ok(stale)
}

/// Take an agent off its model provider, back to signing in the agent's own
/// way. What binding (and a later change of the provider) put into the
/// agent's stored environment and into the `env` of its own config file
/// (the address, the key, the models) is taken out of both; everything
/// else in either is left. The web front end does the same from its
/// settings panel when "official subscription" is chosen, by editing the
/// config text and saving it through `acp_update_agent_config_core`, which
/// is what writes the file here too. Returns how many running sessions are
/// left on stale configuration.
pub async fn unbind_model_provider(
    agent_type: AgentType,
    db: &AppDatabase,
    manager: &crate::acp::manager::ConnectionManager,
    data_dir: &Path,
    emitter: &EventEmitter,
) -> Result<usize, AcpError> {
    let Some(address_and_key) = provider_address_and_key_names(agent_type) else {
        return Err(AcpError::protocol(format!(
            "model providers are not bound to {agent_type} from here"
        )));
    };
    let mut names: Vec<String> = address_and_key.iter().map(|name| name.to_string()).collect();
    names.extend(crate::commands::acp::parse_provider_model(agent_type, None).into_keys());

    let stored = stored_agent_setting(agent_type, db).await?;
    let mut env = env_of(&stored);
    for name in &names {
        env.remove(name);
    }
    if agent_type == AgentType::Codex {
        // Codex keeps a provider in two files of its own, neither of them
        // JSON to merge a patch into: both are read, the provider is taken
        // out of each, and they are written back with the model catalog the
        // provider had generated forgotten. The root `model` binding wrote
        // is the provider's default, worked out as binding works it out
        // (`default_slug_for_env`): a provider for Codex stores a list of
        // models, of which a bare name is the older form.
        let provider_model = match stored.model_provider_id {
            Some(id) => crate::db::service::model_provider_service::get_by_id(&db.conn, id)
                .await
                .ok()
                .flatten()
                .and_then(|provider| provider.model)
                .and_then(|model| {
                    let models = crate::acp::codex_model_catalog::parse_model_config(Some(&model));
                    crate::acp::codex_model_catalog::default_slug_for_env(&models)
                }),
            None => None,
        };
        let (auth, config) = codex_files(db).await?;
        let config = codex_config_without_provider(&config, provider_model.as_deref())?;
        write_codex_files(Some(codex_auth_without_key(&auth)), Some(config), true, emitter).await?;
        return crate::commands::acp::acp_update_agent_env_and_refresh(
            agent_type,
            stored.enabled,
            env,
            None,
            db,
            manager,
            data_dir,
            emitter,
        )
        .await;
    }
    // A null takes the key out of the file; a key that is not there is not made.
    let gone: serde_json::Map<String, serde_json::Value> =
        names.into_iter().map(|name| (name, serde_json::Value::Null)).collect();
    let patch = serde_json::json!({ "env": gone }).to_string();
    crate::commands::acp::acp_update_agent_config_core(
        agent_type,
        Some(patch),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        emitter,
    )
    .await?;
    crate::commands::acp::acp_update_agent_env_and_refresh(
        agent_type,
        stored.enabled,
        env,
        None,
        db,
        manager,
        data_dir,
        emitter,
    )
    .await
}

/// The environment stored for an agent, as a map. Values that are not text
/// (there should be none) are left out.
fn env_of(setting: &crate::db::entities::agent_setting::Model) -> BTreeMap<String, String> {
    setting
        .env_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<BTreeMap<String, serde_json::Value>>(raw).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(name, value)| Some((name, value.as_str()?.to_string())))
        .collect()
}

/// An agent's stored settings, made first with the defaults when the agent
/// has no row yet.
async fn stored_agent_setting(
    agent_type: AgentType,
    db: &AppDatabase,
) -> Result<crate::db::entities::agent_setting::Model, AcpError> {
    use crate::acp::registry;
    use crate::db::service::agent_setting_service::{self, AgentDefaultInput};
    let protocol = |error: crate::db::error::DbError| AcpError::protocol(error.to_string());
    let default = AgentDefaultInput {
        agent_type,
        registry_id: registry::registry_id_for(agent_type).to_string(),
        default_sort_order: i32::MAX / 2,
    };
    agent_setting_service::ensure_defaults(&db.conn, &[default]).await.map_err(protocol)?;
    agent_setting_service::get_by_agent_type(&db.conn, agent_type)
        .await
        .map_err(protocol)?
        .ok_or_else(|| AcpError::protocol("agent setting not found"))
}

/// Change some of an agent's stored settings: what is there is read (made
/// first, with the defaults, when the agent has no row yet), handed to
/// `change`, and written back.
async fn patch_agent_setting(
    agent_type: AgentType,
    db: &AppDatabase,
    change: impl FnOnce(&mut crate::db::service::agent_setting_service::AgentSettingsUpdate),
) -> Result<(), AcpError> {
    use crate::db::service::agent_setting_service::{self, AgentSettingsUpdate};
    let protocol = |error: crate::db::error::DbError| AcpError::protocol(error.to_string());
    let current = stored_agent_setting(agent_type, db).await?;
    let mut patch = AgentSettingsUpdate {
        enabled: current.enabled,
        env_json: current.env_json,
        model_provider_id: current.model_provider_id,
    };
    change(&mut patch);
    agent_setting_service::update(&db.conn, agent_type, patch).await.map_err(protocol)?;
    Ok(())
}

#[cfg(test)]
mod codex_tests {
    use super::{codex_auth_with_key, codex_auth_without_key, codex_config_without_provider};

    #[test]
    fn codex_is_signed_in_by_a_key_or_through_chatgpt_again() {
        let chatgpt = r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":"sk-1","tokens":{"id_token":"t"},"last_refresh":"2026-10-01"}"#;
        let with_key: serde_json::Value = serde_json::from_str(&codex_auth_with_key(chatgpt)).unwrap();
        assert_eq!(with_key, serde_json::json!({ "OPENAI_API_KEY": "sk-1", "tokens": { "id_token": "t" }, "last_refresh": "2026-10-01" }));
        // Back: the mark again, the key null as Codex writes it, the sign-in's own tokens untouched.
        let back: serde_json::Value = serde_json::from_str(&codex_auth_without_key(&codex_auth_with_key(chatgpt))).unwrap();
        assert_eq!(back, serde_json::json!({ "auth_mode": "chatgpt", "OPENAI_API_KEY": null, "tokens": { "id_token": "t" }, "last_refresh": "2026-10-01" }));
        // A file that is not there yet, or not JSON.
        assert_eq!(serde_json::from_str::<serde_json::Value>(&codex_auth_without_key("")).unwrap(), serde_json::json!({ "auth_mode": "chatgpt", "OPENAI_API_KEY": null }));
        assert_eq!(codex_auth_with_key("not json"), "not json");
    }

    #[test]
    fn the_provider_is_taken_out_of_codexs_config_and_the_rest_is_as_it_was() {
        let config = "model = \"gpt-6-luna\"\nmodel_provider = \"codeg\"\n# mine\napproval_policy = \"on-request\" # asked each time\n\n[model_providers.codeg]\nname = \"codeg\"\nbase_url = \"https://gw.example/v1\"\nwire_api = \"responses\"\n\n[model_providers.own]\nname = \"own\"\nbase_url = \"https://own.example\"\n\n[projects.\"/work/app\"]\ntrust_level = \"trusted\"\n";
        let without = codex_config_without_provider(config, Some("gpt-6-luna")).unwrap();
        assert_eq!(
            without,
            "# mine\napproval_policy = \"on-request\" # asked each time\n\n[model_providers.own]\nname = \"own\"\nbase_url = \"https://own.example\"\n\n[projects.\"/work/app\"]\ntrust_level = \"trusted\"\n"
        );
        // A model that is not the provider's is the user's own: it stays. So does a provider of the user's own that is in use.
        let own = "model = \"gpt-6\"\nmodel_provider = \"own\"\n\n[model_providers.codeg]\nname = \"codeg\"\n";
        assert_eq!(codex_config_without_provider(own, Some("gpt-6-luna")).unwrap(), "model = \"gpt-6\"\nmodel_provider = \"own\"\n");
        assert_eq!(codex_config_without_provider("", None).unwrap(), "");
        assert!(codex_config_without_provider("model = ", None).is_err(), "what cannot be read is not written over");
    }
}

#[cfg(all(test, feature = "tauri-runtime"))]
mod tests {
    #[test]
    fn the_close_behavior_key_is_the_desktop_builds() {
        assert_eq!(
            super::SYSTEM_CLOSE_BEHAVIOR_SETTINGS_KEY,
            crate::commands::system_settings::SYSTEM_CLOSE_BEHAVIOR_SETTINGS_KEY
        );
    }
}
