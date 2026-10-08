//! Prepare a data directory for trying the shell without a real agent:
//! install the scripted agent (`tests/fake_agent.py`) in it, register it as
//! a custom agent, register a second agent that is installed nowhere (to
//! see the install offer), and add one folder to start conversations in.
//!
//!     cargo run --example fake_agent_setup -- DATA_DIR WORKSPACE_DIR
//!
//! Prints the folder's id and the agents' stored names. The smoke test
//! (docs/native/tools/smoke.py session) runs this against a scratch
//! directory and then drives the window with `codeg://dev/…` links.

#[path = "../tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::process::ExitCode;

use codeg_lib::db::service::folder_service;
use codeg_native::core::Core;

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [data, workspace] = args.as_slice() else {
        eprintln!("usage: fake_agent_setup DATA_DIR WORKSPACE_DIR");
        return ExitCode::from(2);
    };
    let absolute = |path: &PathBuf| std::path::absolute(path).expect("a usable path");
    let (data, workspace) = (absolute(data), absolute(workspace));
    for path in [&data, &workspace] {
        std::fs::create_dir_all(path).expect("create the directory");
    }
    // SAFETY: nothing else is running yet. The shell pins the same two
    // variables to its data directory, so this is where it will look.
    unsafe {
        std::env::set_var("CODEG_HOME", &data);
        std::env::set_var("CODEG_DATA_DIR", &data);
    }
    common::install_fake_agent(&data);

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime");
    let (folder, agent, missing) = runtime.block_on(async {
        let core = Core::boot(data.clone()).await.expect("the core boots");
        // Declared to take MCP servers, so its sessions are handed the
        // companion when the shell has one beside it.
        let agent = common::register_fake_agent_with_mcp(&core).await;
        let missing = common::register_missing_agent(&core).await;
        let folder = folder_service::add_folder(&core.state.db.conn, workspace.to_str().expect("a UTF-8 path"))
            .await
            .expect("the folder is added");
        (folder.id, agent, missing)
    });
    runtime.shutdown_timeout(std::time::Duration::from_secs(2));
    println!("folder={folder} agent={} missing={}", agent.as_wire(), missing.as_wire());
    ExitCode::SUCCESS
}
