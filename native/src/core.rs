//! The codeg core, started inside this process.
//!
//! [`Core::boot`] follows `src-tauri/src/bin/codeg_server.rs` up to the point
//! where that builds its HTTP router: the native shell calls the same
//! functions the web handlers call, directly. The core runs on a tokio
//! runtime of its own; the UI reaches it through [`Core::spawn`].
//!
//! Background tasks are started here as the features that need them are
//! built, not all at once (see docs/native/ARCHITECTURE.md). In particular
//! the bundled-skills installer is not started yet: it writes to
//! `~/.codeg/skills` whatever `CODEG_HOME` says, which would touch the
//! Tauri build's files during development.

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use codeg_lib::app_state::AppState;
use codeg_lib::db::service::app_metadata_service;
use codeg_lib::models::conversation::{ScanSessionStatus, SelectedSessionKey};
use codeg_lib::models::system::SystemLanguageSettings;
use codeg_lib::models::{DbConversationSummary, FolderDetail};
use codeg_lib::native_api::{self, ConversationFilter};
use codeg_lib::web::event_bridge::{EventEmitter, WebEvent, WebEventBroadcaster};
use tokio::sync::broadcast;

/// The `app_metadata` key the Tauri build keeps the theme mode under
/// (`commands/windows.rs`, which only exists in the Tauri build).
const APPEARANCE_MODE_KEY: &str = "appearance_mode";

pub struct Core {
    pub state: Arc<AppState>,
    runtime: tokio::runtime::Handle,
    /// Subscribed before anything can emit; the UI takes it once.
    events: Mutex<Option<broadcast::Receiver<WebEvent>>>,
}

/// What the sidebar shows.
#[derive(Default, Clone)]
pub struct Sidebar {
    pub folders: Vec<FolderDetail>,
    pub conversations: Vec<DbConversationSummary>,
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
        codeg_lib::commands::chat_authoring::apply_persisted_chat_authoring_config(conn, &chat_authoring_config).await;
        codeg_lib::commands::browser_tools::apply_persisted_browser_tools_config(conn, &state.browser_tools_config).await;
        codeg_lib::commands::computer_tools::apply_persisted_computer_tools_config(conn, &state.computer_tools_config).await;
        let terminal_shell_config = state.connection_manager.terminal_shell_config();
        codeg_lib::commands::system_settings::apply_persisted_terminal_settings(conn, &terminal_shell_config).await;

        Ok(Arc::new(Core {
            state,
            runtime: tokio::runtime::Handle::current(),
            events: Mutex::new(Some(events)),
        }))
    }

    /// Run `future` on the core's runtime. The handle can be awaited from
    /// the UI's executor.
    pub fn spawn<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> tokio::task::JoinHandle<T> {
        self.runtime.spawn(future)
    }

    /// The core's event stream. `None` after the first call.
    pub fn take_events(&self) -> Option<broadcast::Receiver<WebEvent>> {
        self.events.lock().ok()?.take()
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
            ConversationFilter::default(),
        )
        .await
        .map_err(|error| error.to_string())?;
        Ok(Sidebar { folders, conversations })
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
        assert!(core.take_events().is_none());
        core.set_language_settings(SystemLanguageSettings { mode: LanguageMode::Manual, language: AppLocale::ZhCn })
            .await
            .unwrap();
        let stored = core.language_settings().await;
        assert_eq!((stored.mode, stored.language), (LanguageMode::Manual, AppLocale::ZhCn));
        let event = events.try_recv().expect("the change is announced");
        assert_eq!(event.channel, native_api::LANGUAGE_SETTINGS_UPDATED_EVENT);
    }
}
