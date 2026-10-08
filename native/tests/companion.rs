//! An agent's questions, asked through the companion program and answered
//! in the window.
//!
//! The scripted agent is handed `codeg-mcp` as an MCP server, the way every
//! agent that takes MCP servers is. Asked to, it starts it, lists its tools
//! and calls `ask_user_question`, which goes companion → the core's
//! listener → the session → the card above the composer, and comes back the
//! same way when the user has answered. Nothing here is a stand-in: the
//! companion is the real binary, built from the core's package.

mod common;

use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_native::conversation::{ConversationView, Item};
use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Shell};
use common::{companions_running, register_fake_agent_with_mcp, Sandbox};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

fn until(cx: &mut TestAppContext, shell: &Entity<Shell>, what: &str, done: impl Fn(&Shell, &gpui_kit::App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        if shell.update(cx, |shell, cx| done(shell, cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "waiting for {what}: still not there after fifteen seconds");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_shell(cx: &mut TestAppContext, sandbox: &Sandbox, runtime: &tokio::runtime::Runtime) -> (AnyWindowHandle, Entity<Shell>, Booted) {
    let launch = Launch { data_dir: sandbox.data.clone(), ..Default::default() };
    let booted = Booted::default();
    let (runtime, slot) = (runtime.handle().clone(), booted.clone());
    let (window, shell) = cx.update(|cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(900.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    });
    (window, shell, booted)
}

/// What the agent said, oldest first.
fn answers(cx: &mut TestAppContext, view: &Entity<ConversationView>) -> Vec<String> {
    view.update(cx, |view, _| {
        view.transcript()
            .into_iter()
            .filter_map(|item| match item {
                Item::Assistant { markdown } => Some(markdown.to_string()),
                _ => None,
            })
            .collect()
    })
}

#[gpui_kit::test]
fn an_agents_questions_are_answered_in_the_window(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    // SAFETY: the same; the core has not booted.
    unsafe { common::companion() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);

    let (window, shell, booted) = open_shell(cx, &sandbox, &runtime);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    let core: std::sync::Arc<Core> = booted.lock().unwrap().clone().expect("the core is up");
    let (agent, folder) = runtime.block_on(async {
        let agent = register_fake_agent_with_mcp(&core).await;
        let folder = folder_service::add_folder(&core.state.db.conn, &sandbox.workspace()).await.unwrap().id;
        (agent, folder)
    });
    shell.update(cx, |shell, cx| shell.open_folder(sandbox.workspace.clone(), cx));
    until(cx, &shell, "the folder", |shell, _| shell.has_folder(folder));
    shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(agent), cx));
    until(cx, &shell, "the conversation's view", |shell, _| shell.front_conversation().is_some());
    let view = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    until(cx, &shell, "the session", |_, cx| view.read(cx).is_connected());
    assert_eq!(companions_running(), 0, "an agent starts its companion when it first uses it");

    let question = |cx: &mut TestAppContext| view.update(cx, |view, _| view.question());
    let asked = |cx: &mut TestAppContext, shell: &Entity<Shell>, what: &str| {
        let view = view.clone();
        until(cx, shell, what, move |_, cx| view.read(cx).needs_attention());
    };
    let click = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };
    let ready = |cx: &mut TestAppContext, shell: &Entity<Shell>| {
        let view = view.clone();
        until(cx, shell, "the turn to end", move |_, cx| !view.read(cx).is_busy() && view.read(cx).is_connected());
    };

    // ---- asked, and answered by clicking ------------------------------------

    view.update(cx, |view, cx| view.submit("提问".into(), cx));
    asked(cx, &shell, "the first question");
    // With nothing chosen in the settings the companion offers the two
    // groups that are on by default: asking the user, and reading another
    // session. Handing work to other agents and looking for feedback are
    // the user's to switch on; what this shell does not serve (automations,
    // board tasks, browser tabs, the desktop) is never offered.
    let tools = answers(cx, &view).into_iter().find(|said| said.starts_with("工具：")).expect("the agent lists the tools");
    assert_eq!(tools.trim(), "工具：ask_user_question get_session_info");
    assert_eq!(companions_running(), 1);

    let (first, at, of) = question(cx).expect("a question is in front");
    assert_eq!((first.question.as_str(), first.header.as_str(), first.multi_select, at, of), ("用哪种做法？", "做法", false, 1, 2));
    assert_eq!(first.options.iter().map(|option| option.label.as_str()).collect::<Vec<_>>(), ["小步改", "重写"]);
    // One answer: a click on a choice answers it and brings the next one up.
    click(cx, ("question-option", 1usize).into());
    let (second, at, of) = question(cx).expect("the second question");
    assert_eq!((second.question.as_str(), second.multi_select, at, of), ("要带上哪些？", true, 2, 2));
    // Several: clicks pick, and the button under them answers.
    click(cx, ("question-option", 2usize).into());
    click(cx, ("question-option", 0usize).into());
    assert!(view.update(cx, |view, _| view.is_option_picked("测试") && view.is_option_picked("示例") && !view.is_option_picked("文档")));
    assert_eq!(question(cx).map(|(_, at, _)| at), Some(2), "picking does not answer");
    click(cx, "question-confirm".into());

    // The tool call returns to the agent with what was chosen.
    ready(cx, &shell);
    let told = answers(cx, &view).into_iter().rfind(|said| said.starts_with("回答：")).expect("the agent says what it was told");
    for chosen in ["重写", "测试", "示例"] {
        assert!(told.contains(chosen), "{chosen} was chosen; the agent was told {told}");
    }
    assert!(!told.contains("文档") && !told.contains("小步改"), "only what was chosen; the agent was told {told}");
    assert!(question(cx).is_none() && !view.update(cx, |view, _| view.needs_attention()));

    // ---- asked again, and answered in the user's own words -------------------

    view.update(cx, |view, cx| view.submit("再提问".into(), cx));
    asked(cx, &shell, "the questions again");
    let before = answers(cx, &view).len();
    // Typed into the box under the card and sent with Enter.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("composer", cx);
        window.input("先别动，我看完再说", cx);
        window.press("enter", cx);
    })
    .unwrap();
    assert_eq!(question(cx).map(|(_, at, _)| at), Some(2), "it answered the question, and was not sent as a prompt");
    assert!(view.update(cx, |view, cx| view.submit("都要".into(), cx)));
    ready(cx, &shell);
    let told = answers(cx, &view).into_iter().skip(before).rfind(|said| said.starts_with("回答：")).expect("the second answer");
    assert!(told.contains("先别动，我看完再说") && told.contains("都要"), "the agent was told {told}");

    // ---- asked a third time, and declined ------------------------------------

    view.update(cx, |view, cx| view.submit("第三次提问".into(), cx));
    asked(cx, &shell, "the questions a third time");
    let before = answers(cx, &view).len();
    click(cx, "question-skip".into());
    ready(cx, &shell);
    assert!(question(cx).is_none());
    let told = answers(cx, &view).into_iter().skip(before).rfind(|said| said.starts_with("回答：")).expect("the agent goes on");
    assert!(!told.contains("重写") && !told.contains("测试"), "nothing was chosen; the agent was told {told}");

    // The window closes: the agent goes, and its companion with it.
    drop(view);
    drop(shell);
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    runtime.block_on(core.shut_down());
    drop(core);
    let deadline = Instant::now() + Duration::from_secs(5);
    while sandbox.agents_running() > 0 || companions_running() > 0 {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "left behind: {} agent(s), {} companion(s)", sandbox.agents_running(), companions_running());
        std::thread::sleep(Duration::from_millis(50));
    }
    runtime.shutdown_timeout(Duration::from_secs(2));
}
