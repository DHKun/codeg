//! The board of tasks, in the whole window, against the scripted agent, a
//! home of its own and a repository of its own.
//!
//! A task is made through the form, which says what it is missing; started,
//! it is done by the agent in a worktree of its own and comes up for
//! review with what it changed; handed back, it is done some more in the
//! same place; merged, what it changed is on the branch it started from;
//! and it is put away. Another is deleted before it was ever started.
//!
//! On the way: a time to start at is set and cleared; what became of the
//! task is kept step by step; those put away are shown when asked for, as
//! a list too, narrowed by how they stand; and a task made of an issue of
//! the folder's forge knows what it was made of and can be delivered, which
//! the core refuses in its own words while the work is not committed.
//! Before any of it: how tasks are run is set for every folder, and for a
//! folder of its own in place of that, which it then follows again. A
//! task names the branch it starts from; what the form holds is kept as a
//! template, fills the form again later, and is done away with.
//!
//! The engine that runs them is one to a process, which is why this is a
//! test of its own.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_native::conversation::Item;
use codeg_native::core::Core;
use codeg_native::tasks::{Asking, Deed, Status};
use codeg_native::ui::{Booted, Launch, Shell};
use common::{register_fake_agent, Sandbox};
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
        // Tall: the forms beside the board are long, and a test presses what it can see.
        let bounds = Bounds { origin: Point::default(), size: size(px(1400.), px(1900.)) };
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
    let done = std::process::Command::new("git").args(args).current_dir(at).output().expect("git runs");
    assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

#[gpui_kit::test]
fn a_task_is_made_done_in_a_worktree_reviewed_handed_back_and_merged(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);

    // The folder is a repository with something in it: a task works in a
    // worktree of it, and is merged back into the branch it has out.
    let repo = sandbox.workspace.clone();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (key, value) in [("user.name", "t"), ("user.email", "t@example.invalid"), ("commit.gpgsign", "false")] {
        git(&repo, &["config", key, value]);
    }
    std::fs::write(repo.join("README.md"), "# 仓库\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first"]);

    let (window, shell, booted) = open_shell(cx, &sandbox, &runtime);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    let core: std::sync::Arc<Core> = booted.lock().unwrap().clone().expect("the core is up");
    let (agent, folder) = runtime.block_on(async {
        let agent = register_fake_agent(&core).await;
        let folder = folder_service::add_folder(&core.state.db.conn, &sandbox.workspace()).await.unwrap().id;
        (agent, folder)
    });
    shell.update(cx, |shell, cx| shell.open_folder(sandbox.workspace.clone(), cx));
    until(cx, &shell, "the folder and the agent", |shell, _| shell.has_folder(folder) && shell.agent_choices().contains(&agent));
    // Opening the folder said so, over the foot of the sidebar; what is
    // said slides in past the buttons there. They are pressed once it has gone.
    for _ in 0..120 {
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
    }

    let tap = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };
    let write = |cx: &mut TestAppContext, id: &'static str, text: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
            window.press("ctrl-a", cx);
            window.input(text, cx);
        })
        .unwrap();
    };

    // The board, from the foot of the sidebar: nothing on it yet.
    tap(cx, "tasks-toggle");
    until(cx, &shell, "the board", |shell, cx| shell.tasks_page().is_some_and(|page| page.read(cx).is_loaded()));
    let page = shell.update(cx, |shell, _| shell.tasks_page()).unwrap();
    assert!(page.update(cx, |page, _| page.listed().is_empty()));
    let told = |cx: &mut TestAppContext| page.update(cx, |page, _| page.said());
    let status = |cx: &mut TestAppContext, id: i32| page.update(cx, |page, _| page.task(id).map(|task| task.status));
    let tap_at = |cx: &mut TestAppContext, id: (&'static str, usize)| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };

    // ---- how tasks are run, unless a task says otherwise ---------------------------

    let stored = |folder: Option<i32>| runtime.block_on(core.task_settings(folder)).unwrap();
    let (before, _) = stored(None);
    tap(cx, "tasks-settings");
    until(cx, &shell, "the settings", |_, cx| page.read(cx).settings().is_some());
    page.update(cx, |page, _| {
        let form = page.settings().unwrap();
        assert_eq!((form.folder, form.own, form.stage, form.values.merge_strategy.as_str(), form.values.auto_process), (None, false, "all", "squash", false));
    });
    // For every folder: one more at a time, and words that go with everything an agent is told.
    tap(cx, "task-settings-concurrent-more");
    write(cx, "task-settings-words", "始终用中文回复");
    tap(cx, "task-settings-save");
    until(cx, &shell, "the settings to be stored", |_, cx| page.read(cx).settings().is_none());
    let (everywhere, _) = stored(None);
    assert_eq!((everywhere.max_concurrent, everywhere.stage_prompts.get("all").map(String::as_str)), (before.max_concurrent + 1, Some("始终用中文回复")));

    // The folder's own, in place of those: they start from what it followed.
    tap(cx, "tasks-settings");
    until(cx, &shell, "the settings again", |_, cx| page.read(cx).settings().is_some());
    tap_at(cx, ("task-settings-scope", 1));
    until(cx, &shell, "the folder's settings", |_, cx| page.read(cx).settings().is_some_and(|form| form.folder == Some(folder)));
    assert!(!page.update(cx, |page, _| page.settings().unwrap().own));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("task-settings-squash").is_none(), "one that follows has nothing of its own to set");
    })
    .unwrap();
    tap(cx, "task-settings-source-custom");
    until(cx, &shell, "settings of its own", |_, cx| page.read(cx).settings().is_some_and(|form| form.own));
    assert_eq!(page.update(cx, |page, _| page.settings().map(|form| (form.values.max_concurrent, form.values.stage_prompts.len()))), Some((everywhere.max_concurrent, 1)));
    tap(cx, "task-settings-merge");
    tap(cx, "task-settings-delete-worktree");
    tap(cx, "task-settings-compact-more");
    tap(cx, "task-settings-compact-more");
    write(cx, "task-settings-init", "pnpm install");
    write(cx, "task-settings-root", "~/codeg-worktrees");
    // Another stage's words; gone back, the first's are as they were left.
    tap_at(cx, ("task-settings-stage", 4));
    write(cx, "task-settings-words", "提交信息用中文");
    tap_at(cx, ("task-settings-stage", 0));
    assert_eq!(page.update(cx, |page, _| page.settings().map(|form| (form.stage, form.values.stage_prompts.get("merge").cloned()))), Some(("all", Some("提交信息用中文".to_string()))));
    tap(cx, "task-settings-save");
    until(cx, &shell, "the folder's own to be stored", |_, cx| page.read(cx).settings().is_none());
    let (still, own) = stored(Some(folder));
    let own = own.expect("the folder has settings of its own");
    assert_eq!((own.merge_strategy.as_str(), own.delete_worktree_default, own.auto_compact_percent, own.init_command.as_deref(), own.worktree_root.as_deref()), ("merge", false, 10, Some("pnpm install"), Some("~/codeg-worktrees")));
    assert_eq!(own.stage_prompts.iter().map(|(stage, words)| (stage.as_str(), words.as_str())).collect::<Vec<_>>(), [("all", "始终用中文回复"), ("merge", "提交信息用中文")]);
    assert_eq!((still.merge_strategy.as_str(), still.delete_worktree_default, still.init_command), ("squash", true, None), "those for every folder are as they were");
    // Back to following: the folder has none of its own any more.
    tap(cx, "tasks-settings");
    until(cx, &shell, "the settings once more", |_, cx| page.read(cx).settings().is_some());
    tap_at(cx, ("task-settings-scope", 1));
    until(cx, &shell, "the folder's own settings", |_, cx| page.read(cx).settings().is_some_and(|form| form.folder == Some(folder) && form.own));
    tap(cx, "task-settings-source-global");
    until(cx, &shell, "the folder to follow", |_, cx| page.read(cx).settings().is_some_and(|form| !form.own));
    tap(cx, "task-settings-save");
    until(cx, &shell, "the folder's own to go", |_, cx| page.read(cx).settings().is_none());
    assert!(stored(Some(folder)).1.is_none());

    // The form says what it is missing, a thing at a time.
    tap(cx, "task-new");
    assert_eq!(page.update(cx, |page, _| page.form_of()), Some(None));
    tap(cx, "task-save");
    assert_eq!(told(cx), Some((true, "请输入标题".to_string())));
    write(cx, "task-title", "写个产出");
    tap(cx, "task-save");
    assert_eq!(told(cx), Some((true, "请输入任务描述".to_string())));
    write(cx, "task-prompt", "落盘：把结果写进文件");
    page.update(cx, |page, cx| page.choose_agent(&agent.as_wire(), cx));
    // The branch it starts from is named; and what the form holds is kept to make others from.
    write(cx, "task-base", "main");
    assert!(page.update(cx, |page, _| page.templates().is_empty()));
    tap(cx, "task-template-keep");
    until(cx, &shell, "the template", |_, cx| page.read(cx).templates().len() == 1);
    let kept = page.update(cx, |page, _| page.templates()[0].clone());
    assert_eq!((kept.name.as_str(), kept.title.as_str(), kept.prompt.as_str(), kept.agent.as_deref()), ("写个产出", "写个产出", "落盘：把结果写进文件", Some(agent.as_wire().as_ref())));
    tap(cx, "task-save");
    until(cx, &shell, "the task", |_, cx| page.read(cx).listed().len() == 1);
    let made = page.update(cx, |page, _| page.listed()[0].clone());
    assert_eq!(made.wanted_base.as_deref(), Some("main"));
    assert_eq!((made.title.as_str(), made.prompt.as_str(), made.status, made.folder), ("写个产出", "落盘：把结果写进文件", Status::Todo, folder));
    assert_eq!((made.agent.as_deref(), made.conversation, made.changed), (Some(agent.as_wire().as_ref()), None, None));
    assert_eq!(page.update(cx, |page, _| (page.form_of(), page.selected())), (None, Some(made.id)));
    assert_eq!(sandbox.agents_running(), 0, "making one starts nothing");
    let id = made.id;

    // A time to start at by itself: one that cannot be read is said to be none; set, it is on the task;
    // cleared, it is gone. (Far off: nothing starts while this test runs.)
    tap(cx, "task-schedule");
    assert_eq!(page.update(cx, |page, _| page.asking()), Some(Asking::Schedule));
    write(cx, "task-when", "明天吧");
    tap(cx, "task-answer");
    assert!(told(cx).is_some_and(|(failed, _)| failed) && page.update(cx, |page, _| page.asking()) == Some(Asking::Schedule));
    write(cx, "task-when", "2099-01-02 09:30");
    tap(cx, "task-answer");
    until(cx, &shell, "the time to be set", |_, cx| page.read(cx).task(id).is_some_and(|task| task.scheduled.is_some()));
    assert_eq!(page.update(cx, |page, _| page.task(id).unwrap().scheduled), codeg_native::tasks::moment_of("2099-01-02 09:30"));
    assert_eq!((told(cx), status(cx, id), sandbox.agents_running()), (Some((false, "已定时：2099-01-02 09:30".to_string())), Some(Status::Todo), 0));
    tap(cx, "task-schedule");
    tap(cx, "task-when-clear");
    until(cx, &shell, "the time to be cleared", |_, cx| page.read(cx).task(id).is_some_and(|task| task.scheduled.is_none()));
    assert_eq!(told(cx), Some((false, "已清除定时".to_string())));

    // Started: the agent does it in a worktree of the task's own, and when
    // its turn ends the task is up for review with what it changed.
    tap(cx, "task-start");
    until(cx, &shell, "the task to be up for review", |_, cx| page.read(cx).task(id).is_some_and(|task| task.status == Status::Review || task.status == Status::Failed));
    let reviewed = page.update(cx, |page, _| page.task(id).cloned()).unwrap();
    assert_eq!(reviewed.status, Status::Review, "{:?}", reviewed.error);
    assert!(reviewed.conversation.is_some() && reviewed.work_branch.is_some());
    // The status bar says one waits for the user.
    until(cx, &shell, "the count of what waits", |shell, _| shell.tasks_waiting() == 1);
    assert!(!repo.join("task-output.txt").exists(), "the folder itself is untouched: the work is in the worktree");
    until(cx, &shell, "what it changed", |_, cx| !page.read(cx).changed().is_empty());
    assert_eq!(page.update(cx, |page, _| page.changed().to_vec()), [("task-output.txt".to_string(), 1, 0)]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("task-file", 0usize), cx);
    })
    .unwrap();
    until(cx, &shell, "the file's changes", |_, cx| page.read(cx).shown().is_some());
    assert!(page.update(cx, |page, _| page.shown().is_some_and(|(file, lines)| file == "task-output.txt" && lines > 0)));

    // What became of it is kept, step by step, from its making on. A task that was not made of a
    // forge's item is not delivered to one.
    until(cx, &shell, "the task's record", |_, cx| page.read(cx).steps().len() >= 2);
    let kinds: Vec<String> = page.update(cx, |page, _| page.steps().iter().map(|step| step.kind.clone()).collect());
    assert_eq!(kinds.first().map(String::as_str), Some("created"), "{kinds:?}");
    assert!(kinds.iter().any(|kind| kind == "status_changed"), "{kinds:?}");
    assert!(page.update(cx, |page, _| page.steps().windows(2).all(|pair| pair[0].at <= pair[1].at)), "oldest first");
    let offered = page.update(cx, |page, _| page.offered(&reviewed));
    assert!(offered.contains(&Deed::Merge) && !offered.contains(&Deed::Deliver), "{offered:?}");

    // Handed back with what is still to be done: the same agent goes on in
    // the same worktree, and the task comes up for review again.
    tap(cx, "task-return");
    assert_eq!(page.update(cx, |page, _| page.asking()), Some(Asking::Feedback));
    write(cx, "task-words", "再落盘一次");
    tap(cx, "task-answer");
    until(cx, &shell, "the task to be taken up again", |_, cx| page.read(cx).task(id).is_some_and(|task| task.status != Status::Review));
    until(cx, &shell, "the task to be up for review again", |_, cx| page.read(cx).task(id).is_some_and(|task| task.status == Status::Review || task.status == Status::Failed));
    assert_eq!(status(cx, id), Some(Status::Review));
    until(cx, &shell, "the second line", |_, cx| page.read(cx).changed().first().is_some_and(|(_, added, _)| *added == 2));

    // Merged, under a message that starts as the task's title: what it
    // changed is on the branch the folder has out, committed.
    tap(cx, "task-merge");
    assert_eq!(page.update(cx, |page, _| page.asking()), Some(Asking::MergeMessage));
    tap(cx, "task-answer");
    until(cx, &shell, "the task to be merged", |_, cx| page.read(cx).task(id).is_some_and(|task| matches!(task.status, Status::Done | Status::Failed | Status::Review)) && page.read(cx).asking().is_none());
    until(cx, &shell, "the merge to land", |_, cx| page.read(cx).task(id).is_some_and(|task| task.status == Status::Done || task.status == Status::Failed));
    let merged = page.update(cx, |page, _| page.task(id).cloned()).unwrap();
    assert_eq!(merged.status, Status::Done, "{:?}", merged.error);
    assert_eq!(std::fs::read_to_string(repo.join("task-output.txt")).unwrap().lines().count(), 2);
    assert_eq!(git(&repo, &["branch", "--show-current"]), "main");
    assert!(git(&repo, &["log", "--format=%s", "-5"]).lines().any(|subject| subject.contains("写个产出")), "{}", git(&repo, &["log", "--format=%s", "-5"]));
    assert_eq!(git(&repo, &["status", "--porcelain"]), "", "nothing left uncommitted in the folder");

    until(cx, &shell, "nothing to wait any more", |shell, _| shell.tasks_waiting() == 0);

    // Put away: off the board.
    tap(cx, "task-archive");
    until(cx, &shell, "the task to be put away", |_, cx| page.read(cx).listed().is_empty());
    // Those put away are shown when asked for, and one of them can only be brought back or deleted.
    tap(cx, "tasks-archived");
    until(cx, &shell, "the task that was put away", |_, cx| page.read(cx).shows_archived() && page.read(cx).listed().len() == 1);
    let away = page.update(cx, |page, _| page.listed()[0].clone());
    assert!(away.archived && away.id == id);
    assert_eq!(page.update(cx, |page, _| page.offered(&away)), [Deed::Unarchive, Deed::Delete]);
    // As a list: the same tasks, narrowed to those that stand one way.
    tap(cx, "tasks-view");
    assert!(page.update(cx, |page, _| page.is_list() && page.rows().len() == 1));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("task-row", id as usize)).is_some() && window.try_find(("task-card", id as usize)).is_none());
    })
    .unwrap();
    page.update(cx, |page, cx| page.set_only(Some(Status::Todo), cx));
    assert!(page.update(cx, |page, _| page.rows().is_empty()));
    page.update(cx, |page, cx| page.set_only(Some(Status::Done), cx));
    assert_eq!(page.update(cx, |page, _| page.rows().iter().map(|task| task.id).collect::<Vec<_>>()), [id]);
    page.update(cx, |page, cx| page.set_only(None, cx));
    tap(cx, "tasks-view");
    tap(cx, "tasks-archived");
    until(cx, &shell, "the board without those put away", |_, cx| !page.read(cx).is_list() && !page.read(cx).shows_archived() && page.read(cx).listed().is_empty());

    // A task made of an issue of the folder's forge. The folder's remote is on a forge of this test's
    // own, which knows one token and says whose it is; it is no git server, and has nothing to push to.
    let forge = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", forge.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read as _, Write as _};
        for mut stream in forge.incoming().flatten() {
            let mut request = Vec::new();
            let mut piece = [0u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut piece) {
                    Ok(read) if read > 0 => request.extend_from_slice(&piece[..read]),
                    _ => break,
                }
            }
            let request = String::from_utf8_lossy(&request).to_lowercase();
            let (status, body) = match request.starts_with("get /api/v1/user ") && request.contains("authorization: token good-token") {
                true => ("200 OK", r#"{"login":"tester","avatar_url":null}"#),
                false => ("404 Not Found", r#"{"message":"not found"}"#),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    git(&repo, &["remote", "add", "origin", &format!("{address}/acme/app.git")]);
    runtime.block_on(core.add_account(codeg_native::accounts::Kind::Gitea, address.clone(), String::new(), "good-token".into())).unwrap();
    let remote = runtime.block_on(core.forge_remote(folder)).unwrap().expect("the folder's remote is a forge's");
    let issue = codeg_lib::forge::ForgeIssueRow {
        number: 7,
        title: "界面空白时没有提示".into(),
        body: Some("第一次打开什么都没有。".into()),
        state: "open".into(),
        draft: false,
        labels: Vec::new(),
        author: Some("alice".into()),
        author_avatar: None,
        updated_at: None,
        html_url: format!("{address}/acme/app/issues/7"),
        is_pr: false,
        comments: 0,
    };
    let started = runtime.block_on(core.forge_start_task(folder, &remote, &issue, "fix", Some(agent.as_wire().into_owned()), Some("落盘：照议题改".into()), false, false)).unwrap();
    let codeg_native::forge::Started::Made(of_issue) = started else { panic!("{started:?}") };
    until(cx, &shell, "the issue's task on the board", |_, cx| page.read(cx).task(of_issue).is_some());
    let source = page.update(cx, |page, _| page.task(of_issue).unwrap().source.clone()).expect("it knows what it was made of");
    assert_eq!((source.change, source.repo.as_str(), source.number, source.delivered), (false, "acme/app", 7, None));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("task-card", of_issue as usize), cx);
    })
    .unwrap();
    assert_eq!(page.update(cx, |page, _| page.selected()), Some(of_issue));
    tap(cx, "task-start");
    until(cx, &shell, "the issue's task to be up for review", |_, cx| page.read(cx).task(of_issue).is_some_and(|task| task.status == Status::Review || task.status == Status::Failed));
    let reviewed = page.update(cx, |page, _| page.task(of_issue).cloned()).unwrap();
    assert_eq!(reviewed.status, Status::Review, "{:?}", reviewed.error);
    // Up for review, it can be delivered: asked about first, under a title that starts as the issue's.
    assert!(page.update(cx, |page, _| page.offered(&reviewed)).contains(&Deed::Deliver));
    tap(cx, "task-deliver");
    assert_eq!(page.update(cx, |page, _| page.asking()), Some(Asking::Deliver));
    tap(cx, "task-deliver-draft");
    // What it changed was never committed (the scripted agent commits nothing): the core will not
    // publish that, says so, and the form stays for when it has been put right.
    tap(cx, "task-answer");
    until(cx, &shell, "the refusal to deliver", |_, cx| page.read(cx).said().is_some());
    let refused = told(cx).unwrap();
    assert!(refused.0 && refused.1.starts_with("the task worktree still has uncommitted changes"), "{refused:?}");
    assert_eq!(page.update(cx, |page, _| (page.asking(), page.delivered().map(str::to_string))), (Some(Asking::Deliver), None));
    assert_eq!(status(cx, of_issue), Some(Status::Review), "nothing came of it");
    // Given up, and deleted.
    page.update(cx, |page, cx| page.stop_asking(cx));
    tap(cx, "task-cancel");
    until(cx, &shell, "the issue's task to be given up", |_, cx| page.read(cx).task(of_issue).is_some_and(|task| task.status == Status::Canceled));
    // Deleted with its worktree, as is asked first: the worktree holds work nobody committed, so the
    // core keeps both and says so. The question stays; without the worktree, the task goes.
    tap(cx, "task-delete");
    assert!(page.update(cx, |page, _| page.asks_to_remove() == Some(of_issue) && page.removes_worktree()));
    tap(cx, "task-delete-confirm");
    until(cx, &shell, "the refusal to delete the work", |_, cx| page.read(cx).said().is_some());
    let refused = told(cx).unwrap();
    assert!(refused.0 && refused.1.starts_with("the worktree was kept"), "{refused:?}");
    assert_eq!(page.update(cx, |page, _| (page.asks_to_remove(), page.listed().len())), (Some(of_issue), 1));
    tap(cx, "task-delete-worktree");
    assert!(!page.update(cx, |page, _| page.removes_worktree()));
    tap(cx, "task-delete-confirm");
    until(cx, &shell, "the issue's task to go", |_, cx| page.read(cx).listed().is_empty());
    until(cx, &shell, "nothing to wait for", |shell, _| shell.tasks_waiting() == 0);

    // Another, deleted before it was ever started; deleting asks first. (The worktree that was kept
    // just now is a folder of its own in the sidebar, and not one a task is made in: the form still
    // has the one project to offer, and takes it.)
    tap(cx, "task-new");
    // From the template kept earlier: pressed, it fills the form. Then it is done away with.
    until(cx, &shell, "the templates", |_, cx| page.read(cx).templates().len() == 1);
    tap_at(cx, ("task-template", 0));
    assert_eq!(page.update(cx, |page, cx| page.form_holds(cx)), Some(("写个产出".to_string(), "落盘：把结果写进文件".to_string(), Some(folder))));
    tap_at(cx, ("task-template-drop", 0));
    until(cx, &shell, "the template to go", |_, cx| page.read(cx).templates().is_empty());
    write(cx, "task-title", "不做了");
    write(cx, "task-prompt", "which model?");
    page.update(cx, |page, cx| page.choose_agent(&agent.as_wire(), cx));
    tap(cx, "task-save");
    until(cx, &shell, "the second task", |_, cx| page.read(cx).listed().len() == 1);
    let second = page.update(cx, |page, _| page.listed()[0].id);
    tap(cx, "task-delete");
    assert_eq!(page.update(cx, |page, _| page.asks_to_remove()), Some(second));
    cx.run_until_parked();
    assert_eq!(page.update(cx, |page, _| page.listed().len()), 1, "asking deletes nothing");
    tap(cx, "task-delete-confirm");
    until(cx, &shell, "the second task to go", |_, cx| page.read(cx).listed().is_empty());

    tap(cx, "tasks-close");
    assert!(shell.update(cx, |shell, _| shell.tasks_page().is_none()));
    drop(page);

    // A task made out of an answer in a conversation: the board comes up
    // with its form open, the answer as the description, its first line as
    // the title, in the conversation's folder.
    shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(agent), cx));
    until(cx, &shell, "a conversation", |shell, cx| shell.front_conversation().is_some_and(|view| view.read(cx).is_connected()));
    let view = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    view.update(cx, |view, cx| view.submit("which model?".into(), cx));
    until(cx, &shell, "its answer", |_, cx| !view.read(cx).is_busy() && view.read(cx).transcript().len() >= 2);
    let answered = view.update(cx, |view, _| view.transcript().iter().position(|item| matches!(item, Item::Assistant { .. }))).expect("an answer");
    view.update(cx, |view, cx| view.make_task_from(answered, cx));
    until(cx, &shell, "the form on the board", |shell, cx| shell.tasks_page().is_some_and(|page| page.read(cx).form_of() == Some(None)));
    let held = shell.update(cx, |shell, cx| shell.tasks_page().unwrap().read(cx).form_holds(cx)).unwrap();
    assert_eq!(held, ("model=fast".to_string(), "model=fast".to_string(), Some(folder)));
    shell.update(cx, |shell, cx| shell.toggle_tasks_page(cx));
    drop(view);
    shell.update(cx, |shell, cx| shell.close_tabs_but(None, cx));
    let deadline = Instant::now() + Duration::from_secs(10);
    while sandbox.agents_running() > 0 {
        assert!(Instant::now() < deadline, "an agent outlived the test");
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    runtime.shutdown_timeout(Duration::from_secs(2));
}
