//! Joining a session that is already at work, in whole windows, against
//! the scripted agent.
//!
//! A conversation in the middle of a turn is opened in a second window on
//! the same core: the second joins the session the first opened, shows the
//! turn from its prompt on (once, not once from the record and once from
//! the session) and what comes after as it comes, and starts no agent of
//! its own. Its tab closes without a question and without ending the turn.
//! The turn can be stopped from the one that joined, and a prompt sent
//! from it is answered in the same session, for both to see.
//!
//! A view told that its window is going while the application stays lets
//! go of its session without closing it: the turn goes on with nobody on
//! it but whoever joined, in the same agent process.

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

/// A window on the core in `booted`, or on one of its own when there is none there yet.
fn open_shell(cx: &mut TestAppContext, sandbox: &Sandbox, runtime: &tokio::runtime::Runtime, booted: &Booted) -> (AnyWindowHandle, Entity<Shell>) {
    let launch = Launch { data_dir: sandbox.data.clone(), ..Default::default() };
    let (runtime, slot) = (runtime.handle().clone(), booted.clone());
    cx.update(|cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(800.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    })
}

/// The number of the last tick the scripted agent's slow turn has got to, in what a view shows.
fn last_tick(items: &[Item]) -> Option<u32> {
    items.iter().rev().find_map(|item| match item {
        Item::Assistant { markdown } => markdown.split_whitespace().rev().find_map(|word| word.parse().ok()),
        _ => None,
    })
}

fn asked(items: &[Item], prompt: &str) -> usize {
    items.iter().filter(|item| matches!(item, Item::User { text, .. } if text.as_ref() == prompt)).count()
}

#[gpui_kit::test]
fn a_conversation_at_work_is_joined_by_whoever_opens_it(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);

    let booted = Booted::default();
    let (_window, shell) = open_shell(cx, &sandbox, &runtime, &booted);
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

    // A turn that ends, so that the conversation has a row and a record.
    view.update(cx, |view, cx| view.submit("which model?".into(), cx));
    until(cx, &shell, "the first answer", |_, cx| !view.read(cx).is_busy() && view.read(cx).transcript().last() == Some(&said("model=fast")));
    until(cx, &shell, "the conversation's row", |_, cx| view.read(cx).conversation_id().is_some());
    let conversation = view.update(cx, |view, _| view.conversation_id()).unwrap();
    until(cx, &shell, "the tabs to be saved", |shell, _| shell.open_tabs() == [Some(conversation)] && shell.tabs_are_saved());
    assert!(!view.update(cx, |view, _| view.has_joined()), "the session is the view's own");

    // A turn that does not end by itself, well under way.
    view.update(cx, |view, cx| view.submit("slow".into(), cx));
    until(cx, &shell, "the slow turn", |_, cx| last_tick(&view.read(cx).transcript()).is_some_and(|tick| tick >= 3));

    // A second window on the same core. Its tab for the conversation comes
    // back with it, and joins the session that is at work.
    let (_second_window, second) = open_shell(cx, &sandbox, &runtime, &booted);
    until(cx, &second, "the second window's tab", |shell, cx| shell.front_conversation().is_some_and(|view| view.read(cx).conversation_id() == Some(conversation)));
    let other = second.update(cx, |shell, _| shell.front_conversation()).unwrap();
    until(cx, &second, "it to join", |_, cx| other.read(cx).has_joined() && other.read(cx).is_busy());
    assert_eq!(sandbox.agents_running(), 1, "no agent of its own");
    // The whole conversation, each thing once: the turn that ended from the
    // record, the one that is running from the session.
    let shown = other.update(cx, |view, _| view.transcript());
    assert_eq!((asked(&shown, "which model?"), asked(&shown, "slow")), (1, 1), "{shown:?}");
    assert_eq!(shown.iter().filter(|item| **item == said("model=fast")).count(), 1, "{shown:?}");
    let ticking: Vec<&Item> = shown.iter().filter(|item| matches!(item, Item::Assistant { markdown } if markdown.contains("tick 0 "))).collect();
    assert_eq!(ticking.len(), 1, "the running answer is there once: {shown:?}");
    // And what comes after, as it comes.
    let joined_at = last_tick(&shown).expect("ticks");
    until(cx, &second, "more of the turn", |_, cx| last_tick(&other.read(cx).transcript()).is_some_and(|tick| tick > joined_at + 3));

    // Its tab closes for the asking, and the turn goes on without it.
    second.update(cx, |shell, cx| {
        let front = shell.front_tab().unwrap();
        shell.close_tab(front, cx);
    });
    assert!(second.update(cx, |shell, _| shell.open_tabs().is_empty()), "closed at the first asking");
    drop(other);
    let before = view.update(cx, |view, _| last_tick(&view.transcript())).unwrap();
    until(cx, &shell, "the turn to go on", |_, cx| view.read(cx).is_busy() && last_tick(&view.read(cx).transcript()).is_some_and(|tick| tick > before + 3));
    assert!(runtime.block_on(core.running_connection(conversation)).is_some());

    // Joined again, the turn is stopped from there: it is over for both.
    second.update(cx, |shell, cx| shell.open_conversation(conversation, cx));
    until(cx, &second, "it to join again", |shell, cx| shell.front_conversation().is_some_and(|view| view.read(cx).has_joined() && view.read(cx).is_busy()));
    let other = second.update(cx, |shell, _| shell.front_conversation()).unwrap();
    other.update(cx, |view, cx| view.stop(cx));
    until(cx, &shell, "the turn to stop for both", |_, cx| !view.read(cx).is_busy() && !other.read(cx).is_busy());
    // A prompt from the one that joined is answered in the same session, and both see it.
    other.update(cx, |view, cx| view.submit("which model?".into(), cx));
    until(cx, &shell, "the answer in both", |_, cx| {
        let done = |view: &codeg_native::conversation::ConversationView| !view.is_busy() && view.transcript().last() == Some(&said("model=fast"));
        done(view.read(cx)) && done(other.read(cx))
    });
    assert_eq!(sandbox.agents_running(), 1);

    // The first window goes while the application stays: its view lets go
    // of the session in the middle of a turn. The turn goes on, in the same
    // agent process, with the one that joined still on it.
    view.update(cx, |view, cx| view.submit("slow".into(), cx));
    until(cx, &shell, "the second slow turn", |_, cx| last_tick(&view.read(cx).transcript()).is_some_and(|tick| tick >= 3));
    until(cx, &second, "the same turn where it was joined", |_, cx| other.read(cx).is_busy());
    view.update(cx, |view, _| view.leave_running());
    assert!(view.update(cx, |view, _| view.has_joined() && !view.ends_a_turn_with_it()), "it no longer ends with the view");
    shell.update(cx, |shell, cx| {
        let front = shell.front_tab().unwrap();
        shell.close_tab(front, cx);
    });
    assert!(shell.update(cx, |shell, _| shell.open_tabs().is_empty()));
    drop(view);
    cx.run_until_parked();
    let before = other.update(cx, |view, _| last_tick(&view.transcript())).unwrap();
    until(cx, &second, "the turn to go on without its first view", |_, cx| last_tick(&other.read(cx).transcript()).is_some_and(|tick| tick > before + 3));
    assert_eq!(sandbox.agents_running(), 1, "the same agent, still at work");
    other.update(cx, |view, cx| view.stop(cx));
    until(cx, &second, "the end", |_, cx| !other.read(cx).is_busy());

    drop(other);
    runtime.block_on(async { tokio::time::timeout(Duration::from_secs(3), core.shut_down()).await }).ok();
    runtime.shutdown_timeout(Duration::from_secs(2));
}
