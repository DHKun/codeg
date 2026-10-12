//! A conversation driven through the window itself: the composer is clicked
//! and typed into, the buttons are pressed, and what the scripted agent
//! (`fake_agent.py`) answers has to end up on screen.
//!
//! The window is headless (gpui's test platform), but the clicks and text go
//! through the same hit testing and input handling as real ones.

mod common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_native::conversation::{ConversationView, Item, Subject};
use codeg_native::core::{Core, Selector};
use codeg_native::i18n::{Catalog, Locale};
use codeg_native::picture;
use common::{register_fake_agent, said, Sandbox, PIXEL};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext, WindowBounds, WindowOptions};

/// Let the view and the core (which runs on real threads, in real time)
/// both make progress until `done` holds.
fn until(cx: &mut TestAppContext, view: &Entity<ConversationView>, what: &str, done: impl Fn(&ConversationView) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        cx.executor().advance_clock(Duration::from_millis(40));
        cx.run_until_parked();
        if view.update(cx, |view, _| done(view)) {
            return;
        }
        let transcript = view.update(cx, |view, _| view.transcript());
        assert!(Instant::now() < deadline, "waiting for {what}: still not there after ten seconds; on screen: {transcript:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn drive(cx: &mut TestAppContext, window: AnyWindowHandle, act: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App)) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        act(window, cx);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn a_conversation_is_typed_sent_allowed_and_stopped_in_the_window(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let (core, agent, folder) = runtime.block_on(async {
        let core: Arc<Core> = Core::boot(sandbox.data.clone()).await.expect("the core boots");
        let agent = register_fake_agent(&core).await;
        let folder = folder_service::add_folder(&core.state.db.conn, &sandbox.workspace()).await.unwrap().id;
        (core, agent, folder)
    });
    // The view waits on the core's threads; the test executor must let it.
    cx.executor().allow_parking();

    let subject = Subject {
        conversation_id: None,
        folder_id: folder,
        working_dir: Some(sandbox.workspace()),
        agent,
        external_id: None,
        title: None,
        branch: None,
    };
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds { origin: Point::default(), size: size(px(1000.), px(760.)) };
        let core = core.clone();
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| {
                let catalog = Rc::new(Catalog::load(Locale::ZhCn));
                cx.new(|cx| ConversationView::new(core, subject, catalog, vec![agent], window, cx))
            },
        )
        .expect("open the test window")
    });

    // A new conversation opens its session at once, so the agent's
    // selectors are there before the first prompt.
    until(cx, &view, "the session", |view| view.is_connected() && !view.selectors().is_empty());
    assert_eq!(sandbox.agents_running(), 1);
    assert_eq!(view.update(cx, |view, _| view.selectors()), [("model".to_string(), "fast".to_string())]);
    // Its menu opens and closes; picking from it is what `choose` does.
    drive(cx, window, |window, cx| {
        window.click("selector-model", cx);
        window.render_frame(cx);
        window.press("escape", cx);
    });
    view.update(cx, |view, cx| view.choose(Selector::Config { id: "model".into(), value: "smart".into() }, cx));
    until(cx, &view, "the model to change", |view| view.selectors() == [("model".to_string(), "smart".to_string())]);

    // Type a prompt and press the send button.
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.input("写个文件", cx);
        window.click("send-button", cx);
    });
    until(cx, &view, "the permission request", |view| !view.permission_options().is_empty());
    assert_eq!(view.update(cx, |view, _| view.permission_options()), ["allow", "reject"]);
    assert_eq!(sandbox.agents_running(), 1);
    // The composer was emptied, and the conversation has its row.
    let (id, transcript) = view.update(cx, |view, _| (view.conversation_id(), view.transcript()));
    assert!(id.is_some());
    assert_eq!(transcript[0], Item::User { text: "写个文件".into(), images: vec![] });

    // Allow the tool call.
    drive(cx, window, |window, cx| window.click("permission-allow", cx));
    until(cx, &view, "the end of the first turn", |view| !view.is_busy() && view.transcript().last() == Some(&said("写好了。")));
    let transcript = view.update(cx, |view, _| view.transcript());
    assert!(
        matches!(&transcript[3], Item::Tool { name, failed: false, done: true, .. } if name == "Write notes.txt"),
        "the tool call finished: {:?}",
        transcript[3]
    );
    assert!(view.update(cx, |view, _| view.permission_options().is_empty()));

    // The thinking is one line until it is clicked, and so is a tool card's
    // output beyond its first lines; clicking again closes them.
    assert!(matches!(transcript[1], Item::Thinking { .. }));
    drive(cx, window, |window, cx| {
        window.click(("thinking", 1usize), cx);
        window.click(("tool", 3usize), cx);
    });
    assert_eq!(view.update(cx, |view, _| (view.is_opened(1), view.is_opened(3))), (true, true));
    drive(cx, window, |window, cx| window.click(("thinking", 1usize), cx));
    assert_eq!(view.update(cx, |view, _| (view.is_opened(1), view.is_opened(3))), (false, true));

    // The next prompt goes out on Enter; Shift+Enter is a line break.
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.input("slow", cx);
        window.press("shift-enter", cx);
        window.input("please", cx);
        window.press("enter", cx);
    });
    until(cx, &view, "streamed text", |view| {
        matches!(view.transcript().last(), Some(Item::Assistant { markdown }) if markdown.contains("tick 3 "))
    });
    assert_eq!(
        view.update(cx, |view, _| view.transcript()[5].clone()),
        Item::User { text: "slow\nplease".into(), images: vec![] }
    );
    // While it runs, the send button is the stop button.
    let stopped = Instant::now();
    drive(cx, window, |window, cx| {
        assert!(window.try_find("send-button").is_none());
        window.click("stop-button", cx);
    });
    until(cx, &view, "the stop", |view| !view.is_busy());
    assert!(stopped.elapsed() < Duration::from_secs(3), "stopping took {:?}", stopped.elapsed());
    drive(cx, window, |window, _| assert!(window.try_find("send-button").is_some()));

    // The agent answers with the model that was picked.
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.input("which model?", cx);
        window.press("enter", cx);
    });
    until(cx, &view, "the agent to name its model", |view| view.transcript().last() == Some(&said("model=smart")));
    until(cx, &view, "that short turn to be over", |view| !view.is_busy());

    // An image on the clipboard is attached by pasting into the composer,
    // can be taken off again, and goes out with the next prompt.
    let pixel = picture::from_base64(PIXEL, "image/png").unwrap();
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&pixel));
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.press("ctrl-v", cx);
    });
    assert_eq!(view.update(cx, |view, _| view.attachment_count()), 1);
    drive(cx, window, |window, cx| window.click("attachment-remove-0", cx));
    assert_eq!(view.update(cx, |view, _| view.attachment_count()), 0);
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.press("ctrl-v", cx);
        window.input("看图", cx);
        window.press("enter", cx);
    });
    until(cx, &view, "the agent to see the image", |view| {
        view.transcript().last() == Some(&said("收到 1 张图片（image/png）"))
    });
    let transcript = view.update(cx, |view, _| view.transcript());
    assert!(
        matches!(&transcript[transcript.len() - 2], Item::User { text, images }
            if text.as_ref() == "看图" && images.len() == 1),
        "the image is in the transcript: {:?}",
        transcript[transcript.len() - 2]
    );
    assert_eq!(view.update(cx, |view, _| view.attachment_count()), 0, "sent, so no longer waiting");
    until(cx, &view, "the image turn to be over", |view| !view.is_busy());

    // The agent's own commands are offered on a slash, and one is taken
    // with Enter like a file is; what it takes is typed after it.
    until(cx, &view, "the agent's commands", |view| view.commands() == ["compact", "review"]);
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.input("/re", cx);
    });
    assert_eq!(view.update(cx, |view, _| view.mention_choices()), Some((vec!["review".to_string()], 0)));
    let sent_before = view.update(cx, |view, _| view.transcript().len());
    drive(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(view.update(cx, |view, _| view.transcript().len()), sent_before, "Enter took the command; nothing was sent");
    assert_eq!(view.update(cx, |view, _| view.mention_choices()), None);
    drive(cx, window, |window, cx| {
        window.input("src 目录", cx);
        window.press("enter", cx);
    });
    until(cx, &view, "the agent to run the command", |view| view.transcript().last() == Some(&said("命令：review；后面是：src 目录")));
    until(cx, &view, "the command's turn to be over", |view| !view.is_busy());

    // An agent that keeps a plan: its steps and how far it is, and how
    // full its context is, as it says.
    use codeg_native::live::StepState;
    assert!(view.update(cx, |view, _| view.plan().is_empty() && view.context_used().is_none()));
    view.update(cx, |view, cx| view.submit("按计划慢慢来".into(), cx));
    until(cx, &view, "the second step to be under way", |view| {
        view.plan().iter().map(|(_, state)| *state).collect::<Vec<_>>() == [StepState::Done, StepState::Running, StepState::Waiting]
    });
    assert_eq!(view.update(cx, |view, _| view.context_used()), Some(30));
    drive(cx, window, |window, cx| window.click("plan-header", cx));
    drive(cx, window, |_, _| {});
    until(cx, &view, "the plan to be done", |view| view.plan().iter().all(|(_, state)| *state == StepState::Done));
    assert_eq!(view.update(cx, |view, _| view.plan().len()), 3);
    until(cx, &view, "the planned turn to be over", |view| !view.is_busy());
    assert_eq!(view.update(cx, |view, _| view.context_used()), Some(50));

    // Files of the folder go along as links to them. Typing `@` and the
    // start of a name offers the folder's files; Enter takes the one chosen
    // instead of sending.
    std::fs::create_dir_all(sandbox.workspace.join("src")).unwrap();
    std::fs::create_dir_all(sandbox.workspace.join("docs")).unwrap();
    std::fs::write(sandbox.workspace.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(sandbox.workspace.join("src/remain.rs"), "// 剩下的\n").unwrap();
    std::fs::write(sandbox.workspace.join("docs/笔记 (1).md"), "# 笔记\n").unwrap();
    let sent_before = view.update(cx, |view, _| view.transcript().len());
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.input("看 @ma", cx);
    });
    until(cx, &view, "the folder's files to be offered", |view| view.mention_choices().is_some_and(|(choices, _)| !choices.is_empty()));
    assert_eq!(
        view.update(cx, |view, _| view.mention_choices()),
        Some((vec!["src/main.rs".to_string(), "src/remain.rs".to_string()], 0)),
        "a name that begins with it before one that has it inside"
    );
    // The arrows move through them and come round.
    drive(cx, window, |window, cx| window.press("down", cx));
    assert_eq!(view.update(cx, |view, _| view.mention_choices().map(|(_, chosen)| chosen)), Some(1));
    drive(cx, window, |window, cx| window.press("down", cx));
    assert_eq!(view.update(cx, |view, _| view.mention_choices().map(|(_, chosen)| chosen)), Some(0));
    drive(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(view.update(cx, |view, _| view.attached_files()), ["main.rs"]);
    assert_eq!(view.update(cx, |view, _| view.mention_choices()), None, "taken, so no longer offered");
    assert_eq!(view.update(cx, |view, _| view.transcript().len()), sent_before, "Enter took the file; nothing was sent");

    // One with a name that needs care is dropped in; the same file twice is one file.
    let odd = sandbox.workspace.join("docs/笔记 (1).md");
    view.update(cx, |view, cx| view.attach_files(vec![odd.clone(), odd.clone(), sandbox.workspace.join("no-such-file")], cx));
    until(cx, &view, "the dropped file", |view| view.attached_files().len() == 2);
    assert_eq!(view.update(cx, |view, _| view.attached_files()), ["main.rs", "笔记 (1).md"]);
    drive(cx, window, |window, cx| {
        window.input("和笔记", cx);
        window.press("enter", cx);
    });
    until(cx, &view, "the agent to get the files", |view| {
        view.transcript().last() == Some(&said("收到 2 个文件：main.rs、笔记 (1).md（2 个读得到）"))
    });
    // The message shows what was typed, with the path the `@` became, and the files beside it.
    let transcript = view.update(cx, |view, _| view.transcript());
    let Item::User { text, .. } = &transcript[transcript.len() - 2] else { panic!("the prompt: {transcript:?}") };
    let (typed, files) = codeg_native::attach::split_references(text);
    assert_eq!(typed, "看 @src/main.rs 和笔记");
    assert_eq!(files.iter().map(|file| file.name.as_str()).collect::<Vec<_>>(), ["main.rs", "笔记 (1).md"]);
    assert_eq!(codeg_native::attach::path_of(&files[1].uri), Some(odd));
    assert!(view.update(cx, |view, _| view.attached_files()).is_empty(), "sent, so no longer waiting");
    drive(cx, window, |_, _| {});
    until(cx, &view, "the files turn to be over", |view| !view.is_busy());

    // What the user said are the places the transcript can be jumped to,
    // from one to the next or straight to any.
    let places = view.update(cx, |view, _| view.prompts());
    assert!(places.len() >= 5, "{places:?}");
    assert_eq!(places[0].1.as_ref(), "写个文件");
    assert!(places.windows(2).all(|pair| pair[0].0 < pair[1].0));
    view.update(cx, |view, cx| view.jump_to(places[2].0, cx));
    drive(cx, window, |_, _| {});
    assert_eq!(view.update(cx, |view, _| view.top_item()), places[2].0);
    assert_eq!(view.update(cx, |view, cx| view.jump(-1, cx)), Some(places[1].0));
    drive(cx, window, |_, _| {});
    assert_eq!(view.update(cx, |view, _| view.top_item()), places[1].0);
    assert_eq!(view.update(cx, |view, cx| view.jump(1, cx)), Some(places[2].0));
    view.update(cx, |view, cx| view.jump_to(places[0].0, cx));
    assert_eq!(view.update(cx, |view, cx| view.jump(-1, cx)), None, "nothing was said before the first");

    // A long message is shown cut until it is asked for in full; and the
    // time its turn took is kept.
    let long = (1..=30).map(|line| format!("第 {line} 行，问 model")).collect::<Vec<_>>().join("\n");
    view.update(cx, |view, cx| view.submit(long, cx));
    until(cx, &view, "the long message's turn", |view| !view.is_busy() && view.prompts().len() == places.len() + 1);
    assert!(view.update(cx, |view, _| view.last_turn_took()).is_some());
    let (at, line) = view.update(cx, |view, _| view.prompts().last().cloned()).unwrap();
    assert_eq!(line.as_ref(), "第 1 行，问 model", "named by its first line");
    assert!(!view.update(cx, |view, _| view.is_opened(at)));
    drive(cx, window, |window, cx| window.click(("message-more", at), cx));
    assert!(view.update(cx, |view, _| view.is_opened(at)));
    drive(cx, window, |window, cx| window.click(("message-more", at), cx));
    assert!(!view.update(cx, |view, _| view.is_opened(at)));

    // What is selected in the transcript can be put in the composer as a
    // quote, after what is already typed there. (The headless window has
    // no fonts, so no drag selects text in it: the selection is told to
    // the view as drawing would tell it.)
    assert_eq!(view.update(cx, |view, _| view.selected_text()), None);
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.input("先看这个", cx);
    });
    view.update(cx, |view, cx| view.note_selection("\n选中的第一行  \n\n第二行\n".into(), cx));
    drive(cx, window, |window, cx| window.click("selection-quote", cx));
    assert_eq!(view.update(cx, |view, cx| view.draft(cx)), "先看这个\n\n> 选中的第一行\n>\n> 第二行\n\n");
    assert_eq!(view.update(cx, |view, _| view.selected_text()), None, "used, so no longer offered");
    // Typed after it and sent, it goes out as one message.
    let before = view.update(cx, |view, _| view.transcript().len());
    drive(cx, window, |window, cx| {
        window.input("which model?", cx);
        window.press("enter", cx);
    });
    until(cx, &view, "the quoting turn", |view| !view.is_busy() && view.transcript().len() == before + 2);
    let transcript = view.update(cx, |view, _| view.transcript());
    assert!(
        matches!(&transcript[transcript.len() - 2], Item::User { text, .. } if text.as_ref() == "先看这个\n\n> 选中的第一行\n>\n> 第二行\n\nwhich model?"),
        "{:?}",
        transcript[transcript.len() - 2]
    );
    // A press in the transcript puts the offer away.
    view.update(cx, |view, cx| view.note_selection("别的".into(), cx));
    let answer = transcript.len() - 1;
    drive(cx, window, |window, cx| window.click(("answer", answer), cx));
    assert_eq!(view.update(cx, |view, _| view.selected_text()), None);

    // Sent while a turn runs, a prompt waits behind it and goes out when
    // the turn ends; one taken out of the line never goes.
    view.update(cx, |view, cx| view.submit("写个文件".into(), cx));
    until(cx, &view, "the permission request", |view| !view.permission_options().is_empty());
    let before = view.update(cx, |view, _| view.transcript().len());
    assert!(view.update(cx, |view, cx| view.submit("which model?".into(), cx)));
    assert!(view.update(cx, |view, cx| view.submit("这句不发了".into(), cx)));
    assert_eq!(view.update(cx, |view, _| view.waiting_prompts()), ["which model?", "这句不发了"]);
    assert_eq!(view.update(cx, |view, _| view.transcript().len()), before, "nothing went out");
    drive(cx, window, |window, cx| window.click(("later-remove", 1usize), cx));
    assert_eq!(view.update(cx, |view, _| view.waiting_prompts()), ["which model?"]);
    drive(cx, window, |window, cx| window.click("permission-allow", cx));
    until(cx, &view, "the waiting prompt's answer", |view| !view.is_busy() && view.transcript().last() == Some(&said("model=smart")));
    let transcript = view.update(cx, |view, _| view.transcript());
    assert!(matches!(&transcript[transcript.len() - 2], Item::User { text, .. } if text.as_ref() == "which model?"), "{transcript:?}");
    assert!(transcript.iter().all(|item| !matches!(item, Item::User { text, .. } if text.as_ref() == "这句不发了")));
    assert!(view.update(cx, |view, _| view.waiting_prompts()).is_empty());

    // Stopping the turn gives what waited behind it back to the composer.
    let before = view.update(cx, |view, _| view.transcript().len());
    view.update(cx, |view, cx| view.submit("slow".into(), cx));
    until(cx, &view, "the slow turn", |view| view.transcript().len() >= before + 2);
    view.update(cx, |view, cx| {
        view.submit("第一句".into(), cx);
        view.submit("第二句".into(), cx);
    });
    drive(cx, window, |window, cx| window.click("stop-button", cx));
    until(cx, &view, "the stop", |view| !view.is_busy());
    drive(cx, window, |_, _| {});
    assert_eq!(view.update(cx, |view, cx| view.draft(cx)), "第一句\n\n第二句");
    assert!(view.update(cx, |view, _| view.waiting_prompts()).is_empty());
    drive(cx, window, |window, cx| {
        window.click("composer", cx);
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
    });

    // A tool that comes back with a picture: the picture is with its card.
    view.update(cx, |view, cx| view.submit("画图".into(), cx));
    until(cx, &view, "the picture", |view| !view.is_busy() && view.transcript().last() == Some(&said("画好了。")));
    let transcript = view.update(cx, |view, _| view.transcript());
    assert!(
        matches!(&transcript[transcript.len() - 2], Item::Tool { name, images, done: true, failed: false, .. } if name == "Image generation" && images.len() == 1),
        "{:?}",
        transcript[transcript.len() - 2]
    );
    drive(cx, window, |_, _| {});

    // The agent making room in the conversation: what it reports as a tool
    // call marked in its `_meta` comes through the core with the mark and
    // the counts, and is a line across the conversation, not a card.
    view.update(cx, |view, cx| view.submit("压缩一下".into(), cx));
    until(cx, &view, "the compaction", |view| !view.is_busy() && view.transcript().last() == Some(&said("腾出地方了。")));
    let transcript = view.update(cx, |view, _| view.transcript());
    let Item::Compaction { read, summary, failed, done } = &transcript[transcript.len() - 2] else {
        panic!("a compaction's line expected, got {:?}", transcript[transcript.len() - 2]);
    };
    assert_eq!((read.shrank(), read.took().as_deref(), read.trigger()), (Some((152_340, 31_200)), Some("3.2s"), Some(codeg_native::compaction::Trigger::Manual)));
    assert_eq!((summary.is_none(), *failed, *done), (true, false, true));
    drive(cx, window, |_, _| {});

    // Work left running behind a turn is listed over the transcript, and
    // outlives the turn. One stops when asked to; one will not be stopped,
    // and that is said. Word of a task never announced makes no row.
    assert!(view.update(cx, |view, _| view.background_tasks()).is_empty());
    view.update(cx, |view, cx| view.submit("放到后台跑".into(), cx));
    until(cx, &view, "the background turn to be over", |view| !view.is_busy() && view.transcript().last() == Some(&said("放到后台了。")));
    let running = |pairs: &[(&str, &str)]| pairs.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect::<Vec<_>>();
    assert_eq!(view.update(cx, |view, _| view.background_tasks()), running(&[("exec-1", "sleep 400"), ("wf-1", "nightly")]));
    drive(cx, window, |window, cx| window.click(("task-stop", 0usize), cx));
    until(cx, &view, "the shell to stop", |view| view.background_tasks() == running(&[("wf-1", "nightly")]));
    assert_eq!(view.update(cx, |view, _| view.side_notice()), None, "it stopped: nothing to say");
    drive(cx, window, |window, cx| window.click(("task-stop", 0usize), cx));
    until(cx, &view, "word that it will not stop", |view| view.side_notice().as_deref() == Some("无法停止该任务，它可能已经结束。"));
    assert_eq!(view.update(cx, |view, _| view.background_tasks()), running(&[("wf-1", "nightly")]));

    // Closing the window closes the session, and with it the agent.
    drop(view);
    cx.update_window(window, |_, window, _| window.remove_window()).expect("close the window");
    let deadline = Instant::now() + Duration::from_secs(5);
    while sandbox.agents_running() > 0 {
        cx.run_until_parked();
        assert!(Instant::now() < deadline, "the agent process outlived the window");
        std::thread::sleep(Duration::from_millis(50));
    }
    runtime.shutdown_timeout(Duration::from_secs(2));
}
