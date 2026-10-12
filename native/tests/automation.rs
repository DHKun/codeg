//! Automations, in the whole window, against the scripted agent and a home
//! of its own.
//!
//! One is made through the form, which says what it is missing; started by
//! hand, it runs with nobody at the window, in a conversation of its own
//! that can be opened afterwards; given a schedule, it says when it next
//! runs; switched off it no longer does; and it is deleted after asking.
//!
//! The engine that runs them is one to a process, which is why this is a
//! test of its own.

mod common;

use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_native::automations::RunStatus;
use codeg_native::conversation::Item;
use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Shell};
use common::{register_fake_agent, Sandbox};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

fn until(cx: &mut TestAppContext, shell: &Entity<Shell>, what: &str, done: impl Fn(&Shell, &gpui_kit::App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        if shell.update(cx, |shell, cx| done(shell, cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "waiting for {what}: still not there after twenty seconds");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_shell(cx: &mut TestAppContext, sandbox: &Sandbox, runtime: &tokio::runtime::Runtime) -> (AnyWindowHandle, Entity<Shell>, Booted) {
    let launch = Launch { data_dir: sandbox.data.clone(), ..Default::default() };
    let booted = Booted::default();
    let (runtime, slot) = (runtime.handle().clone(), booted.clone());
    let (window, shell) = cx.update(|cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(1600.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    });
    (window, shell, booted)
}

#[gpui_kit::test]
fn an_automation_is_made_run_by_hand_given_a_schedule_and_deleted(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);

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

    // The page, from the foot of the sidebar: nothing there yet.
    tap(cx, "automations-toggle");
    until(cx, &shell, "the page", |shell, cx| shell.automations_page().is_some_and(|page| page.read(cx).is_loaded()));
    let page = shell.update(cx, |shell, _| shell.automations_page()).unwrap();
    assert!(page.update(cx, |page, _| page.listed().is_empty() && page.selected().is_none()));
    let told = |cx: &mut TestAppContext| page.update(cx, |page, _| page.said());

    // The form says what it is missing, a thing at a time.
    tap(cx, "automation-new");
    assert_eq!(page.update(cx, |page, _| page.form_of()), Some(None));
    tap(cx, "automation-save");
    assert_eq!(told(cx), Some((true, "名称必填".to_string())));
    write(cx, "automation-name", "问模型");
    tap(cx, "automation-save");
    assert_eq!(told(cx), Some((true, "提示词必填".to_string())));
    write(cx, "automation-prompt", "which model?");
    // The one folder there is was taken without asking; the agent is this test's.
    page.update(cx, |page, cx| page.choose_agent(&agent.as_wire(), cx));
    tap(cx, "automation-save");
    until(cx, &shell, "the automation", |_, cx| page.read(cx).listed().len() == 1);
    let made = page.update(cx, |page, _| page.listed()[0].clone());
    assert_eq!((made.name.as_str(), made.prompt.as_str(), made.cron.as_deref(), made.next_run), ("问模型", "which model?", None, None));
    assert_eq!((made.agent.as_str(), made.folder, made.enabled, made.own_worktree), (agent.as_wire().as_ref(), Some(folder), true, false));
    assert_eq!(page.update(cx, |page, _| (page.form_of(), page.selected(), page.runs().len())), (None, Some(made.id), 0));
    assert_eq!(sandbox.agents_running(), 0, "making one starts nothing");

    // Started by hand: it runs with nobody at the window, and is settled
    // when the agent's turn ends.
    tap(cx, "automation-run");
    until(cx, &shell, "the run to be settled", |_, cx| page.read(cx).runs().first().is_some_and(|run| run.status != RunStatus::Running));
    let run = page.update(cx, |page, _| page.runs()[0].clone());
    assert_eq!((run.status, run.by_hand), (RunStatus::Succeeded, true), "{:?}", run.said);
    let had_in = run.conversation.expect("the conversation it was had in");
    // The list says so too, once it has read again (it and the runs are read apart).
    until(cx, &shell, "the list to say how the run ended", |_, cx| page.read(cx).listed()[0].last_status == Some(RunStatus::Succeeded));

    // That conversation is opened from the run's line: what the agent
    // was told, and what it answered.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(("automation-run-open", 0usize), cx);
    })
    .unwrap();
    until(cx, &shell, "the run's conversation", |shell, cx| {
        shell.automations_page().is_none() && shell.front_conversation().is_some_and(|view| view.read(cx).conversation_id() == Some(had_in) && view.read(cx).transcript().len() >= 2)
    });
    let transcript = shell.update(cx, |shell, cx| shell.front_conversation().unwrap().read(cx).transcript());
    assert!(matches!(&transcript[0], Item::User { text, .. } if text.as_ref() == "which model?"), "{:?}", transcript[0]);
    assert!(transcript.iter().any(|item| matches!(item, Item::Assistant { markdown } if markdown.starts_with("model="))), "{transcript:?}");
    drop(page);

    // Back on the page it is given a schedule. A line that is no cron line
    // is said to be none as it is typed, and the core will not store it.
    tap(cx, "automations-toggle");
    until(cx, &shell, "the page again", |shell, cx| shell.automations_page().is_some_and(|page| page.read(cx).is_loaded()));
    let page = shell.update(cx, |shell, _| shell.automations_page()).unwrap();
    let told = |cx: &mut TestAppContext| page.update(cx, |page, _| page.said());
    until(cx, &shell, "its runs", |_, cx| page.read(cx).runs().len() == 1);
    tap(cx, "automation-edit");
    assert_eq!(page.update(cx, |page, _| page.form_of()), Some(Some(made.id)));
    tap(cx, "automation-scheduled");
    tap(cx, "automation-save");
    assert_eq!(told(cx), Some((true, "按计划的自动化需要 cron 表达式".to_string())));
    write(cx, "automation-cron", "every morning");
    assert!(page.update(cx, |page, _| matches!(page.preview(), Some(Err(_)))));
    tap(cx, "automation-save");
    until(cx, &shell, "the core's refusal", |_, cx| page.read(cx).said().is_some_and(|(failed, words)| failed && words.contains("cron")));
    assert_eq!(page.update(cx, |page, _| (page.form_of(), page.listed()[0].cron.clone())), (Some(Some(made.id)), None), "the form stays, nothing stored");
    write(cx, "automation-cron", "0 9 * * 1-5");
    let previewed = page.update(cx, |page, _| page.preview().cloned()).expect("a preview").expect("a cron line").expect("a time it next comes due");
    tap(cx, "automation-save");
    until(cx, &shell, "the schedule", |_, cx| page.read(cx).listed()[0].cron.is_some());
    let scheduled = page.update(cx, |page, _| page.listed()[0].clone());
    assert_eq!(scheduled.cron.as_deref(), Some("0 9 * * 1-5"));
    assert_eq!(scheduled.next_run, Some(previewed), "what was previewed is what is stored");
    assert!(previewed > chrono::Utc::now().timestamp_millis());
    assert_eq!((scheduled.id, scheduled.prompt.as_str(), scheduled.name.as_str()), (made.id, "which model?", "问模型"), "the rest is as it was");

    // Switched off, it has no next run; switched on, it has one again.
    tap(cx, "automation-enabled");
    until(cx, &shell, "it to be off", |_, cx| !page.read(cx).listed()[0].enabled);
    assert_eq!(page.update(cx, |page, _| page.listed()[0].next_run), None);
    tap(cx, "automation-enabled");
    until(cx, &shell, "it to be on", |_, cx| page.read(cx).listed()[0].enabled);
    assert_eq!(page.update(cx, |page, _| page.listed()[0].next_run), Some(previewed));

    // Deleted, after asking. What it ran is kept: the conversation is still there.
    tap(cx, "automation-remove");
    assert_eq!(page.update(cx, |page, _| page.asks_to_remove()), Some(made.id));
    cx.run_until_parked();
    assert_eq!(page.update(cx, |page, _| page.listed().len()), 1, "asking deletes nothing");
    tap(cx, "automation-remove-confirm");
    until(cx, &shell, "the automation to go", |_, cx| page.read(cx).listed().is_empty());
    assert!(shell.update(cx, |shell, _| shell.listed_conversations().contains(&had_in)));
    tap(cx, "automations-close");
    assert!(shell.update(cx, |shell, _| shell.automations_page().is_none()));

    drop(page);
    shell.update(cx, |shell, cx| shell.close_tab(0, cx));
    let deadline = Instant::now() + Duration::from_secs(10);
    while sandbox.agents_running() > 0 {
        assert!(Instant::now() < deadline, "an agent outlived the test");
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    runtime.shutdown_timeout(Duration::from_secs(2));
}
