//! Branching a session, in the whole window against the scripted agent:
//! the conversation becomes the branch and goes on in it, a new row keeps
//! the session as it was, and nothing is branched while a turn runs or at
//! an answer the agent cannot be pointed at.

mod common;

use std::time::{Duration, Instant};

use codeg_lib::db::service::{conversation_service, folder_service};
use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Shell};
use common::{register_fake_agent, said, Sandbox};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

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

#[gpui_kit::test]
fn a_session_is_branched_and_the_conversation_goes_on_in_the_branch(cx: &mut TestAppContext) {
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
    until(cx, &shell, "the folder", |shell, _| shell.has_folder(folder));
    shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(agent), cx));
    until(cx, &shell, "the conversation's view", |shell, _| shell.front_conversation().is_some());
    let view = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    until(cx, &shell, "the session", |_, cx| view.read(cx).is_connected());
    // Nothing was said: there is no row to keep the session under, so nothing to branch.
    assert!(!view.update(cx, |view, _| view.forks()));

    // Two turns, with the same answer both times.
    for prompt in ["which model?", "and the model now?"] {
        view.update(cx, |view, cx| view.submit(prompt.into(), cx));
        until(cx, &shell, "the turn to end", |_, cx| {
            let view = view.read(cx);
            !view.is_busy() && view.transcript().last() == Some(&said("model=fast")) && view.transcript().iter().any(|item| matches!(item, codeg_native::conversation::Item::User { text, .. } if text.as_ref() == prompt))
        });
    }
    let (conversation, whole, before) = view.update(cx, |view, _| (view.conversation_id().unwrap(), view.session_id().unwrap(), view.transcript()));
    assert_eq!(before.len(), 4);
    until(cx, &shell, "the row in the list", |shell, _| shell.listed_conversations() == [conversation]);
    assert!(view.update(cx, |view, _| view.can_fork()));

    // While a turn runs it is not branched, and says why.
    view.update(cx, |view, cx| view.submit("slow".into(), cx));
    until(cx, &shell, "the slow turn", |_, cx| view.read(cx).is_busy());
    assert!(view.update(cx, |view, _| view.forks() && !view.can_fork()));
    view.update(cx, |view, cx| view.fork(None, cx));
    assert_eq!(view.update(cx, |view, _| view.side_notice()).as_deref(), Some("当前有回合正在进行，暂不可分叉"));
    view.update(cx, |view, cx| view.stop(cx));
    until(cx, &shell, "the slow turn to stop", |_, cx| !view.read(cx).is_busy());
    assert_eq!(view.update(cx, |view, _| view.session_id()).as_deref(), Some(whole.as_str()));

    // An earlier answer: this agent cannot be pointed at one, so nothing is
    // branched, where the core would have branched at the end unasked.
    view.update(cx, |view, cx| view.fork(Some(1), cx));
    until(cx, &shell, "word that it cannot", |_, cx| {
        view.read(cx).side_notice().as_deref() == Some("这条回复暂时还不能作为分叉点，请稍后再试")
    });
    assert_eq!(shell.update(cx, |shell, _| shell.listed_conversations()), [conversation]);
    assert_eq!(view.update(cx, |view, _| view.session_id()).as_deref(), Some(whole.as_str()));

    // The button in the header branches at the end.
    let on_screen = view.update(cx, |view, _| view.transcript());
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("fork", cx);
    })
    .unwrap();
    until(cx, &shell, "the branch", |shell, _| shell.listed_conversations().len() == 2);
    until(cx, &shell, "word of it", |_, cx| view.read(cx).side_notice().as_deref() == Some("会话分叉成功"));
    let branch = view.update(cx, |view, _| view.session_id()).unwrap();
    assert_ne!(branch, whole, "the conversation goes on in another session");
    assert_eq!(view.update(cx, |view, _| (view.conversation_id(), view.transcript())), (Some(conversation), on_screen.clone()), "same row, same screen");
    let rows = runtime.block_on(conversation_service::list_by_folder(&core.state.db.conn, folder, None, None, None, None)).unwrap();
    let row = |id: i32| rows.iter().find(|row| row.id == id).expect("the row");
    let kept = rows.iter().find(|row| row.id != conversation).expect("the row that keeps the whole").id;
    assert_eq!(row(conversation).external_id.as_deref(), Some(branch.as_str()));
    assert_eq!(row(kept).external_id.as_deref(), Some(whole.as_str()));
    assert!(row(conversation).title.as_deref().is_some_and(|title| title.starts_with("[Fork]")), "{:?}", row(conversation).title);
    until(cx, &shell, "the tab's title", |_, cx| view.read(cx).title().starts_with("[Fork]"));
    assert_eq!(sandbox.agents_running(), 1, "the same agent process serves the branch");

    // The conversation goes on in the branch.
    view.update(cx, |view, cx| view.submit("which model, in the branch?".into(), cx));
    until(cx, &shell, "the branch's answer", |_, cx| {
        let view = view.read(cx);
        !view.is_busy() && view.transcript().len() == on_screen.len() + 2 && view.transcript().last() == Some(&said("model=fast"))
    });
    let rows = runtime.block_on(conversation_service::list_by_folder(&core.state.db.conn, folder, None, None, None, None)).unwrap();
    assert_eq!(rows.iter().find(|row| row.id == conversation).unwrap().external_id.as_deref(), Some(branch.as_str()));

    // The row that keeps the whole is opened from its history: no session,
    // so the agent has not said whether it branches. Asking opens one, and
    // the branch is made when it is there.
    shell.update(cx, |shell, cx| shell.open_conversation(kept, cx));
    until(cx, &shell, "the kept conversation", |shell, cx| {
        shell.front_conversation().is_some_and(|view| view.read(cx).conversation_id() == Some(kept) && !view.read(cx).transcript().is_empty())
    });
    let old = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    assert!(old.update(cx, |view, _| !view.is_connected() && view.can_fork()));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("fork", cx);
    })
    .unwrap();
    until(cx, &shell, "the second branch", |shell, _| shell.listed_conversations().len() == 3);
    until(cx, &shell, "word of it", |_, cx| old.read(cx).side_notice().as_deref() == Some("会话分叉成功"));
    let second = old.update(cx, |view, _| view.session_id()).unwrap();
    assert!(second != whole && second != branch, "a session of its own");
    let rows = runtime.block_on(conversation_service::list_by_folder(&core.state.db.conn, folder, None, None, None, None)).unwrap();
    assert_eq!(rows.iter().filter(|row| row.external_id.as_deref() == Some(whole.as_str())).count(), 1, "one row still keeps the whole");
    assert_eq!(rows.iter().find(|row| row.id == kept).unwrap().external_id.as_deref(), Some(second.as_str()));

    drop(old);
    drop(view);
    drop(shell);
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    runtime.block_on(core.shut_down());
    runtime.shutdown_timeout(Duration::from_secs(2));
}
