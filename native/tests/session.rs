//! One whole conversation, from "connect" to "the agent process is gone",
//! through the same calls the window makes, against a scripted agent
//! (`fake_agent.py`): no model, no network, no tokens.
//!
//! This file holds a single test on purpose. It points the core at a
//! directory of its own through the environment, which is only sound while
//! nothing else in the process is reading it.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use codeg_lib::acp::types::ConnectionStatus;
use codeg_lib::db::service::folder_service;
use codeg_native::conversation::{items_from_turns, Item};
use codeg_native::core::{Attached, ConnectError, Core, Selector};
use codeg_lib::acp::types::PromptInputBlock;
use codeg_native::live::{selected_name, Live};
use codeg_native::picture;
use codeg_native::tool::ToolInput;
use common::{register_fake_agent, register_missing_agent, said, Sandbox, PIXEL};

/// A session as the window holds it: the reducer, fed from the stream.
struct Session {
    live: Live,
    attached: Attached,
    seen: Vec<String>,
}

impl Session {
    /// Wait until the session takes a prompt. The core announces the end of
    /// a turn a moment before it is ready for the next one, and refuses a
    /// prompt sent in between; the window holds one back the same way.
    async fn ready(&mut self) {
        self.until("the session to be ready", |live| !live.turn_active && live.status == Some(ConnectionStatus::Connected))
            .await;
    }

    /// Fold events in until `done` holds, failing with what was seen if it
    /// does not within ten seconds.
    async fn until(&mut self, what: &str, done: impl Fn(&Live) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&self.live) {
            let left = deadline.saturating_duration_since(Instant::now());
            match tokio::time::timeout(left, self.attached.events.recv()).await {
                Ok(Ok(envelope)) => {
                    let name = serde_json::to_value(&envelope.payload)
                        .ok()
                        .and_then(|value| value.get("type").and_then(|kind| kind.as_str()).map(str::to_string))
                        .unwrap_or_default();
                    self.seen.push(name);
                    self.live.apply(&envelope.payload);
                }
                Ok(Err(error)) => panic!("waiting for {what}: the event stream ended: {error}; saw {:?}", self.seen),
                Err(_) => panic!(
                    "waiting for {what}: nothing for ten seconds; saw {:?}; items {:?}; error {:?}",
                    self.seen, self.live.items, self.live.error
                ),
            }
        }
    }
}

#[test]
fn a_conversation_with_a_scripted_agent_runs_from_connect_to_disconnect() {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let core: Arc<Core> = Core::boot(sandbox.data.clone()).await.expect("the core boots");
        let agent = register_fake_agent(&core).await;
        let folder = folder_service::add_folder(&core.state.db.conn, &sandbox.workspace()).await.unwrap().id;

        // An agent that is not installed is reported as such, not started.
        let missing = register_missing_agent(&core).await;
        match core.connect(missing, Some(sandbox.workspace()), None).await {
            Err(ConnectError::NotInstalled(_)) => {}
            other => panic!("an agent with nothing installed must be reported as not installed, got {other:?}"),
        }

        let connection = core.connect(agent, Some(sandbox.workspace()), None).await.expect("the fake agent starts");
        let attached = core.attach(&connection).await.expect("the connection exists");
        let mut session = Session { live: Live::from_snapshot(&attached.snapshot), attached, seen: Vec::new() };
        session.until("the handshake", |live| live.status == Some(ConnectionStatus::Connected)).await;
        assert_eq!(sandbox.agents_running(), 1, "one agent process");

        // The agent offers a model selector. Setting it takes effect in the
        // session, and is remembered for the agent.
        let model = |live: &Live| live.config_options.iter().find(|option| option.id == "model").map(selected_name);
        session.until("the selectors", |live| model(live).is_some()).await;
        assert_eq!(model(&session.live).as_deref(), Some("Fast"));
        core.select(&connection, agent, Selector::Config { id: "model".into(), value: "smart".into() }).await.unwrap();
        session.until("the model to change", |live| model(live).as_deref() == Some("Smart")).await;
        assert_eq!(core.selector_prefs(agent).await.config_values.get("model").map(String::as_str), Some("smart"));

        // Turn 1: text, a tool call that asks first, allowed.
        let conversation = core
            .prompt(&connection, "写个文件".into(), Some(folder), None)
            .await
            .expect("the prompt is accepted")
            .expect("the first prompt creates the conversation");
        session.until("the permission request", |live| live.permission.is_some()).await;
        assert!(session.live.turn_active);
        assert_eq!(
            session.live.items[..3],
            [
                Item::User { text: "写个文件".into(), images: vec![] },
                Item::Thinking { text: "先写个文件。".into() },
                Item::Assistant { markdown: "好的，我来写入 notes.txt。".into() },
            ]
        );
        let permission = session.live.permission.clone().unwrap();
        assert_eq!(permission.title, "Write notes.txt");
        assert_eq!(
            permission.options.iter().map(|option| option.option_id.as_str()).collect::<Vec<_>>(),
            ["allow", "reject"]
        );
        core.respond_permission(&connection, &permission.request_id, "allow").await.unwrap();
        // The core can announce the end of a turn before the last of the
        // turn's own events (it races the agent's answer against its
        // notifications), so "over" is not the moment to look: wait for what
        // the user ends up seeing.
        session.until("the end of turn 1", |live| !live.turn_active && live.items.last() == Some(&said("写好了。"))).await;
        assert!(session.live.permission.is_none());
        assert!(
            matches!(&session.live.items[3], Item::Tool { name, failed: false, done: true, .. } if name == "Write notes.txt"),
            "the tool call finished: {:?}",
            session.live.items[3]
        );
        assert_eq!(session.live.items.len(), 5);
        assert_eq!(session.live.conversation_id, Some(conversation));

        // Turn 2: the same, refused.
        let before = session.live.items.len();
        session.ready().await;
        core.prompt(&connection, "再写一次".into(), Some(folder), Some(conversation)).await.unwrap();
        session.until("the second permission request", |live| live.permission.is_some()).await;
        let permission = session.live.permission.clone().unwrap();
        core.respond_permission(&connection, &permission.request_id, "reject").await.unwrap();
        session.until("the end of turn 2", |live| !live.turn_active && live.items.last() == Some(&said("没有写入。"))).await;
        assert!(
            session.live.items[before..].iter().any(|item| matches!(item, Item::Tool { failed: true, done: true, .. })),
            "the refused tool call failed: {:?}",
            &session.live.items[before..]
        );

        // Turn 3: a long answer, stopped by the user.
        session.ready().await;
        core.prompt(&connection, "slow".into(), Some(folder), Some(conversation)).await.unwrap();
        session
            .until("streamed text", |live| {
                matches!(live.items.last(), Some(Item::Assistant { markdown }) if markdown.contains("tick 3 "))
            })
            .await;
        let stopped = Instant::now();
        core.cancel(&connection).await.unwrap();
        // Stopped, and ready for the next prompt.
        session
            .until("the stop", |live| !live.turn_active && live.status == Some(ConnectionStatus::Connected))
            .await;
        // Left alone, the agent would have streamed for ten seconds.
        assert!(stopped.elapsed() < Duration::from_secs(3), "stopping took {:?}", stopped.elapsed());

        // Turn 4: the agent fails the prompt; the session says so and lives on.
        session.ready().await;
        core.prompt(&connection, "fail".into(), Some(folder), Some(conversation)).await.unwrap();
        session.until("the failure", |live| live.error.is_some()).await;
        session.until("the end of turn 4", |live| !live.turn_active).await;

        // The conversation is in the sidebar, under the folder it ran in …
        let sidebar = core.sidebar().await.unwrap();
        let row = sidebar.conversations.iter().find(|row| row.id == conversation).expect("the conversation is listed");
        assert_eq!((row.folder_id, row.agent_type), (folder, agent));
        // … and reopening it shows what was said. For an agent the user
        // registered, the history is the core's own record of the session.
        // Only the start of each turn is checked: what the core receives
        // after it has announced a turn over (see above) reaches the screen
        // but not always that record.
        let stored = items_from_turns(&core.conversation_turns(conversation).await.expect("the history loads"));
        for prompt in ["写个文件", "再写一次", "slow", "fail"] {
            assert!(
                stored.iter().any(|item| matches!(item, Item::User { text, .. } if text.as_ref() == prompt)),
                "the stored history has the prompt {prompt:?}: {stored:?}"
            );
        }
        assert_eq!(stored[1..3], [Item::Thinking { text: "先写个文件。".into() }, said("好的，我来写入 notes.txt。")]);

        // Closing the session takes the agent process with it.
        core.disconnect(&connection).await;
        let deadline = Instant::now() + Duration::from_secs(5);
        while sandbox.agents_running() > 0 {
            assert!(Instant::now() < deadline, "the agent process outlived its session");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(core.attach(&connection).await.is_none(), "the connection is gone");

        // Later, the same conversation is picked up again. The agent replays
        // its history as it loads the session; the core keeps that to itself,
        // so nothing appears twice.
        let session_id = session.live.session_id.clone().expect("the agent named its session");
        let connection = core.connect(agent, Some(sandbox.workspace()), Some(session_id.clone())).await.expect("it resumes");
        let attached = core.attach(&connection).await.expect("the connection exists");
        let mut session = Session { live: Live::from_snapshot(&attached.snapshot), attached, seen: Vec::new() };
        session.until("the second handshake", |live| live.status == Some(ConnectionStatus::Connected)).await;
        // A new agent process starts on its own default; the remembered
        // choice is put back before the session is handed over.
        session.until("the remembered model", |live| model(live).as_deref() == Some("Smart")).await;
        let linked = core.prompt(&connection, "接着写".into(), Some(folder), Some(conversation)).await.unwrap();
        assert!(linked.is_none() || linked == Some(conversation), "no second row: {linked:?}");
        session.until("the permission request after resuming", |live| live.permission.is_some()).await;
        assert_eq!(session.live.items[0], Item::User { text: "接着写".into(), images: vec![] }, "no replayed history");
        assert_eq!(session.live.session_id.as_deref(), Some(session_id.as_str()), "the same session");
        let permission = session.live.permission.clone().unwrap();
        core.respond_permission(&connection, &permission.request_id, "allow").await.unwrap();
        session.until("the end of the resumed turn", |live| !live.turn_active && live.items.last() == Some(&said("写好了。"))).await;
        assert_eq!(core.sidebar().await.unwrap().conversations.len(), 1, "still one conversation");
        session.ready().await;
        core.prompt(&connection, "which model?".into(), Some(folder), Some(conversation)).await.unwrap();
        session.until("the agent to name its model", |live| live.items.last() == Some(&said("model=smart"))).await;

        // One tool of each kind: each card gets the part of the input its
        // kind is about, and the whole of the output.
        let before = session.live.items.len();
        session.ready().await;
        core.prompt(&connection, "run the tools".into(), Some(folder), Some(conversation)).await.unwrap();
        session.until("the tools", |live| !live.turn_active && live.items.last() == Some(&said("四个工具都跑完了。"))).await;
        let tools: Vec<(&ToolInput, Option<&str>)> = session.live.items[before..]
            .iter()
            .filter_map(|item| match item {
                Item::Tool { input: Some(input), output, done: true, failed: false, .. } => Some((input, output.as_deref())),
                _ => None,
            })
            .collect();
        let [(run, ran), (read, file), (search, found), (edit, _)] = tools.as_slice() else {
            panic!("four finished tool calls expected, got {:?}", &session.live.items[before..]);
        };
        assert_eq!(*run, &ToolInput::Command("cargo test --lib".into()));
        assert_eq!(ran.map(|output| output.lines().count()), Some(22));
        assert_eq!(*read, &ToolInput::Read { path: "/w/src/main.rs".into() });
        assert!(file.is_some_and(|text| text.starts_with("fn main()")));
        assert_eq!(*search, &ToolInput::Search { query: "TODO".into(), scope: Some("src".into()) });
        assert_eq!(found.map(|output| output.lines().count()), Some(2));
        assert!(matches!(edit, ToolInput::Edit { path, removed, added }
            if path.as_ref() == "/w/src/main.rs" && removed.contains("hi") && added.contains("你好")));

        // A prompt with an image: the agent gets it, and so does the transcript.
        session.ready().await;
        assert_eq!(session.live.accepts_images, Some(true));
        let pixel = picture::from_base64(PIXEL, "image/png").unwrap();
        let before = session.live.items.len();
        let blocks = vec![picture::to_block(&pixel), PromptInputBlock::Text { text: "看图".into() }];
        core.prompt_blocks(&connection, blocks, Some(folder), Some(conversation)).await.unwrap();
        session.until("the agent to see the image", |live| live.items.last() == Some(&said("收到 1 张图片（image/png）"))).await;
        assert!(
            matches!(&session.live.items[before], Item::User { text, images }
                if text.as_ref() == "看图" && images.len() == 1 && images[0].bytes == pixel.bytes),
            "the image is in the transcript: {:?}",
            session.live.items[before]
        );

        core.disconnect(&connection).await;
        let deadline = Instant::now() + Duration::from_secs(5);
        while sandbox.agents_running() > 0 {
            assert!(Instant::now() < deadline, "the resumed agent process outlived its session");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    runtime.shutdown_timeout(Duration::from_secs(2));
}
