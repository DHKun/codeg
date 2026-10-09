//! Bringing in sessions an agent keeps on the machine, in the whole window:
//! what is found is listed by folder, what is ticked is brought in, and a
//! session brought in once is not offered again.
//!
//! The sessions are two made-up Claude Code ones, written the way Claude
//! Code writes them, under a home directory that is the test's own.

mod common;

use std::time::{Duration, Instant};

use codeg_native::conversation::Item;
use codeg_native::importing::Standing;
use codeg_native::ui::{Booted, Launch, Shell};
use common::Sandbox;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions};
use serde_json::json;

fn until(cx: &mut TestAppContext, shell: &Entity<Shell>, what: &str, done: impl Fn(&Shell, &gpui_kit::App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        if shell.update(cx, |shell, cx| done(shell, cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "waiting for {what}: still not there after ten seconds");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_shell(cx: &mut TestAppContext, sandbox: &Sandbox, runtime: &tokio::runtime::Runtime) -> (AnyWindowHandle, Entity<Shell>, Booted) {
    let launch = Launch { data_dir: sandbox.data.clone(), ..Default::default() };
    let booted = Booted::default();
    let (runtime, slot) = (runtime.handle().clone(), booted.clone());
    let (window, shell) = cx.update(|cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(800.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    });
    (window, shell, booted)
}

/// A session as Claude Code keeps one: a question and its answer.
fn claude_session(home: &std::path::Path, id: &str, cwd: &std::path::Path, asked: &str, answered: &str) {
    let lines = [
        json!({
            "type": "user", "sessionId": id, "timestamp": "2026-03-01T10:00:00Z", "uuid": format!("{id}-u"),
            "cwd": cwd, "gitBranch": "main",
            "message": { "content": [{"type": "text", "text": asked}] }
        }),
        json!({
            "type": "assistant", "sessionId": id, "timestamp": "2026-03-01T10:00:02Z", "uuid": format!("{id}-a"),
            "message": {
                "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": answered}],
                "usage": { "input_tokens": 1000, "output_tokens": 200, "cache_creation_input_tokens": 300, "cache_read_input_tokens": 400 }
            }
        }),
    ];
    // The directory's name is the working directory's, with its separators made dashes.
    let project = home.join(".claude/projects").join(cwd.to_string_lossy().replace('/', "-"));
    std::fs::create_dir_all(&project).unwrap();
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(project.join(format!("{id}.jsonl")), text).unwrap();
}

#[gpui_kit::test]
fn sessions_found_on_disk_are_listed_ticked_and_brought_in(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    let elsewhere = sandbox.workspace.parent().unwrap().join("别处");
    std::fs::create_dir_all(&elsewhere).unwrap();
    claude_session(&home, "claude-sess-001", &sandbox.workspace, "第一个问题", "第一个回答");
    claude_session(&home, "claude-sess-002", &sandbox.workspace, "第二个问题", "第二个回答");
    claude_session(&home, "claude-sess-003", &elsewhere, "别处的问题", "别处的回答");

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let (window, shell, _booted) = open_shell(cx, &sandbox, &runtime);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    assert!(shell.update(cx, |shell, _| shell.listed_conversations().is_empty()));

    // The page looks through what is on disk as it comes up.
    shell.update(cx, |shell, cx| shell.toggle_import_page(cx));
    let page = shell.update(cx, |shell, _| shell.import_page()).expect("the page");
    until(cx, &shell, "the scan", |_, cx| !page.read(cx).is_scanning());
    let found = page.update(cx, |page, _| page.folders().to_vec());
    let mut seen: Vec<(String, Vec<(String, Standing)>)> = found
        .iter()
        .map(|folder| (folder.name.clone(), folder.sessions.iter().map(|session| (session.id.clone(), session.standing)).collect()))
        .collect();
    seen.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, sessions) in &mut seen {
        sessions.sort_by(|a, b| a.0.cmp(&b.0));
    }
    assert_eq!(
        seen,
        [
            ("workspace".to_string(), vec![("claude-sess-001".to_string(), Standing::New), ("claude-sess-002".to_string(), Standing::New)]),
            ("别处".to_string(), vec![("claude-sess-003".to_string(), Standing::New)]),
        ]
    );
    assert!(found.iter().all(|folder| !folder.known), "Codeg has neither folder yet");
    assert_eq!(page.update(cx, |page, _| page.picked()), 0, "nothing is ticked until it is asked for");

    // All ticked, one unticked again, and the rest brought in.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("import-all", cx);
    })
    .unwrap();
    assert_eq!(page.update(cx, |page, _| page.picked()), 3);
    let (folder, session) = found
        .iter()
        .enumerate()
        .find_map(|(at, folder)| folder.sessions.iter().position(|session| session.id == "claude-sess-002").map(|session| (at, session)))
        .unwrap();
    page.update(cx, |page, cx| page.toggle_session(folder, session, cx));
    assert_eq!(page.update(cx, |page, _| page.picked()), 2);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("import-go", cx);
    })
    .unwrap();
    until(cx, &shell, "the import", |_, cx| page.read(cx).outcome().is_some() && !page.read(cx).is_scanning());
    let outcome = page.update(cx, |page, _| page.outcome().cloned()).unwrap().expect("it went through");
    assert_eq!((outcome.imported, outcome.failed, outcome.new_folders), (2, 0, 2));

    // The list has them, each under its folder; and looking again, they are no longer offered.
    until(cx, &shell, "the conversations", |shell, _| shell.listed_conversations().len() == 2);
    let standing = |cx: &mut TestAppContext, id: &str| {
        page.update(cx, |page, _| page.folders().iter().flat_map(|folder| &folder.sessions).find(|session| session.id == id).map(|session| session.standing))
    };
    assert_eq!(standing(cx, "claude-sess-001"), Some(Standing::Imported));
    assert_eq!(standing(cx, "claude-sess-002"), Some(Standing::New));
    assert_eq!(standing(cx, "claude-sess-003"), Some(Standing::Imported));
    assert!(page.update(cx, |page, _| page.folders().iter().all(|folder| folder.known)));
    // One that is brought in cannot be ticked.
    let (folder, session) = page.update(cx, |page, _| {
        page.folders()
            .iter()
            .enumerate()
            .find_map(|(at, folder)| folder.sessions.iter().position(|session| session.id == "claude-sess-001").map(|session| (at, session)))
            .unwrap()
    });
    page.update(cx, |page, cx| page.toggle_session(folder, session, cx));
    assert_eq!(page.update(cx, |page, _| page.picked()), 0);

    // Closed, the conversations are back; one of those brought in opens with what was said in it.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("import-close", cx);
    })
    .unwrap();
    assert!(shell.update(cx, |shell, _| shell.import_page()).is_none());
    let first = shell.update(cx, |shell, _| shell.listed_conversations()[0]);
    shell.update(cx, |shell, cx| shell.open_conversation(first, cx));
    until(cx, &shell, "the conversation's view", |shell, _| shell.front_conversation().is_some());
    let view = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    until(cx, &shell, "its history", |_, cx| view.read(cx).transcript().len() >= 2);
    let transcript = view.update(cx, |view, _| view.transcript());
    assert!(matches!(&transcript[0], Item::User { text, .. } if text.ends_with("问题")), "{transcript:?}");
    assert!(matches!(&transcript[1], Item::Assistant { markdown } if markdown.ends_with("回答")), "{transcript:?}");
    // What it cost is under the answer, as Claude Code recorded it.
    assert!(
        matches!(&transcript[2], Item::Stats(stats) if stats.tokens == Some([1000, 200, 400, 300]) && stats.model.as_deref() == Some("claude-sonnet-4-6")),
        "{transcript:?}"
    );
    assert_eq!(sandbox.agents_running(), 0, "reading starts no agent");

    // What they cost, on the usage page: nothing until the agents' records
    // have been counted, then the two sessions' tokens, which are from last
    // spring and so only in the range that takes in everything.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("usage-toggle", cx);
    })
    .unwrap();
    let usage = shell.update(cx, |shell, _| shell.usage_page()).expect("the usage page");
    until(cx, &shell, "the report", |_, cx| usage.read(cx).report().is_some() && !usage.read(cx).is_busy());
    assert_eq!(usage.update(cx, |usage, _| usage.report().map(|report| (report.total, report.counted_at.is_some()))), Some((0, false)));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("usage-count", cx);
    })
    .unwrap();
    until(cx, &shell, "the counting", |_, cx| !usage.read(cx).is_busy() && usage.read(cx).report().is_some_and(|report| report.counted_at.is_some()));
    assert_eq!(usage.update(cx, |usage, _| usage.report().map(|report| report.total)), Some(0), "nothing in the last thirty days");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("usage-rangeAll", cx);
    })
    .unwrap();
    until(cx, &shell, "all of it", |_, cx| !usage.read(cx).is_busy() && usage.read(cx).report().is_some_and(|report| report.total > 0));
    let report = usage.update(cx, |usage, _| usage.report().cloned()).unwrap();
    assert_eq!(report.tokens, [2000, 400, 800, 600], "read, written, read from the cache, written to it: two sessions' worth");
    assert_eq!((report.conversations, report.turns, report.active_days), (2, 2, 1));
    assert_eq!(report.by_model.iter().map(|share| (share.label.as_str(), share.conversations)).collect::<Vec<_>>(), [("claude-sonnet-4-6", 2)]);
    assert_eq!(report.by_agent.len(), 1);
    assert_eq!(report.by_folder.len(), 2);
    assert_eq!(report.costly.len(), 2);
    // One of the costly ones is opened from there.
    let wanted = report.costly[1].conversation;
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("usage-conversation", 1usize), cx);
    })
    .unwrap();
    until(cx, &shell, "the conversation", |shell, cx| {
        shell.usage_page().is_none() && shell.front_conversation().is_some_and(|view| view.read(cx).conversation_id() == Some(wanted))
    });
    runtime.shutdown_timeout(Duration::from_secs(2));
}
