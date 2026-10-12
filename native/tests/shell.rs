//! The whole window against the scripted agent: a conversation started
//! from a folder's "+", and found again in its tab after a restart.
//!
//! The other tests take the window's parts one at a time. This one is for
//! what only shows when they meet: a new conversation gets its row from
//! the core in the middle of its first turn, and the tab that was opened
//! for it has to be stored again under that row, at a moment when the
//! database may not show the row yet.

mod common;

use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_native::conversation::Item;
use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Shell};
use common::{register_fake_agent, said, Sandbox};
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
fn a_conversation_started_in_the_window_is_back_in_its_tab_after_a_restart(cx: &mut TestAppContext) {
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
    // The folder was added behind the window's back: have it look again.
    shell.update(cx, |shell, cx| shell.open_folder(sandbox.workspace.clone(), cx));
    until(cx, &shell, "the folder", |shell, _| shell.has_folder(folder));

    // A new conversation: its tab has no row yet.
    shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(agent), cx));
    until(cx, &shell, "the conversation's view", |shell, _| shell.front_conversation().is_some());
    assert_eq!(shell.update(cx, |shell, _| shell.open_tabs()), [None]);
    let view = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    until(cx, &shell, "the session", |_, cx| view.read(cx).is_connected());
    assert_eq!(sandbox.agents_running(), 1);

    // What would be notifications are kept here instead of going to the desktop.
    let told: std::rc::Rc<std::cell::RefCell<Vec<codeg_native::notify::Notice>>> = Default::default();
    shell.update(cx, |shell, _| {
        let told = told.clone();
        shell.set_notifier(Some(std::rc::Rc::new(move |notice| told.borrow_mut().push(notice))));
    });

    // Its first prompt gives it one, and the tab is stored under it.
    view.update(cx, |view, cx| view.submit("which model?".into(), cx));
    until(cx, &shell, "the answer", |_, cx| view.read(cx).transcript().last() == Some(&said("model=fast")));
    until(cx, &shell, "the turn to end", |_, cx| !view.read(cx).is_busy());
    assert!(told.borrow().is_empty(), "the user was looking at it: nothing to tell");

    // With something else on screen, the end of its next turn is told, and
    // so is the moment it starts to wait on the user; once each.
    shell.update(cx, |shell, cx| shell.toggle_settings(cx));
    view.update(cx, |view, cx| view.submit("写个文件".into(), cx));
    until(cx, &shell, "the permission request", |_, cx| view.read(cx).needs_attention());
    until(cx, &shell, "word of it", |_, _| told.borrow().len() == 1);
    let conversation = view.update(cx, |view, _| view.conversation_id());
    assert!(conversation.is_some());
    assert_eq!(
        told.borrow()[0],
        codeg_native::notify::Notice { conversation, title: "which model?".into(), body: "Fake agent 正在等你回答".into() }
    );
    let allow = view.update(cx, |view, _| view.permission_option("allow")).expect("an option to allow it");
    view.update(cx, |view, cx| view.answer_permission(allow, cx));
    until(cx, &shell, "the turn to end", |_, cx| !view.read(cx).is_busy());
    until(cx, &shell, "word that it is done", |_, _| told.borrow().len() == 2);
    assert_eq!(told.borrow()[1].body, "Fake agent 已完成响应");
    // Switched off, nothing is told.
    shell.update(cx, |shell, cx| shell.set_notifications(false, cx));
    view.update(cx, |view, cx| view.submit("which model?".into(), cx));
    until(cx, &shell, "the third answer", |_, cx| !view.read(cx).is_busy() && view.read(cx).transcript().last() == Some(&said("model=fast")));
    cx.run_until_parked();
    assert_eq!(told.borrow().len(), 2);
    runtime.block_on(core.in_order(async {})).unwrap();
    assert!(!runtime.block_on(core.notifications_enabled()), "stored");
    shell.update(cx, |shell, cx| {
        shell.set_notifications(true, cx);
        shell.toggle_settings(cx);
    });
    until(cx, &shell, "the tab to have its row", |shell, _| shell.open_tabs().first().is_some_and(|tab| tab.is_some()));
    until(cx, &shell, "the tabs to be saved", |shell, _| shell.tabs_are_saved());
    let conversation = shell.update(cx, |shell, _| shell.open_tabs()[0]).unwrap();
    let (stored, _) = runtime.block_on(core.opened_tabs());
    assert_eq!(
        stored.iter().map(|tab| (tab.conversation_id, tab.is_active)).collect::<Vec<_>>(),
        [(Some(conversation), true)],
        "the tab is stored under the conversation's row"
    );

    // What was said is written out as Markdown, where asked: who said
    // what, in order, under the conversation's title.
    let exported = sandbox.workspace.join("导出.md");
    view.update(cx, |view, cx| view.export_to(exported.clone(), cx));
    assert_eq!(view.update(cx, |view, _| view.side_notice()).as_deref(), Some("会话已导出"));
    let document = std::fs::read_to_string(&exported).unwrap();
    assert!(document.starts_with("# ") && document.contains("- 代理: Fake agent"), "{document}");
    let (asked, answered) = (document.find("## 用户\n\nwhich model?").expect("the prompt"), document.rfind("## 助手\n\nmodel=fast").expect("the answer"));
    assert!(asked < answered);
    // Named as a page, it is written as one: the same conversation, in a
    // document a browser opens by itself.
    let page = sandbox.workspace.join("导出.html");
    view.update(cx, |view, cx| view.export_to(page.clone(), cx));
    let document = std::fs::read_to_string(&page).unwrap();
    assert!(document.starts_with("<!doctype html>") && document.contains("<meta charset=\"utf-8\">"), "{document}");
    assert!(document.contains("<h2>用户</h2>") && document.contains("model=fast") && document.contains("<li>代理: Fake agent</li>"), "{document}");
    // Somewhere that cannot be written: said, and nothing else happens.
    view.update(cx, |view, cx| view.export_to(sandbox.workspace.join("没有这个目录/x.md"), cx));
    assert!(view.update(cx, |view, _| view.side_notice()).is_some_and(|said| said.starts_with("导出失败")));

    // The window closes: the agent goes. It opens again: the tab is back,
    // with what was said, and no agent is started to show it.
    drop(view);
    drop(shell);
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    runtime.block_on(core.shut_down());
    drop(core);
    let deadline = Instant::now() + Duration::from_secs(5);
    while sandbox.agents_running() > 0 {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "the agent process outlived the window");
        std::thread::sleep(Duration::from_millis(50));
    }

    let (_window, shell, _booted) = open_shell(cx, &sandbox, &runtime);
    until(cx, &shell, "the second shell to start", |shell, _| shell.is_started());
    // The agents it offers are read as it starts, not when one next changes.
    until(cx, &shell, "the agents on offer", |shell, _| shell.agent_choices().contains(&agent));
    assert_eq!(shell.update(cx, |shell, _| shell.open_tabs()), [Some(conversation)]);
    until(cx, &shell, "the tab's view", |shell, _| shell.front_conversation().is_some());
    let view = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    until(cx, &shell, "the history", |_, cx| !view.read(cx).transcript().is_empty());
    let transcript = view.update(cx, |view, _| view.transcript());
    assert!(matches!(&transcript[0], Item::User { text, .. } if text.as_ref() == "which model?"), "{transcript:?}");
    assert_eq!(sandbox.agents_running(), 0, "reading starts no agent");
    runtime.shutdown_timeout(Duration::from_secs(2));
}
