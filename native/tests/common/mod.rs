//! What the tests that run a real session share: a home of their own, and
//! the scripted agent (`fake_agent.py`) installed in it.
//!
//! Each of those tests is the only one in its file. They point the core at
//! their own directories through the environment, which is only sound while
//! nothing else in the process is reading it.

// Every test file compiles its own copy of this module and uses its own
// part of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use codeg_lib::models::AgentType;
use codeg_native::conversation::Item;
use codeg_native::core::Core;

pub const AGENT_ID: &str = "codeg-fake-agent";
const VERSION: &str = "1.0.0";
/// A path with a directory in it: the core then accepts a script as the
/// agent's entry point (a bare file name must be a native executable).
const ENTRY: &str = "bin/fake-agent";

/// The directories one test runs in.
pub struct Sandbox {
    _dir: tempfile::TempDir,
    pub data: PathBuf,
    pub workspace: PathBuf,
    /// The agent's entry point; also what its processes are found by.
    pub agent_entry: String,
}

impl Sandbox {
    /// Make the directories, point the core at them, and install the agent.
    ///
    /// # Safety
    /// Sets environment variables: call it first thing, from the only test
    /// in the process.
    pub unsafe fn enter() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (data, home, workspace) = (dir.path().join("data"), dir.path().join("home"), dir.path().join("workspace"));
        for path in [&data, &home, &workspace] {
            std::fs::create_dir_all(path).unwrap();
        }
        std::env::set_var("CODEG_HOME", &data);
        std::env::set_var("CODEG_DATA_DIR", &data);
        // Whatever the core or an agent keeps under the home directory
        // lands here, not in the developer's own.
        std::env::set_var("HOME", &home);
        // And what is kept by the desktop's own rules. Where the session a
        // test is run from names these directories, they are looked for
        // there and not under the home directory: named here, they are
        // this run's, whatever the session says.
        for (name, under) in [("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"), ("XDG_CACHE_HOME", ".cache"), ("XDG_STATE_HOME", ".local/state")] {
            std::env::set_var(name, home.join(under));
        }
        // Nothing a test starts may ask its questions on the desktop of
        // whoever runs it: a desktop session names a program for git and
        // ssh to ask passwords through (`SSH_ASKPASS`), and a git that is
        // refused by a server would put that program's dialog on the screen
        // and wait on it.
        for name in ["SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", "GIT_ASKPASS"] {
            std::env::remove_var(name);
        }
        // Where an agent's own files are, when the session names a place
        // other than under the home directory: here they are under this
        // run's home, whatever the session says.
        for name in [
            "CLAUDE_CONFIG_DIR", "CLINE_DIR", "CLINE_PROVIDER_SETTINGS_PATH", "CODEBUDDY_CONFIG_DIR", "CODEX_HOME", "CURSOR_CONFIG_DIR", "DSH_AGENTS_HOME", "DSH_HOME", "GEMINI_CLI_HOME", "GEMINI_HOME", "GROK_HOME",
            "HERMES_HOME", "KIMI_CODE_HOME", "PI_CODING_AGENT_DIR", "PI_CODING_AGENT_SESSION_DIR", "QODER_CLI_HOME", "QODER_CONFIG_DIR", "QODER_CONFIG_DIR_NAME",
        ] {
            std::env::remove_var(name);
        }
        // The language of the machine the tests run on is not theirs to
        // depend on: what they read off the screen is read in this one.
        std::env::set_var("LC_ALL", "zh_CN.UTF-8");
        let agent_entry = install_fake_agent(&data).to_str().unwrap().to_string();
        Self { _dir: dir, data, workspace, agent_entry }
    }

    pub fn workspace(&self) -> String {
        self.workspace.to_str().unwrap().to_string()
    }

    /// How many agent processes this sandbox has running.
    pub fn agents_running(&self) -> usize {
        processes_mentioning(&self.agent_entry).len()
    }
}

/// Put the scripted agent where the core looks for an installed binary agent.
pub fn install_fake_agent(data: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let entry = data
        .join("acp-binaries")
        .join(AGENT_ID)
        .join(VERSION)
        .join(codeg_lib::acp::registry::current_platform())
        .join(ENTRY);
    std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_agent.py"), &entry).unwrap();
    std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
    entry
}

/// Register the scripted agent the way a user registers an agent of their own.
pub async fn register_fake_agent(core: &Core) -> AgentType {
    register_binary_agent(core, AGENT_ID, "Fake agent", ENTRY, false).await
}

/// The same, declared to take MCP servers: the core then hands it the
/// companion program along with each session.
pub async fn register_fake_agent_with_mcp(core: &Core) -> AgentType {
    register_binary_agent(core, AGENT_ID, "Fake agent", ENTRY, true).await
}

/// The companion program (`codeg-mcp`), built if it is not there yet, and
/// named to the core the way a custom install names it. It is another
/// binary of the core's package, built with features of its own.
///
/// # Safety
/// Sets an environment variable: call it before the core boots, from the
/// only test in the process.
pub unsafe fn companion() -> PathBuf {
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src-tauri");
    let binary = core.join("target/debug/codeg-mcp");
    let built = std::process::Command::new(env!("CARGO"))
        .args(["build", "--no-default-features", "--features", "mcp-bin", "--bin", "codeg-mcp"])
        // As check-core.sh builds the core: line tables only.
        .env("CARGO_PROFILE_DEV_DEBUG", "line-tables-only")
        .current_dir(&core)
        .output()
        .expect("cargo runs");
    assert!(built.status.success(), "building codeg-mcp failed:\n{}", String::from_utf8_lossy(&built.stderr));
    assert!(binary.is_file(), "no codeg-mcp at {}", binary.display());
    std::env::set_var("CODEG_MCP_BIN", &binary);
    binary
}

/// Register an agent that is not installed anywhere: nothing is in the
/// core's cache under its id, and no program of its name is on the PATH.
/// (Not a built-in agent: whether those are installed depends on the machine.)
pub async fn register_missing_agent(core: &Core) -> AgentType {
    register_binary_agent(core, "codeg-missing-agent", "Missing agent", "bin/codeg-missing-agent", false).await
}

async fn register_binary_agent(core: &Core, id: &str, name: &str, entry: &str, mcp: bool) -> AgentType {
    let platform = codeg_lib::acp::registry::current_platform();
    let def = serde_json::from_value(serde_json::json!({
        "registry_id": id,
        "name": name,
        "version": VERSION,
        "distribution_kind": "binary",
        // Never fetched: a session uses what is installed and downloads nothing.
        "spec": { "binary": { platform: { "archive": format!("https://invalid.example/{id}.tar.gz"), "cmd": entry } } },
        "source": "manual",
        "supports_mcp": mcp,
    }))
    .expect("a custom agent definition");
    codeg_lib::commands::custom_agents::acp_save_custom_agent_core(def, &core.state.db, &core.state.emitter)
        .await
        .expect("the agent is registered");
    AgentType::custom(id).expect("a valid id")
}

/// How many companion programs started for this process's sessions are
/// running: each is told the process it serves.
pub fn companions_running() -> usize {
    processes_mentioning(&format!("--parent-pid\0{}\0", std::process::id())).len()
}

/// The processes whose command line mentions `needle`.
fn processes_mentioning(needle: &str) -> Vec<u32> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/proc").unwrap().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else { continue };
        if pid == std::process::id() {
            continue;
        }
        if let Ok(raw) = std::fs::read(entry.path().join("cmdline")) {
            if String::from_utf8_lossy(&raw).contains(needle) {
                found.push(pid);
            }
        }
    }
    found
}

/// A 1×1 PNG, as base64.
pub const PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

pub fn said(text: &str) -> Item {
    Item::Assistant { markdown: text.to_string().into() }
}
