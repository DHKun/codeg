//! What runs before anything else at startup, so that launching codeg can
//! never launch codeg.
//!
//! The Tauri build once recursed into 488 processes and 35 GB: it captured
//! the login shell's environment with `zsh -ilc env`, the AppImage runtime
//! had exported `ARGV0=<the AppImage>`, zsh used that as `argv[0]` for every
//! external command, and `mise activate` in `~/.zshrc` took `argv[0]` to mean
//! "run me as that program". Three independent things here stop that chain:
//!
//! 1. [`scrub_process_env`] drops launcher variables before any child exists.
//! 2. The shell probe exports [`PROBE_MARKER`]; a codeg that starts with the
//!    marker set knows it is a descendant of a probe and exits at once
//!    ([`is_probe_descendant`]).
//! 3. The probe runs in its own process group under a deadline, and losing it
//!    only means falling back to the environment we were started with.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Set on the shell probe and everything it starts.
pub const PROBE_MARKER: &str = "CODEG_NATIVE_SHELL_PROBE";

/// Exported by AppImage-style launchers; meaningless or harmful to children.
const LAUNCHER_VARS: [&str; 4] = ["ARGV0", "APPIMAGE", "APPDIR", "OWD"];
/// Search paths a bundle points at itself, which must not reach other programs.
const BUNDLE_PATH_VARS: [&str; 3] = ["LD_LIBRARY_PATH", "PYTHONPATH", "PYTHONHOME"];
/// Shell bookkeeping that describes the probe, not the user's environment.
const SHELL_NOISE: [&str; 5] = ["_", "SHLVL", "PWD", "OLDPWD", PROBE_MARKER];

/// Where this build keeps its data is decided by the launch itself (its
/// arguments, its own environment), never by a shell startup file: a
/// development run must not be steered into the real data by an export
/// meant for the Tauri build.
const NEVER_FROM_SHELL: [&str; 2] = ["CODEG_HOME", "CODEG_DATA_DIR"];
/// What a login starts with before any startup file has run.
const SYSTEM_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// The variables that describe the login session rather than one launch.
/// The probe is given these and nothing else (see [`session_base`]).
const SESSION_VARS: [&str; 16] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LANGUAGE",
    "TZ",
    "TERM",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "DBUS_SESSION_BUS_ADDRESS",
    "SSH_AUTH_SOCK",
    "DESKTOP_SESSION",
    "XMODIFIERS",
    "GTK_IM_MODULE",
    "QT_IM_MODULE",
];
const SESSION_PREFIXES: [&str; 3] = ["LC_", "XDG_", "KDE_"];

const PROBE_DEADLINE: Duration = Duration::from_secs(3);

/// True in a process that descends from our own shell probe.
/// Whether another Codeg is running on this data directory: the Tauri
/// build, the server, or this shell started some other way. Each holds a
/// lock on a file beside the database for as long as it runs (the core's
/// automation engine takes it), and two of them on one database is what
/// must not happen: each would take the other's running work for
/// something a crash left behind.
///
/// Asked before this process opens the database. The lock is tried and let
/// go again at once; the core takes it for good a moment later.
pub fn data_dir_in_use(data_dir: &Path) -> bool {
    let lock = data_dir.join(format!("{}.lock", codeg_lib::native_api::database_file_name()));
    // No such file: nothing has ever run here.
    let Ok(file) = std::fs::OpenOptions::new().write(true).open(lock) else { return false };
    matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

pub fn is_probe_descendant() -> bool {
    std::env::var_os(PROBE_MARKER).is_some()
}

/// `env` without the launcher variables, and without bundle search paths
/// that point inside `bundle_dirs` (the executable's directory, `$APPDIR`).
pub fn scrubbed(
    env: impl IntoIterator<Item = (OsString, OsString)>,
    bundle_dirs: &[PathBuf],
) -> Vec<(OsString, OsString)> {
    let inside_bundle = |path: &OsStr| {
        let path = Path::new(path);
        !path.as_os_str().is_empty() && bundle_dirs.iter().any(|dir| path.starts_with(dir))
    };
    env.into_iter()
        .filter_map(|(key, value)| {
            let name = key.to_string_lossy();
            if LAUNCHER_VARS.contains(&name.as_ref()) {
                return None;
            }
            if BUNDLE_PATH_VARS.contains(&name.as_ref()) {
                let kept: Vec<PathBuf> = std::env::split_paths(&value)
                    .filter(|entry| !inside_bundle(entry.as_os_str()))
                    .collect();
                if kept.is_empty() {
                    return None;
                }
                return Some((key, std::env::join_paths(kept).ok()?));
            }
            Some((key, value))
        })
        .collect()
}

fn bundle_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        // An installed binary sits in a shared bin directory; only a private
        // directory counts as "the bundle".
        if !matches!(dir.file_name().and_then(OsStr::to_str), Some("bin")) {
            dirs.push(dir);
        }
    }
    if let Some(appdir) = std::env::var_os("APPDIR").filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(appdir));
    }
    dirs
}

/// Apply [`scrubbed`] to this process.
///
/// # Safety
///
/// Changes the environment, so it must run while the process is still
/// single-threaded: first thing in `main`.
pub unsafe fn scrub_process_env() {
    let dirs = bundle_dirs();
    let before: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let after: BTreeMap<OsString, OsString> = scrubbed(before.clone(), &dirs).into_iter().collect();
    for (key, value) in before {
        match after.get(&key) {
            None => std::env::remove_var(&key),
            Some(kept) if *kept != value => std::env::set_var(&key, kept),
            Some(_) => {}
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProbeError {
    Spawn(String),
    TimedOut,
    Failed(Option<i32>),
    Garbled,
}

/// The part of `env` that belongs to the login session, with the PATH a
/// login starts from.
///
/// The probe's result is kept and reused by later launches, so it has to be
/// what the shell's startup files make of the *session*. Started from a
/// launch's whole environment it would also carry that launch's own
/// variables (a data directory, a debug switch) into every launch after it.
pub fn session_base(env: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(OsString, OsString)> {
    let mut base: Vec<(OsString, OsString)> = env
        .into_iter()
        .filter(|(key, _)| {
            let name = key.to_string_lossy();
            SESSION_VARS.contains(&name.as_ref()) || SESSION_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        })
        .collect();
    base.push(("PATH".into(), SYSTEM_PATH.into()));
    base
}

/// What an interactive login `shell` adds to this session's environment:
/// the variables its startup files set or change.
pub fn probe_shell_env(shell: &Path, deadline: Duration) -> Result<BTreeMap<String, String>, ProbeError> {
    // Delimiters, because rc files may print anything before and after.
    const MARK: &str = "__CODEG_ENV__";
    let script = format!("printf '%s' '{MARK}'; command env -0; printf '%s' '{MARK}'");
    let given = session_base(std::env::vars_os());
    let vars = probe_with(Command::new(shell).args(["-ilc", &script]), given.clone(), MARK, deadline)?;
    Ok(shell_additions(&given, vars))
}

/// `reported` without what the shell was handed and passed on as it was,
/// and without what is never taken from a shell.
///
/// The result is kept for later launches (see [`Cached`]), and the session
/// it was probed in is not theirs to inherit: a launch on another display
/// or bus would otherwise leave its display and bus in the cache, for a
/// later launch that has none of its own to pick up.
pub fn shell_additions(given: &[(OsString, OsString)], mut reported: BTreeMap<String, String>) -> BTreeMap<String, String> {
    reported.retain(|key, value| {
        let handed_on = given.iter().any(|(name, was)| name.to_str() == Some(key.as_str()) && was.to_str() == Some(value.as_str()));
        !handed_on && !NEVER_FROM_SHELL.contains(&key.as_str())
    });
    reported
}

/// Run `command` as the probe: with `base_env` scrubbed and the marker set,
/// in its own process group, under `deadline`.
fn probe_with(
    command: &mut Command,
    base_env: impl IntoIterator<Item = (OsString, OsString)>,
    mark: &str,
    deadline: Duration,
) -> Result<BTreeMap<String, String>, ProbeError> {
    let mut child = command
        .env_clear()
        .envs(scrubbed(base_env, &bundle_dirs()))
        .env(PROBE_MARKER, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Its own group, so the deadline can take down whatever the rc
        // files started along with the shell.
        .process_group(0)
        .spawn()
        .map_err(|error| ProbeError::Spawn(error.to_string()))?;

    let mut stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                // SAFETY: plain syscall on a group we created; the pid is ours.
                unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
                let _ = child.wait();
                return Err(ProbeError::TimedOut);
            }
        }
    };
    let bytes = reader.join().unwrap_or_default();
    if !status.success() {
        return Err(ProbeError::Failed(status.code()));
    }
    parse_env_block(&bytes, mark).ok_or(ProbeError::Garbled)
}

/// The `KEY=VALUE\0…` block between two `mark`s.
fn parse_env_block(bytes: &[u8], mark: &str) -> Option<BTreeMap<String, String>> {
    let text = String::from_utf8_lossy(bytes);
    let start = text.find(mark)? + mark.len();
    let end = start + text[start..].rfind(mark)?;
    let vars: BTreeMap<String, String> = text[start..end]
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(key, _)| !key.is_empty() && !SHELL_NOISE.contains(key) && !LAUNCHER_VARS.contains(key))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    (!vars.is_empty()).then_some(vars)
}

/// A probe result kept for the rest of the login session.
///
/// The probe costs about 0.3 s with a typical zsh setup, most of the startup
/// budget, so its result is reused. The cache lives under `$XDG_RUNTIME_DIR`,
/// which is memory-backed, private to the user and emptied at logout: the
/// environment may hold API keys, and this way they are never written to disk.
#[derive(Serialize, Deserialize)]
struct Cached {
    /// [`CACHE_VERSION`] when it was written.
    version: u32,
    shell: PathBuf,
    /// Modification times of the shell's startup files when the probe ran.
    rc_stamp: Vec<(PathBuf, u64)>,
    vars: BTreeMap<String, String>,
}

/// Raised whenever what the cache holds changes meaning, so a file written
/// by an older build is probed again rather than trusted. Version 2: the
/// probe starts from the session, not from the launch. Version 3: only
/// what the shell adds is kept, not the session it was probed in.
const CACHE_VERSION: u32 = 3;

fn cache_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(runtime).join("codeg-native").join("shell-env.json"))
}

fn rc_stamp(home: &Path) -> Vec<(PathBuf, u64)> {
    [".zshenv", ".zprofile", ".zshrc", ".zlogin", ".profile", ".bash_profile", ".bashrc"]
        .iter()
        .map(|name| home.join(name))
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some((path, modified.duration_since(UNIX_EPOCH).ok()?.as_secs()))
        })
        .collect()
}

fn read_cache(path: &Path, shell: &Path, stamp: &[(PathBuf, u64)]) -> Option<BTreeMap<String, String>> {
    let cached: Cached = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (cached.version == CACHE_VERSION && cached.shell == shell && cached.rc_stamp == stamp).then_some(cached.vars)
}

fn write_cache(path: &Path, cached: &Cached) {
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    let Some(dir) = path.parent() else { return };
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
    let temporary = path.with_extension("tmp");
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)
        .and_then(|file| serde_json::to_writer(file, cached).map_err(std::io::Error::other));
    if written.is_ok() {
        let _ = std::fs::rename(&temporary, path);
    }
}

/// How the login shell's environment was obtained, for the startup log.
#[derive(Debug, PartialEq, Eq)]
pub enum ShellEnvSource {
    Cache,
    Probe(Duration),
    /// The probe did not work; the process keeps the environment it had.
    Inherited(ProbeError),
}

/// The search path to run with, given our own and the login shell's.
///
/// Started from a terminal, ours already holds everything the shell's has,
/// possibly with more in front (a virtualenv, say): it is left alone.
/// Started from the desktop, ours is the bare system path: the shell's
/// order wins, and whatever only we had goes after it.
pub fn merged_path(own: &str, shell: &str) -> String {
    let entries = |path: &str| -> Vec<String> {
        path.split(':').filter(|entry| !entry.is_empty()).map(str::to_string).collect()
    };
    let (ours, theirs) = (entries(own), entries(shell));
    if theirs.iter().all(|entry| ours.contains(entry)) {
        return own.to_string();
    }
    let extra = ours.into_iter().filter(|entry| !theirs.contains(entry));
    theirs.iter().cloned().chain(extra).collect::<Vec<_>>().join(":")
}

/// What to set in a process whose environment is `own`, given what the
/// login shell reports: the variables it lacks, and the merged PATH. A
/// variable the launch was given is never overridden.
pub fn adopted(own: &BTreeMap<String, String>, shell: &BTreeMap<String, String>) -> Vec<(String, String)> {
    shell
        .iter()
        .filter(|(key, _)| !NEVER_FROM_SHELL.contains(&key.as_str()))
        .filter_map(|(key, value)| match own.get(key) {
            Some(ours) if key == "PATH" => {
                let merged = merged_path(ours, value);
                (&merged != ours).then_some((key.clone(), merged))
            }
            Some(_) => None,
            None => Some((key.clone(), value.clone())),
        })
        .collect()
}

/// Give this process the login shell's environment (PATH above all), so the
/// agents and tools it starts are found the way they are in a terminal.
///
/// # Safety
///
/// Changes the environment, so it must run while the process is still
/// single-threaded: in `main`, before the runtimes start.
pub unsafe fn adopt_shell_env() -> ShellEnvSource {
    let shell = PathBuf::from(std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
    let stamp = dirs::home_dir().map(|home| rc_stamp(&home)).unwrap_or_default();
    let cache = cache_path();

    let (vars, source) = match cache.as_deref().and_then(|path| read_cache(path, &shell, &stamp)) {
        Some(vars) => (vars, ShellEnvSource::Cache),
        None => {
            let started = Instant::now();
            match probe_shell_env(&shell, PROBE_DEADLINE) {
                Ok(vars) => {
                    if let Some(path) = &cache {
                        let cached = Cached { version: CACHE_VERSION, shell: shell.clone(), rc_stamp: stamp, vars };
                        write_cache(path, &cached);
                        (cached.vars, ShellEnvSource::Probe(started.elapsed()))
                    } else {
                        (vars, ShellEnvSource::Probe(started.elapsed()))
                    }
                }
                Err(error) => return ShellEnvSource::Inherited(error),
            }
        }
    };
    let own: BTreeMap<String, String> = std::env::vars().collect();
    for (key, value) in adopted(&own, &vars) {
        std::env::set_var(key, value);
    }
    source
}

/// Re-run the probe off the main thread and store the result for the next
/// launch, so a change the startup files' timestamps do not show (a tool
/// version manager's own config, say) is picked up one launch later.
pub fn refresh_shell_env_cache() {
    let Some(path) = cache_path() else { return };
    let _ = std::thread::Builder::new().name("shell-env-refresh".into()).spawn(move || {
        let shell = PathBuf::from(std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
        let stamp = dirs::home_dir().map(|home| rc_stamp(&home)).unwrap_or_default();
        if let Ok(vars) = probe_shell_env(&shell, PROBE_DEADLINE) {
            write_cache(&path, &Cached { version: CACHE_VERSION, shell, rc_stamp: stamp, vars });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect()
    }

    fn get<'a>(vars: &'a [(OsString, OsString)], key: &str) -> Option<&'a str> {
        vars.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.to_str())
    }

    #[test]
    fn a_data_directory_another_codeg_runs_on_is_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        // Nothing has ever run here: no lock file at all.
        assert!(!data_dir_in_use(dir.path()));
        // Left behind by one that has ended: the file is there, nobody holds it.
        let lock = dir.path().join(format!("{}.lock", codeg_lib::native_api::database_file_name()));
        std::fs::write(&lock, b"").unwrap();
        assert!(!data_dir_in_use(dir.path()));
        // One is running: it holds the lock, as the core's engine does.
        let held = std::fs::OpenOptions::new().write(true).open(&lock).unwrap();
        held.try_lock().expect("the lock is free");
        assert!(data_dir_in_use(dir.path()));
        // Asking took nothing: it still holds it, and it is free again once it lets go.
        assert!(data_dir_in_use(dir.path()));
        drop(held);
        // (Not asserted at once: other tests in this process start programs,
        // and a child between its fork and its exec carries this
        // descriptor, and with it the lock, for a moment longer.)
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while data_dir_in_use(dir.path()) {
            assert!(std::time::Instant::now() < deadline, "still held five seconds after it was let go");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn launcher_variables_never_reach_a_child() {
        // The exact trio the AppImage runtime exported in the incident.
        let out = scrubbed(
            env(&[
                ("ARGV0", "/home/u/Applications/codeg"),
                ("APPIMAGE", "/home/u/Applications/codeg"),
                ("APPDIR", "/tmp/.mount_codegX"),
                ("OWD", "/home/u"),
                ("PATH", "/usr/bin"),
            ]),
            &[],
        );
        assert_eq!(out.len(), 1);
        assert_eq!(get(&out, "PATH"), Some("/usr/bin"));
    }

    #[test]
    fn bundle_search_paths_are_trimmed_not_dropped_wholesale() {
        let bundle = [PathBuf::from("/tmp/.mount_codegX")];
        let out = scrubbed(
            env(&[
                ("LD_LIBRARY_PATH", "/tmp/.mount_codegX/usr/lib:/opt/cuda/lib64"),
                ("PYTHONHOME", "/tmp/.mount_codegX/usr"),
                ("PYTHONPATH", "/home/u/py"),
            ]),
            &bundle,
        );
        // The user's own entry survives; the bundle's does not.
        assert_eq!(get(&out, "LD_LIBRARY_PATH"), Some("/opt/cuda/lib64"));
        assert_eq!(get(&out, "PYTHONHOME"), None);
        assert_eq!(get(&out, "PYTHONPATH"), Some("/home/u/py"));
    }

    #[test]
    fn the_env_block_is_read_between_the_marks_only() {
        let bytes = b"rc file chatter\n__M__PATH=/a:/b\0EDITOR=nvim\0_=/usr/bin/env\0SHLVL=2\0ARGV0=/x\0EMPTY=\0__M__goodbye";
        let vars = parse_env_block(bytes, "__M__").expect("a block");
        assert_eq!(vars.get("PATH").map(String::as_str), Some("/a:/b"));
        assert_eq!(vars.get("EDITOR").map(String::as_str), Some("nvim"));
        assert_eq!(vars.get("EMPTY").map(String::as_str), Some(""));
        // Shell bookkeeping and launcher variables are not adopted.
        assert!(!vars.contains_key("_") && !vars.contains_key("SHLVL") && !vars.contains_key("ARGV0"));
        assert_eq!(parse_env_block(b"no marks here", "__M__"), None);
    }

    #[test]
    fn the_probe_marks_its_descendants_and_hides_launcher_variables() {
        // Report, from inside the probe, what a program started there sees.
        let script = format!(
            "printf '%s' __M__; printf 'SAW_MARKER=%s\\0' \"${PROBE_MARKER}\"; \
             printf 'SAW_ARGV0=%s\\0' \"${{ARGV0-unset}}\"; printf '%s' __M__"
        );
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &script]);
        let launched_from_an_appimage =
            env(&[("ARGV0", "/home/u/Applications/codeg"), ("PATH", "/usr/bin:/bin")]);
        let vars = probe_with(&mut command, launched_from_an_appimage, "__M__", Duration::from_secs(5))
            .expect("the probe runs");
        // A codeg started in there would find the marker and exit; and zsh
        // would have no ARGV0 to hand to `mise`.
        assert_eq!(vars.get("SAW_MARKER").map(String::as_str), Some("1"));
        assert_eq!(vars.get("SAW_ARGV0").map(String::as_str), Some("unset"));
    }

    #[test]
    fn a_shell_that_hangs_is_killed_at_the_deadline() {
        let mut command = Command::new("/bin/sh");
        // The background sleep stands in for something an rc file left running.
        command.args(["-c", "sleep 30 & sleep 30"]);
        let started = Instant::now();
        let result = probe_with(&mut command, env(&[("PATH", "/usr/bin:/bin")]), "__M__", Duration::from_millis(200));
        assert_eq!(result, Err(ProbeError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(3), "the deadline must hold");
    }

    #[test]
    fn a_cache_is_only_trusted_for_the_same_shell_and_startup_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("codeg-native").join("shell-env.json");
        let stamp = vec![(PathBuf::from("/home/u/.zshrc"), 100)];
        let vars: BTreeMap<String, String> = [("PATH".to_string(), "/a".to_string())].into();
        let cached = |version| Cached { version, shell: "/usr/bin/zsh".into(), rc_stamp: stamp.clone(), vars: vars.clone() };
        write_cache(&path, &cached(CACHE_VERSION));

        assert_eq!(read_cache(&path, Path::new("/usr/bin/zsh"), &stamp), Some(vars.clone()));
        assert_eq!(read_cache(&path, Path::new("/usr/bin/bash"), &stamp), None);
        let edited = vec![(PathBuf::from("/home/u/.zshrc"), 101)];
        assert_eq!(read_cache(&path, Path::new("/usr/bin/zsh"), &edited), None);

        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the cache may hold API keys");

        // What an older build wrote is not trusted, with or without a version.
        write_cache(&path, &cached(CACHE_VERSION - 1));
        assert_eq!(read_cache(&path, Path::new("/usr/bin/zsh"), &stamp), None);
        std::fs::write(&path, r#"{"shell":"/usr/bin/zsh","rc_stamp":[["/home/u/.zshrc",100]],"vars":{"PATH":"/a"}}"#).unwrap();
        assert_eq!(read_cache(&path, Path::new("/usr/bin/zsh"), &stamp), None);
    }

    /// The bug this guards against: a launch on a scratch data directory
    /// with a debug switch set left both in the cache, and the next launch,
    /// on another directory, ran with them.
    #[test]
    fn the_probe_is_given_the_session_and_nothing_of_the_launch() {
        let launch = env(&[
            ("HOME", "/home/u"),
            ("LANG", "zh_CN.UTF-8"),
            ("LC_TIME", "en_GB.UTF-8"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("WAYLAND_DISPLAY", "wayland-0"),
            ("PATH", "/tmp/venv/bin:/usr/bin"),
            ("CODEG_HOME", "/data/scratch"),
            ("CODEG_DATA_DIR", "/data/scratch"),
            ("CODEG_NATIVE_DEV", "1"),
            ("WAYLAND_DEBUG", "1"),
            ("CARGO_HOME", "/data/cargo"),
            ("SOME_API_KEY", "given to this launch only"),
        ]);
        let base = session_base(launch);
        let names: Vec<&str> = base.iter().filter_map(|(key, _)| key.to_str()).collect();
        assert_eq!(names, ["HOME", "LANG", "LC_TIME", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "PATH"]);
        assert_eq!(get(&base, "PATH"), Some(SYSTEM_PATH));
    }

    #[test]
    fn the_session_the_probe_ran_in_is_not_kept_for_later_launches() {
        let given = env(&[
            ("HOME", "/home/u"),
            ("WAYLAND_DISPLAY", "wayland-offscreen"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/private-bus"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("LANG", "C.UTF-8"),
            ("PATH", SYSTEM_PATH),
        ]);
        let reported: BTreeMap<String, String> = [
            ("HOME", "/home/u"),
            ("WAYLAND_DISPLAY", "wayland-offscreen"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/private-bus"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            // Changed by a startup file: that is the shell's doing.
            ("LANG", "zh_CN.UTF-8"),
            ("PATH", "/home/u/.local/bin:/usr/bin:/bin"),
            ("MISE_SHELL", "zsh"),
            ("CODEG_DATA_DIR", "/home/u/.local/share/app.codeg"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
        let kept = shell_additions(&given, reported);
        assert_eq!(kept.keys().map(String::as_str).collect::<Vec<_>>(), ["LANG", "MISE_SHELL", "PATH"]);
        assert_eq!(kept["LANG"], "zh_CN.UTF-8");
    }

    #[test]
    fn what_the_launch_was_given_wins_and_the_shell_fills_in_the_rest() {
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()
        };
        let own = map(&[("PATH", "/usr/bin:/bin"), ("EDITOR", "vi"), ("CODEG_DATA_DIR", "/data/scratch")]);
        let shell = map(&[
            ("PATH", "/home/u/.local/bin:/usr/bin:/bin"),
            ("EDITOR", "nvim"),
            ("MISE_SHELL", "zsh"),
            // Exported in a startup file for the other build.
            ("CODEG_HOME", "/home/u/.codeg"),
            ("CODEG_DATA_DIR", "/home/u/.local/share/app.codeg"),
        ]);
        assert_eq!(
            adopted(&own, &shell),
            [
                ("MISE_SHELL".to_string(), "zsh".to_string()),
                ("PATH".to_string(), "/home/u/.local/bin:/usr/bin:/bin".to_string()),
            ]
        );
    }

    #[test]
    fn the_search_path_keeps_a_terminal_launch_as_it_is_and_completes_a_desktop_one() {
        let shell = "/home/u/.local/share/mise/shims:/home/u/.cargo/bin:/usr/bin:/bin";
        // From the desktop: the shell's order, then what only we had.
        assert_eq!(merged_path("/usr/bin:/bin:/opt/vendor/bin", shell), format!("{shell}:/opt/vendor/bin"));
        // From a terminal with a virtualenv in front: untouched.
        let terminal = format!("/tmp/venv/bin:{shell}");
        assert_eq!(merged_path(&terminal, shell), terminal);
        assert_eq!(merged_path("", shell), shell);
    }
}
