//! The startup sequence of Codeg's native desktop shell.
//!
//! Startup order matters and is documented in docs/native/ARCHITECTURE.md.
//! Everything that touches the process environment happens here, in `main`,
//! while there is still only one thread.

use codeg_native::{guard, instance, link, ui};

use std::hash::{Hash as _, Hasher as _};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "\
usage: codeg-native [OPTIONS] [codeg://LINK]

  --data-dir DIR     keep the database and logs in DIR
  --import           import the agents' local sessions once the core is up
  --exit-after SECS  quit after SECS seconds (for smoke tests)
  -V, --version      print the version
  -h, --help         print this help";

struct Options {
    data_dir: Option<PathBuf>,
    import: bool,
    exit_after: Option<f32>,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options { data_dir: None, import: false, exit_after: None };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--data-dir" => options.data_dir = Some(iter.next().ok_or("--data-dir needs a directory")?.into()),
            "--import" => options.import = true,
            "--exit-after" => {
                let seconds = iter.next().ok_or("--exit-after needs a number of seconds")?;
                options.exit_after = Some(seconds.parse().map_err(|_| format!("not a number: {seconds}"))?);
            }
            // Read separately, by `link::conversation_in_args`.
            link if link.starts_with("codeg://") => {}
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(options)
}

/// Where this build keeps its data. Deliberately not the Tauri build's
/// `app.codeg`: the two must never open the same database at once, and
/// development must not touch real data.
fn default_data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("app.codeg-native")
}

/// One instance per data directory: two instances on different directories
/// cannot hurt each other, which is what lets a test run beside the real one.
fn instance_dir(data_dir: &std::path::Path, is_default: bool) -> PathBuf {
    let base = instance::runtime_dir();
    if is_default {
        return base;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data_dir.hash(&mut hasher);
    base.with_file_name(format!("codeg-native-{:016x}", hasher.finish()))
}

fn main() -> ExitCode {
    // A codeg that was started from inside our own shell probe. This is the
    // loop the Tauri build fell into; it ends here, before anything else.
    if guard::is_probe_descendant() {
        return ExitCode::SUCCESS;
    }
    // SAFETY: nothing has spawned a thread yet.
    unsafe { guard::scrub_process_env() };

    let args: Vec<String> = std::env::args().collect();
    // Run by git as a credential helper: the core hands agents and terminals
    // a script that calls this binary so, and git expects an answer on
    // stdout and nothing else. No window, no other instance involved.
    if args.iter().any(|arg| arg == "--credential-helper") {
        let _log_guard = codeg_lib::logging::init::init_stderr_only();
        codeg_lib::git_credential::run_credential_helper();
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("codeg-native {} (core {})", env!("CARGO_PKG_VERSION"), codeg_lib::commands::config_sync::APP_VERSION);
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let options = match parse(&args[1..]) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("codeg-native: {error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    let from_env = std::env::var_os("CODEG_DATA_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from);
    let chosen = options.data_dir.clone().or(from_env);
    let is_default = chosen.is_none();
    let data_dir = std::path::absolute(chosen.unwrap_or_else(default_data_dir)).unwrap_or_else(|_| default_data_dir());

    let (hand_over, later_launches) = smol::channel::unbounded::<Vec<String>>();
    match instance::claim(&instance_dir(&data_dir, is_default), &args) {
        Ok(instance::Claim::Primary(primary)) => primary.serve(move |args| {
            let _ = hand_over.try_send(args);
        }),
        Ok(instance::Claim::Forwarded) => return ExitCode::SUCCESS,
        Err(error) => {
            // Better not to start than to risk a second writer on the database.
            eprintln!("codeg-native: could not tell whether another instance is running: {error}");
            return ExitCode::FAILURE;
        }
    }

    // Another Codeg on this data: the Tauri build, the server, or this
    // shell started on the same directory some other way. Two on one
    // database is what must never happen, so this one does not start.
    if guard::data_dir_in_use(&data_dir) {
        let said = format!("another Codeg is running on {}; close it first", data_dir.display());
        eprintln!("codeg-native: {said}");
        // Started from the desktop there is no terminal to read that in.
        if std::env::var_os("CODEG_NATIVE_DEV").is_none() {
            let _ = notify_rust::Notification::new().appname("Codeg").summary("Codeg").body(&said).show();
        }
        return ExitCode::from(3);
    }

    // SAFETY: still single-threaded; the instance thread above only waits on
    // a socket and never reads the environment.
    let shell_env = unsafe { guard::adopt_shell_env() };
    // SAFETY: as above. The core resolves every path from these two, and
    // children inherit them, so they are pinned once, absolute, here.
    unsafe {
        std::env::set_var("CODEG_DATA_DIR", &data_dir);
        if std::env::var_os("CODEG_HOME").is_none_or(|home| home.is_empty()) {
            std::env::set_var("CODEG_HOME", &data_dir);
        }
    }
    if let Err(error) = std::fs::create_dir_all(&data_dir) {
        eprintln!("codeg-native: cannot create {}: {error}", data_dir.display());
        return ExitCode::FAILURE;
    }
    codeg_lib::process::ensure_node_in_path();
    codeg_lib::process::ensure_user_npm_prefix_in_path();

    let _log_guard = codeg_lib::logging::init::init_desktop();
    tracing::info!(
        "[native] codeg-native {} starting; data in {}; home in {}; shell environment: {shell_env:?}",
        env!("CARGO_PKG_VERSION"),
        data_dir.display(),
        std::env::var_os("CODEG_HOME").map(PathBuf::from).unwrap_or_default().display()
    );
    if shell_env == guard::ShellEnvSource::Cache {
        guard::refresh_shell_env_cache();
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("codeg-core").build() {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!("[native] cannot start the core's runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    let dev = std::env::var_os("CODEG_NATIVE_DEV").is_some_and(|value| value == "1");
    let core = ui::run(
        ui::Launch {
            data_dir,
            import: options.import,
            exit_after: options.exit_after,
            open: link::conversation_in_args(&args),
            dev,
            // Not from a run a smoke test drives: its conversations are
            // nobody's to be told about.
            notify: !dev,
            keep_window: !dev,
            // This is the program: its user's agents are what it is for.
            real_agents: true,
        },
        runtime.handle().clone(),
        later_launches,
    );
    // No agent process and no shell outlives the window.
    if let Some(core) = core {
        let closed = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(3), core.shut_down()).await });
        tracing::info!("[native] closed (sessions, terminals) = {:?} on the way out", closed.ok());
    }
    runtime.shutdown_timeout(Duration::from_secs(2));
    ExitCode::SUCCESS
}
