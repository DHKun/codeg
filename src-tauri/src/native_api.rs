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

/// `commands::acp::acp_prepare_npx_agent_core` at the registry's pinned
/// version: install an npm-distributed agent adapter. Progress is reported on
/// `app://agent-install` under `task_id`.
pub async fn install_npx_agent(
    agent_type: AgentType,
    task_id: String,
    db: &AppDatabase,
    emitter: &EventEmitter,
) -> Result<String, AcpError> {
    crate::commands::acp::acp_prepare_npx_agent_core(agent_type, None, None, false, task_id, db, emitter).await
}
