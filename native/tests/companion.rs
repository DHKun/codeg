//! What an agent does through the companion program, in the window: its
//! questions answered, and notes left for it while it works.
//!
//! The scripted agent is handed `codeg-mcp` as an MCP server, the way every
//! agent that takes MCP servers is. Asked to, it starts it, lists its tools
//! and calls `ask_user_question`, which goes companion → the core's
//! listener → the session → the card above the composer, and comes back the
//! same way when the user has answered. With the tool for notes switched
//! on from the settings page, an agent that is working looks for them
//! through `check_user_feedback`, and what the user types meanwhile reaches
//! it there. Nothing here is a stand-in: the companion is the real binary,
//! built from the core's package.

mod common;

use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_native::conversation::{ConversationView, Item};
use codeg_native::core::{CompanionState, Core};
use codeg_native::tools_setting::ToolGroups;
use codeg_native::ui::{Booted, Launch, Section, Shell};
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

/// How many prompts the user has sent.
fn prompts(cx: &mut TestAppContext, view: &Entity<ConversationView>) -> usize {
    view.update(cx, |view, _| view.transcript().iter().filter(|item| matches!(item, Item::User { .. })).count())
}

#[gpui_kit::test]
fn an_agent_asks_is_left_notes_and_hands_work_on_through_the_companion(cx: &mut TestAppContext) {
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

    // The status bar knows the listener answers, and how many sessions it serves.
    shell.update(cx, |shell, cx| shell.refresh_companion(cx));
    until(cx, &shell, "word of the companion's service", |shell, _| shell.companion().is_some_and(|status| status.state == CompanionState::Running));
    let status = shell.update(cx, |shell, _| shell.companion().cloned()).unwrap();
    assert_eq!((status.sessions, status.delegations), (1, 0), "the one session that is open, handing nothing on");
    assert!(status.can_start && status.program.is_some() && !status.socket.is_empty() && status.last_error.is_none());
    assert_eq!(shell.update(cx, |shell, _| shell.companion_lines()[0].clone()), "codeg-mcp 服务 · 运行中");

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

    // ---- notes left while the agent works -----------------------------------

    // This session's agent was launched without the tool for notes (it is
    // off until switched on), so there is nowhere for one to go.
    assert!(!view.update(cx, |view, _| view.takes_notes()));

    // Switched on at the settings page: for sessions opened from now on.
    shell.update(cx, |shell, cx| shell.show_settings(Section::Collaboration, cx));
    until(cx, &shell, "the tools part of the settings", |shell, cx| {
        shell.tools_setting_view().is_some_and(|tools| tools.read(cx).is_loaded())
    });
    let tools = shell.update(cx, |shell, _| shell.tools_setting_view()).unwrap();
    assert_eq!(
        tools.update(cx, |tools, _| tools.groups()),
        ToolGroups { delegation: false, feedback: false, ask: true, sessions: true, automations: false, taskboard: false },
        "what the core starts with"
    );
    click(cx, "tools-feedback".into());
    assert!(tools.update(cx, |tools, _| tools.groups().feedback));
    runtime.block_on(core.in_order(async {})).unwrap();
    assert!(runtime.block_on(core.tool_groups()).feedback, "stored, not only shown");
    // The two that let an agent make things that outlast the conversation
    // are off until asked for, each by its own switch; and off again here,
    // so that the agents below are handed what they were before.
    click(cx, "tools-taskboard".into());
    runtime.block_on(core.in_order(async {})).unwrap();
    let stored = runtime.block_on(core.tool_groups());
    assert!(stored.taskboard && !stored.automations, "{stored:?}");
    click(cx, "tools-taskboard".into());
    runtime.block_on(core.in_order(async {})).unwrap();
    assert!(!runtime.block_on(core.tool_groups()).taskboard);
    shell.update(cx, |shell, cx| shell.toggle_settings(cx));

    // A new conversation: its agent is given the tool.
    let first = view.clone();
    shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(agent), cx));
    until(cx, &shell, "the second conversation", |shell, cx| {
        shell.front_conversation().is_some_and(|front| front != first && front.read(cx).is_connected())
    });
    let working = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    {
        let working = working.clone();
        until(cx, &shell, "the session to say it takes notes", move |_, cx| working.read(cx).takes_notes());
    }
    working.update(cx, |view, cx| view.submit("干活，听反馈".into(), cx));
    {
        let working = working.clone();
        until(cx, &shell, "the agent to be at work", move |_, cx| {
            working.read(cx).transcript().iter().any(|item| matches!(item, Item::Assistant { markdown } if markdown.contains("在干活")))
        });
    }
    let offered = answers(cx, &working).into_iter().find(|said| said.starts_with("工具：")).expect("the agent lists the tools");
    assert!(offered.contains("check_user_feedback"), "the agent was given {offered}");

    // Typed while it works and sent with Enter: a note for it, not a prompt.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("composer", cx);
        window.input("先看 README 再动手", cx);
        window.press("enter", cx);
    })
    .unwrap();
    {
        let working = working.clone();
        until(cx, &shell, "the note to be taken", move |_, cx| !working.read(cx).notes().is_empty());
    }
    assert_eq!(working.update(cx, |view, _| view.notes())[0].0, "先看 README 再动手");
    // The agent gets it at its next look, and says so.
    {
        let working = working.clone();
        until(cx, &shell, "the turn to end", move |_, cx| !working.read(cx).is_busy() && working.read(cx).is_connected());
    }
    // (With no tool call in between, all it said is one piece of text.)
    let said = answers(cx, &working).join("\n");
    let heard = said.split("收到反馈：").nth(1).unwrap_or_else(|| panic!("the agent says what it heard; it said {said}"));
    assert!(heard.contains("先看 README 再动手"), "the agent heard {heard}");
    // The core marks the note read once the tool's answer has gone out,
    // which can be a moment after the agent has ended the turn on it.
    {
        let working = working.clone();
        until(cx, &shell, "the note to show as read", move |_, cx| {
            working.read(cx).notes() == [("先看 README 再动手".to_string(), true)]
        });
    }
    assert_eq!(prompts(cx, &working), 1, "the note was not sent as a prompt");
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    // ---- work handed to another agent ---------------------------------------

    // Switched on at the settings page too; then a third conversation.
    shell.update(cx, |shell, cx| shell.show_settings(Section::Collaboration, cx));
    click(cx, "tools-delegation".into());
    runtime.block_on(core.in_order(async {})).unwrap();
    assert!(runtime.block_on(core.tool_groups()).delegation);
    shell.update(cx, |shell, cx| shell.toggle_settings(cx));
    let second = working.clone();
    shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(agent), cx));
    until(cx, &shell, "the third conversation", |shell, cx| {
        shell.front_conversation().is_some_and(|front| front != second && front != first && front.read(cx).is_connected())
    });
    let lead = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();

    // The agent hands a question to another agent (another of itself) and waits for it.
    lead.update(cx, |view, cx| view.submit("委托出去".into(), cx));
    {
        let lead = lead.clone();
        until(cx, &shell, "the work to be handed on", move |_, cx| !lead.read(cx).delegations().is_empty());
    }
    let child = lead.update(cx, |view, _| view.delegations()[0].0);
    {
        let lead = lead.clone();
        until(cx, &shell, "the other agent to finish", move |_, cx| lead.read(cx).delegations()[0].1.is_some());
    }
    // What it said at the end is on the card of the tool call that started it…
    let outcome = lead.update(cx, |view, _| view.delegations()[0].1.clone()).unwrap();
    assert_eq!(outcome.as_ref().map(|said| said.contains("model=fast")), Ok(true), "the other agent's answer; got {outcome:?}");
    // …and went back to the agent that asked.
    {
        let lead = lead.clone();
        until(cx, &shell, "the lead's turn to end", move |_, cx| !lead.read(cx).is_busy() && lead.read(cx).is_connected());
    }
    let said = answers(cx, &lead).join("\n");
    let report = said.split("子 agent 的结果：").nth(1).unwrap_or_else(|| panic!("the lead reports back; it said {said}"));
    assert!(report.contains("model=fast"), "the lead was told {report}");

    // The other agent's conversation is not in the list; it opens from the card.
    until(cx, &shell, "the conversations to be listed", |shell, _| shell.listed_conversations().len() == 3);
    assert!(!shell.update(cx, |shell, _| shell.listed_conversations()).contains(&child), "a handed-on conversation is not listed");
    let at = lead.update(cx, |view, _| view.transcript().iter().position(|item| matches!(item, Item::Tool { .. }))).expect("the tool call");
    click(cx, ("delegation-open", at).into());
    until(cx, &shell, "the other agent's conversation to open", |shell, _| shell.open_tabs().last() == Some(&Some(child)));
    {
        let lead = lead.clone();
        until(cx, &shell, "its view", move |shell, cx| {
            shell.front_conversation().is_some_and(|front| front != lead && !front.read(cx).transcript().is_empty())
        });
    }
    let opened = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    let transcript = opened.update(cx, |view, _| view.transcript());
    assert!(matches!(&transcript[0], Item::User { text, .. } if text.contains("which model?")), "{transcript:?}");
    assert!(transcript.iter().any(|item| matches!(item, Item::Assistant { markdown } if markdown.contains("model=fast"))), "{transcript:?}");
    drop(opened);
    drop(lead);
    drop(second);

    drop(working);
    drop(first);
    drop(tools);

    // The window closes: the agents go, and their companions with them.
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
