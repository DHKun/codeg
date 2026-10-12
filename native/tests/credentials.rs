//! Being asked who is at the keyboard, in the whole window, against a git
//! server of this test's own that hands nothing over without a name and a
//! password.
//!
//! A fetch the server refuses for want of credentials brings up a form and
//! is not reported as a failure; a wrong password is tried, refused, and
//! said to be wrong with the form left up; the right one lets the fetch
//! through, and (the box being ticked) is kept as an account, after which
//! the server is asked nothing more. Leaving the form changes nothing.
//! With the box unticked nothing is kept. A clone is asked for the same way.
//!
//! None of it asks through the program the desktop names for passwords
//! (`SSH_ASKPASS`): a stand-in for that program stands by and is never run.
//!
//! The server speaks git's plain-file ("dumb") HTTP: a bare repository's
//! files, behind HTTP Basic. Everything is in this run's own directories:
//! the accounts are in its data directory (never the keyring), and the
//! home directory is its own.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use codeg_lib::db::service::{conversation_service, folder_service};
use codeg_lib::models::AgentType;
use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Shell};
use common::Sandbox;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

fn until(cx: &mut TestAppContext, shell: &Entity<Shell>, what: &str, done: impl Fn(&Shell, &gpui_kit::App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        if shell.update(cx, |shell, cx| done(shell, cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "waiting for {what}: still not there after thirty seconds");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_shell(cx: &mut TestAppContext, sandbox: &Sandbox, runtime: &tokio::runtime::Runtime) -> (AnyWindowHandle, Entity<Shell>, Booted) {
    let launch = Launch { data_dir: sandbox.data.clone(), ..Default::default() };
    let booted = Booted::default();
    let (runtime, slot) = (runtime.handle().clone(), booted.clone());
    let (window, shell) = cx.update(|cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1400.), px(1600.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    });
    (window, shell, booted)
}

fn git(at: &Path, args: &[&str]) -> String {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(at)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("git runs");
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

/// Serve the files under `root` to whoever gives this name and password,
/// and nothing to anyone else. Returns the address, and a count of the
/// requests that came with the right ones.
fn serve(root: PathBuf, name: &str, password: &str) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use base64::Engine as _;
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let wanted = format!("authorization: basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{name}:{password}")).to_lowercase());
    let let_in = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = let_in.clone();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut piece = [0u8; 2048];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut piece) {
                    Ok(read) if read > 0 => request.extend_from_slice(&piece[..read]),
                    _ => break,
                }
            }
            let request = String::from_utf8_lossy(&request).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/").trim_start_matches('/').to_string();
            // (The header's value is compared without regard to case, which
            // base64 does not survive; good enough to tell one password from another here.)
            let known = request.to_lowercase().lines().any(|line| line.trim() == wanted);
            let file = root.join(&path);
            let head = |status: &str, extra: &str, length: usize| format!("HTTP/1.1 {status}\r\n{extra}content-type: application/octet-stream\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n");
            let _ = match (known, !path.contains("..") && file.is_file()) {
                (false, _) => stream.write_all(head("401 Unauthorized", "www-authenticate: Basic realm=\"test\"\r\n", 0).as_bytes()),
                (true, true) => {
                    counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let body = std::fs::read(&file).unwrap_or_default();
                    stream.write_all(head("200 OK", "", body.len()).as_bytes()).and_then(|()| stream.write_all(&body))
                }
                (true, false) => stream.write_all(head("404 Not Found", "", 0).as_bytes()),
            };
        }
    });
    (address, let_in)
}

#[gpui_kit::test]
fn a_server_that_wants_to_know_who_is_asking_is_told_through_a_form(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (window, shell, booted) = open_shell(cx, &sandbox, &runtime);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    let core: std::sync::Arc<Core> = booted.lock().unwrap().clone().expect("the core is up");

    // A repository with one commit, served as plain files behind a name and a password.
    let scratch = tempfile::tempdir().unwrap();
    let (source, served) = (scratch.path().join("source"), scratch.path().join("served"));
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(&served).unwrap();
    git(&source, &["init", "-q", "-b", "main"]);
    std::fs::write(source.join("a.txt"), "一\n").unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-q", "-m", "first"]);
    git(&served, &["clone", "-q", "--bare", source.to_str().unwrap(), "repo.git"]);
    git(&served.join("repo.git"), &["update-server-info"]);
    let (address, let_in) = serve(served, "me", "the-right-one");
    let served_times = || let_in.load(std::sync::atomic::Ordering::Relaxed);

    // A desktop session names a program for git to ask passwords through
    // (KDE's puts up a dialog). A stand-in for it here, which only leaves a
    // mark: the calls made from the window are not to ask through it, or a
    // call nobody watches would wait on a dialog for ever.
    let asked_the_desktop = scratch.path().join("asked-the-desktop");
    let stand_in = scratch.path().join("askpass.sh");
    std::fs::write(&stand_in, format!("#!/bin/sh\ntouch '{}'\nexit 1\n", asked_the_desktop.display())).unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::env::set_var("SSH_ASKPASS", &stand_in);

    // A working copy that knows the server as its origin and has nothing from it yet.
    let repo = sandbox.workspace.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["remote", "add", "origin", &format!("{address}/repo.git")]);
    let id = runtime.block_on(async {
        let conn = &core.state.db.conn;
        let folder = folder_service::add_folder(conn, repo.to_str().unwrap()).await.unwrap().id;
        conversation_service::create(conn, folder, AgentType::ClaudeCode, Some("仓库".into()), None).await.unwrap().id
    });
    shell.update(cx, |shell, cx| shell.reload_sidebar(cx));
    shell.update(cx, |shell, cx| shell.open_conversation(id, cx));
    until(cx, &shell, "the conversation's tab", |shell, _| shell.selected() == Some(id));
    shell.update(cx, |shell, cx| shell.toggle_changes(cx));
    until(cx, &shell, "the changes panel", |shell, _| shell.changes_panel().is_some());
    let panel = shell.update(cx, |shell, _| shell.changes_panel()).unwrap();
    until(cx, &shell, "the repository to be read", |_, cx| panel.read(cx).branch().is_some());

    let type_into = |cx: &mut TestAppContext, id: &'static str, text: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
            window.press("ctrl-a", cx);
            window.input(text, cx);
        })
        .unwrap();
    };
    let press = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };
    let accounts = || runtime.block_on(core.accounts());
    let fetched = || std::process::Command::new("git").args(["rev-parse", "--verify", "-q", "origin/main"]).current_dir(&repo).output().unwrap().status.success();

    // A fetch the server refuses for want of credentials: a form, not a failure.
    panel.update(cx, |panel, cx| panel.fetch(cx));
    until(cx, &shell, "the fetch to be answered", |_, cx| panel.read(cx).remote_busy().is_none());
    assert!(panel.update(cx, |panel, _| panel.asking().is_some()), "a form was expected; the panel says {:?}", panel.update(cx, |panel, _| panel.said()));
    let form = panel.update(cx, |panel, _| panel.asking()).unwrap();
    assert_eq!(panel.update(cx, |panel, _| (panel.said(), panel.remote_busy())), (None, None));
    assert_eq!(form.update(cx, |form, _| (form.server().to_string(), form.keeps(), form.said())), (address.clone(), true, None));
    assert!(!fetched() && served_times() == 0);

    // Sent with a box empty: nothing happens. A wrong password: tried,
    // refused again, and the form says so and stays for another.
    type_into(cx, "credentials-username", "me");
    press(cx, "credentials-send");
    cx.run_until_parked();
    assert_eq!(panel.update(cx, |panel, _| panel.remote_busy()), None);
    type_into(cx, "credentials-secret", "a-wrong-one");
    press(cx, "credentials-send");
    until(cx, &shell, "the refusal of the wrong password", |_, cx| !form.read(cx).is_busy() && form.read(cx).said().is_some());
    assert_eq!(form.update(cx, |form, _| form.said()).as_deref(), Some("凭据无效，请重试。"));
    assert!(panel.update(cx, |panel, _| panel.asking().is_some() && panel.said().is_none()));
    assert!(!fetched() && accounts().is_empty(), "nothing was fetched, and nothing kept");

    // The right one: the fetch goes through, the form goes, and the name
    // and password are kept as an account for that server.
    type_into(cx, "credentials-secret", "the-right-one");
    press(cx, "credentials-send");
    until(cx, &shell, "the fetch", |_, cx| panel.read(cx).asking().is_none() && panel.read(cx).remote_busy().is_none());
    assert_eq!(panel.update(cx, |panel, _| panel.said()), None, "a fetch that went through has nothing to say");
    assert!(fetched());
    let deadline = Instant::now() + Duration::from_secs(10);
    while accounts().is_empty() {
        assert!(Instant::now() < deadline, "the account was not kept");
        std::thread::sleep(Duration::from_millis(20));
    }
    let kept = accounts();
    assert_eq!((kept.len(), kept[0].server.as_str(), kept[0].username.as_str()), (1, address.as_str(), "me"));
    let token = runtime.block_on(codeg_lib::commands::version_control::get_account_token(kept[0].id.clone())).unwrap();
    assert_eq!(token.as_deref(), Some("the-right-one"));

    // From then on nobody is asked: the account answers for a fetch.
    let before = served_times();
    panel.update(cx, |panel, cx| panel.fetch(cx));
    until(cx, &shell, "the second fetch", |_, cx| panel.read(cx).remote_busy().is_none() && served_times() > before);
    assert!(panel.update(cx, |panel, _| panel.asking().is_none() && panel.said().is_none()));

    // Without the account the form is back; left, it goes and nothing is said.
    runtime.block_on(core.remove_account(kept[0].id.clone())).unwrap();
    panel.update(cx, |panel, cx| panel.fetch(cx));
    until(cx, &shell, "the form again", |_, cx| panel.read(cx).asking().is_some());
    press(cx, "credentials-cancel");
    assert!(panel.update(cx, |panel, _| panel.asking().is_none() && panel.said().is_none() && panel.remote_busy().is_none()));

    // With the box unticked, what is typed serves the one call and is not kept.
    panel.update(cx, |panel, cx| panel.fetch(cx));
    until(cx, &shell, "the form a third time", |_, cx| panel.read(cx).asking().is_some());
    let form = panel.update(cx, |panel, _| panel.asking()).unwrap();
    press(cx, "credentials-keep");
    assert!(!form.update(cx, |form, _| form.keeps()));
    type_into(cx, "credentials-username", "me");
    type_into(cx, "credentials-secret", "the-right-one");
    let before = served_times();
    press(cx, "credentials-send");
    until(cx, &shell, "the fetch for this once", |_, cx| panel.read(cx).asking().is_none() && panel.read(cx).remote_busy().is_none());
    assert!(served_times() > before && panel.update(cx, |panel, _| panel.said().is_none()));
    std::thread::sleep(Duration::from_millis(300));
    assert!(accounts().is_empty(), "nothing was to be kept");

    // A clone from the same server is asked for the same way, under the address.
    let clones = sandbox.workspace.join("clones");
    std::fs::create_dir_all(&clones).unwrap();
    cx.update_window(window, |_, window, cx| {
        shell.update(cx, |shell, cx| {
            shell.toggle_clone(window, cx);
            shell.set_clone_parent(clones.clone(), cx);
        })
    })
    .unwrap();
    type_into(cx, "clone-url", &format!("{address}/repo.git"));
    press(cx, "clone-go");
    until(cx, &shell, "the form for the clone", |shell, _| shell.clone_asking().is_some());
    assert!(!clones.join("repo").join(".git").exists());
    type_into(cx, "credentials-username", "me");
    type_into(cx, "credentials-secret", "the-right-one");
    press(cx, "credentials-send");
    until(cx, &shell, "the clone", |shell, _| !shell.is_cloning());
    assert_eq!(std::fs::read_to_string(clones.join("repo").join("a.txt")).unwrap(), "一\n");

    // Through all of it, the desktop's own way of asking was never used.
    assert!(!asked_the_desktop.exists(), "git asked through SSH_ASKPASS");

    runtime.shutdown_timeout(Duration::from_secs(2));
}
