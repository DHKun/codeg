//! Chat channels, in a whole window, against stand-ins of the test's own:
//! an iLink (what WeChat's bots are spoken to through) with one user who
//! writes to the bot, and an address that keeps what is posted to it.
//!
//! A Telegram channel is made from the form, which says what is missing,
//! and its token is kept by the core in this run's own store; it is
//! changed (its token kept when none is typed, a time of day that is not
//! one refused), switched off and on, and removed with its token, once
//! that was asked about. A run that has not said its channels may reach
//! out connects none and tries none: nothing is asked of Telegram. What
//! holds for all the channels is set from its parts of the page: a prefix
//! that is not one is refused, the event that carries what the user wrote
//! is told of only when it is asked for, webhooks are added, refused when
//! they are not addresses or are there already, switched and removed, and
//! the language is chosen.
//!
//! Then, with the channels let out: a WeChat channel spoken to at the
//! stand-in is connected with its token; what its user writes is taken as
//! a command and answered there, in the language and with the prefix that
//! were chosen; the channel's log shows both; it is tried; a turn of a
//! conversation that ends is told to it and posted to the webhook, while
//! what was written in that turn is not; it is disconnected. A WeChat
//! channel with no token offers to be signed in to by a code, which this
//! run does not ask WeChat for.

mod common;

use std::collections::VecDeque;
use std::io::{Read as _, Write as _};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_native::channels::{Draft, Form, Kind, Place, Scan, Status, Tab};
use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Section, Shell};
use common::{register_fake_agent, Sandbox};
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

fn open_shell(cx: &mut TestAppContext, sandbox: &Sandbox, runtime: &tokio::runtime::Runtime, booted: &Booted) -> (AnyWindowHandle, Entity<Shell>) {
    let launch = Launch { data_dir: sandbox.data.clone(), ..Default::default() };
    let (runtime, slot) = (runtime.handle().clone(), booted.clone());
    cx.update(|cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1400.), px(1000.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    })
}

/// What the stand-ins were asked and told.
#[derive(Default)]
struct Kept {
    /// What the user writes to the bot next, handed out by the next poll.
    inbox: VecDeque<String>,
    /// The token each request to the iLink came with.
    tokens: Vec<String>,
    /// How many times the iLink was polled for what was written.
    polls: usize,
    /// What the bot sent: to whom, with which context, and the text.
    sent: Vec<(String, String, String)>,
    /// What was posted to the webhook.
    posted: Vec<serde_json::Value>,
}

/// The iLink and the webhook, on one address. Each request on a connection
/// of its own, answered and closed.
fn stand_in(kept: Arc<Mutex<Kept>>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let kept = kept.clone();
            std::thread::spawn(move || answer(stream, &kept));
        }
    });
    address
}

fn answer(mut stream: std::net::TcpStream, kept: &Mutex<Kept>) {
    let mut request = Vec::new();
    let mut piece = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        match stream.read(&mut piece) {
            Ok(read) if read > 0 => request.extend_from_slice(&piece[..read]),
            _ => break request.len(),
        }
    };
    let head = String::from_utf8_lossy(&request[..head_end.min(request.len())]).to_string();
    let length: usize = head.lines().find_map(|line| line.to_lowercase().strip_prefix("content-length:").and_then(|length| length.trim().parse().ok())).unwrap_or(0);
    while request.len() < head_end + length {
        match stream.read(&mut piece) {
            Ok(read) if read > 0 => request.extend_from_slice(&piece[..read]),
            _ => break,
        }
    }
    let body: serde_json::Value = serde_json::from_slice(&request[head_end.min(request.len())..]).unwrap_or(serde_json::Value::Null);
    let path = head.lines().next().unwrap_or_default().split_whitespace().nth(1).unwrap_or_default().to_string();
    let token = head.lines().find_map(|line| line.strip_prefix("authorization: Bearer ").or_else(|| line.strip_prefix("Authorization: Bearer "))).map(str::to_string);
    let reply = match path.as_str() {
        "/ilink/bot/getupdates" => {
            let first = body["get_updates_buf"].as_str().unwrap_or_default().is_empty();
            let written = {
                let mut kept = kept.lock().unwrap();
                kept.tokens.extend(token);
                kept.polls += 1;
                // Asked with no cursor: the connection being checked, or tried. Answered at once, with nothing written.
                if first { None } else { kept.inbox.pop_front() }
            };
            match written {
                Some(text) => serde_json::json!({
                    "ret": 0,
                    "get_updates_buf": "c2",
                    "msgs": [{ "message_type": 1, "from_user_id": "u1", "context_token": "ctx-1", "item_list": [{ "type": 1, "text_item": { "text": text } }] }],
                }),
                None => {
                    // A long poll that finds nothing: held a little, as the service holds it.
                    if !first {
                        std::thread::sleep(Duration::from_millis(250));
                    }
                    serde_json::json!({ "ret": 0, "get_updates_buf": "c1", "msgs": [] })
                }
            }
        }
        "/ilink/bot/sendmessage" => {
            let message = &body["msg"];
            let mut kept = kept.lock().unwrap();
            kept.tokens.extend(token);
            kept.sent.push((
                message["to_user_id"].as_str().unwrap_or_default().to_string(),
                message["context_token"].as_str().unwrap_or_default().to_string(),
                message["item_list"][0]["text_item"]["text"].as_str().unwrap_or_default().to_string(),
            ));
            serde_json::json!({ "ret": 0 })
        }
        "/hook" => {
            kept.lock().unwrap().posted.push(body);
            serde_json::json!({ "ok": true })
        }
        _ => serde_json::json!({ "ret": -1, "errmsg": "no such path" }),
    };
    let reply = reply.to_string();
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
}

#[gpui_kit::test]
fn chat_channels_are_made_set_and_connected(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);
    let kept = Arc::new(Mutex::new(Kept::default()));
    let address = stand_in(kept.clone());

    let booted = Booted::default();
    let (window, shell) = open_shell(cx, &sandbox, &runtime, &booted);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    let core: Arc<Core> = booted.lock().unwrap().clone().expect("the core is up");

    let press = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };
    let click = |cx: &mut TestAppContext, id: (&'static str, usize)| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };
    let type_into = |cx: &mut TestAppContext, id: &'static str, text: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
            window.press("ctrl-a", cx);
            match text.is_empty() {
                true => window.press("backspace", cx),
                false => window.input(text, cx),
            }
        })
        .unwrap();
    };

    shell.update(cx, |shell, cx| shell.show_settings(Section::Channels, cx));
    until(cx, &shell, "the channels part of the page", |shell, _| shell.channels_view().is_some());
    let view = shell.update(cx, |shell, _| shell.channels_view()).unwrap();
    until(cx, &shell, "the channels to be read", |_, cx| view.read(cx).is_settled());
    assert!(view.read_with(cx, |view, _| view.channels().is_empty()));
    let said = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| view.read(cx).is_settled() && view.read(cx).said().is_some());
        view.update(cx, |view, _| view.said()).unwrap()
    };
    let tokens = || std::fs::read_to_string(sandbox.data.join("tokens.json")).unwrap_or_default();

    // ---- a Telegram channel, from the form ------------------------------------

    press(cx, "channels-new");
    assert_eq!(view.read_with(cx, |view, _| view.form()), Some(Form::New(Kind::Telegram)));
    press(cx, "channel-save");
    assert_eq!(said(cx, "a name to be asked for"), (true, "请输入渠道名称。".to_string()));
    type_into(cx, "channel-name", "群机器人");
    press(cx, "channel-save");
    assert_eq!(said(cx, "a token to be asked for"), (true, "请输入 Token。".to_string()));
    type_into(cx, "channel-token", "123456:test-token");
    press(cx, "channel-save");
    assert_eq!(said(cx, "a chat to be asked for"), (true, "请输入 Chat ID。".to_string()));
    type_into(cx, "channel-chat", "-100123");
    press(cx, "channel-save");
    assert_eq!(said(cx, "the channel to be made"), (false, "渠道已创建。".to_string()));
    let telegram = view.read_with(cx, |view, _| view.channels().to_vec());
    assert_eq!(telegram.len(), 1);
    let id = telegram[0].id;
    assert_eq!((telegram[0].name.as_str(), &telegram[0].place, telegram[0].enabled, telegram[0].has_token), ("群机器人", &Place::Telegram { chat: "-100123".into(), topics: false }, true, true));
    assert_eq!((telegram[0].status, telegram[0].daily.as_deref()), (Status::Disconnected, None));
    assert!(view.read_with(cx, |view, _| view.form().is_none()));
    // The token is in this run's own store, under the channel's id; nowhere is it said.
    assert!(tokens().contains(&format!("chat-channel:{id}")) && tokens().contains("123456:test-token"));

    // Changed: the token stays when none is typed; a time that is not one is refused.
    click(cx, ("channel-edit", 0));
    assert_eq!(view.read_with(cx, |view, _| view.form()), Some(Form::Edit(id)));
    press(cx, "channel-topics");
    press(cx, "channel-daily");
    type_into(cx, "channel-time", "25:00");
    press(cx, "channel-save");
    assert_eq!(said(cx, "the time to be refused"), (true, "推送时间要写成 HH:MM，例如 18:00。".to_string()));
    type_into(cx, "channel-time", "08:30");
    type_into(cx, "channel-name", "群机器人二号");
    press(cx, "channel-save");
    assert_eq!(said(cx, "the channel to be changed"), (false, "渠道已更新。".to_string()));
    let changed = view.read_with(cx, |view, _| view.channels()[0].clone());
    assert_eq!((changed.name.as_str(), &changed.place, changed.daily.as_deref(), changed.has_token), ("群机器人二号", &Place::Telegram { chat: "-100123".into(), topics: true }, Some("08:30"), true));
    assert!(tokens().contains("123456:test-token"));

    // Switched off: it is not connected. Switched on again.
    click(cx, ("channel-enabled", 0));
    assert_eq!(said(cx, "the channel to be switched off"), (false, "渠道已停用。".to_string()));
    assert!(!view.read_with(cx, |view, _| view.channels()[0].enabled));
    view.update(cx, |view, cx| view.connect(id, cx));
    assert_eq!(view.read_with(cx, |view, _| (view.is_settled(), view.said())), (true, Some((false, "渠道已停用。".to_string()))), "a channel switched off is not connected");
    click(cx, ("channel-enabled", 0));
    assert_eq!(said(cx, "the channel to be switched on"), (false, "渠道已启用。".to_string()));

    // This run has not let its channels out: nothing is asked of Telegram.
    click(cx, ("channel-connect", 0));
    assert_eq!(said(cx, "the connection to be refused"), (true, "连接失败: this run does not reach the chat services".to_string()));
    click(cx, ("channel-test", 0));
    assert_eq!(said(cx, "the trial to be refused"), (true, "连接测试失败: this run does not reach the chat services".to_string()));

    // Removed, once asked about: with its token.
    click(cx, ("channel-remove", 0));
    assert_eq!(view.read_with(cx, |view, _| view.asks_to_remove()), Some(id));
    press(cx, "channel-remove-confirm");
    assert_eq!(said(cx, "the channel to be removed"), (false, "渠道已删除。".to_string()));
    assert!(view.read_with(cx, |view, _| view.channels().is_empty()));
    assert!(!tokens().contains(&format!("chat-channel:{id}")));

    // ---- what holds for all the channels ----------------------------------------

    let stored_filter = |core: &Core| runtime.block_on(codeg_lib::commands::chat_channel::get_chat_event_filter_core(&core.state.db)).unwrap();
    click(cx, ("channels-tab", 1));
    assert_eq!(view.read_with(cx, |view, _| view.tab()), Tab::Commands);
    type_into(cx, "channels-prefix", "ab");
    press(cx, "channels-prefix-save");
    assert_eq!(said(cx, "the prefix to be refused"), (true, "前缀必须是 1-3 个非字母数字字符。".to_string()));
    type_into(cx, "channels-prefix", "!");
    press(cx, "channels-prefix-save");
    assert_eq!(said(cx, "the prefix to be stored"), (false, "指令前缀已保存。".to_string()));
    assert_eq!(runtime.block_on(core.channel_settings()).unwrap().prefix, "!");

    click(cx, ("channels-tab", 2));
    let usual = ["turn_complete", "error", "permission_request", "question_request"];
    assert_eq!(view.read_with(cx, |view, _| view.settings().unwrap().events.clone()), usual);
    assert_eq!(stored_filter(&core), None);
    // What the user wrote, told only once asked for: stored as a list, which keeps it on.
    click(cx, ("channels-event", 0));
    assert_eq!(said(cx, "the event to be switched on"), (false, "事件过滤已更新。".to_string()));
    assert_eq!(stored_filter(&core).map(|on| on.len()), Some(5));
    click(cx, ("channels-event", 0));
    assert_eq!(said(cx, "the event to be switched off again"), (false, "事件过滤已更新。".to_string()));
    assert_eq!(stored_filter(&core), None);
    // One of the usual switched off is a list too.
    click(cx, ("channels-event", 2));
    said(cx, "an error no longer to be told of");
    assert_eq!(stored_filter(&core), Some(vec!["turn_complete".to_string(), "permission_request".into(), "question_request".into()]));
    click(cx, ("channels-event", 2));
    said(cx, "errors to be told of again");
    assert_eq!(stored_filter(&core), None);

    // Webhooks.
    let hook = format!("{address}/hook");
    press(cx, "channels-hook-new");
    type_into(cx, "channels-hook-address", "example.com/hook");
    press(cx, "channels-hook-save");
    assert_eq!(said(cx, "an address that is not one to be refused"), (true, "请输入有效的 http(s) 地址。".to_string()));
    type_into(cx, "channels-hook-address", &format!("{hook}-old"));
    press(cx, "channels-hook-save");
    assert_eq!(said(cx, "the webhook to be stored"), (false, "Webhook 已保存。".to_string()));
    assert!(view.read_with(cx, |view, _| view.hook_form().is_none()));
    press(cx, "channels-hook-new");
    type_into(cx, "channels-hook-address", &format!("{hook}-old"));
    press(cx, "channels-hook-save");
    assert_eq!(said(cx, "the same address to be refused"), (true, "该地址已配置。".to_string()));
    view.update(cx, |view, cx| view.cancel_hook(cx));
    click(cx, ("channels-hook-edit", 0));
    type_into(cx, "channels-hook-address", &hook);
    press(cx, "channels-hook-save");
    said(cx, "the webhook to be changed");
    click(cx, ("channels-hook-on", 0));
    said(cx, "the webhook to be switched off");
    let hooks = |core: &Core| runtime.block_on(core.channel_settings()).unwrap().webhooks.into_iter().map(|hook| (hook.address, hook.on)).collect::<Vec<_>>();
    assert_eq!(hooks(&core), [(hook.clone(), false)]);
    click(cx, ("channels-hook-on", 0));
    said(cx, "the webhook to be switched on");
    press(cx, "channels-hook-new");
    type_into(cx, "channels-hook-address", &format!("{address}/elsewhere"));
    press(cx, "channels-hook-save");
    said(cx, "a second webhook to be stored");
    click(cx, ("channels-hook-remove", 1));
    assert_eq!(view.read_with(cx, |view, _| view.asks_to_remove_hook()), Some(1));
    press(cx, "channels-hook-remove-confirm");
    said(cx, "the second webhook to be removed");
    assert_eq!(hooks(&core), [(hook.clone(), true)]);

    click(cx, ("channels-tab", 3));
    click(cx, ("channels-language", 1));
    assert_eq!(said(cx, "the language to be stored"), (false, "消息语言已保存。".to_string()));
    assert_eq!(runtime.block_on(core.channel_settings()).unwrap().language, "zh-cn");
    click(cx, ("channels-tab", 0));

    // ---- a WeChat channel, spoken to at the stand-in ------------------------------------

    core.allow_channels();
    runtime.block_on(core.start_channels()).unwrap();
    let draft = Draft { name: "微信".into(), place: Place::Weixin { address: address.clone() }, daily: None };
    let weixin = runtime.block_on(core.add_channel(draft, Some("wx-test-token".into()))).unwrap();
    view.update(cx, |view, cx| view.reload(cx));
    until(cx, &shell, "the WeChat channel to be listed", |_, cx| view.read(cx).channels().len() == 1);
    click(cx, ("channel-connect", 0));
    assert_eq!(said(cx, "the channel to be connected"), (false, "渠道已连接。".to_string()));
    until(cx, &shell, "the channel to show it is connected", |_, cx| view.read(cx).channels().first().is_some_and(|channel| channel.status == Status::Connected));
    assert_eq!(kept.lock().unwrap().tokens.first().map(String::as_str), Some("wx-test-token"));

    // What the user writes is a command: answered with the prefix and in the language chosen.
    kept.lock().unwrap().inbox.push_back("!help".into());
    let deadline = Instant::now() + Duration::from_secs(15);
    while kept.lock().unwrap().sent.is_empty() {
        assert!(Instant::now() < deadline, "the bot never answered");
        std::thread::sleep(Duration::from_millis(50));
    }
    let (to, context, text) = kept.lock().unwrap().sent[0].clone();
    assert_eq!((to.as_str(), context.as_str()), ("u1", "ctx-1"));
    assert!(text.starts_with("Codeg Bot 帮助") && text.contains("!task <描述>"), "{text}");
    assert!(kept.lock().unwrap().tokens.iter().all(|token| token == "wx-test-token"));

    // The log shows both.
    click(cx, ("channel-log", 0));
    until(cx, &shell, "the log to be read", |_, cx| view.read(cx).log().is_some_and(|(_, lines)| lines.len() >= 2));
    let lines = view.read_with(cx, |view, _| view.log().unwrap().1.to_vec());
    assert!(lines.iter().any(|line| line.inbound && line.kind == "command_query" && line.text == "!help"), "{lines:?}");
    assert!(lines.iter().any(|line| !line.inbound && line.kind == "command_response" && line.status == "sent"), "{lines:?}");

    click(cx, ("channel-test", 0));
    assert_eq!(said(cx, "the channel to be tried"), (false, "连接测试通过。".to_string()));

    // A turn that ends is told to the channel and posted to the webhook; what was written in it is not.
    let agent = runtime.block_on(register_fake_agent(&core));
    let folder = runtime.block_on(folder_service::add_folder(&core.state.db.conn, &sandbox.workspace())).unwrap().id;
    let connection = runtime.block_on(core.connect(agent, Some(sandbox.workspace()), None)).expect("the fake agent starts");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        // The session takes a prompt once it is up.
        match runtime.block_on(core.prompt(&connection, "/hi 这句话不出本机".into(), Some(folder), None)) {
            Ok(_) => break,
            Err(error) => {
                assert!(Instant::now() < deadline, "the prompt was never taken: {error}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while kept.lock().unwrap().posted.is_empty() || kept.lock().unwrap().sent.len() < 2 {
        assert!(Instant::now() < deadline, "the end of the turn was not told: posted {:?}, sent {}", kept.lock().unwrap().posted, kept.lock().unwrap().sent.len());
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    {
        let kept = kept.lock().unwrap();
        assert_eq!(kept.posted.len(), 1, "{:?}", kept.posted);
        let posted = &kept.posted[0];
        assert_eq!((posted["event"].as_str(), posted["source"].as_str(), posted["connection_id"].as_str()), (Some("turn_complete"), Some("codeg"), Some(connection.as_str())));
        let told = &kept.sent[1].2;
        // Written in the language chosen.
        assert!(told.starts_with("会话完成\n") && told.contains("会话已完成"), "{told}");
        for said in kept.sent.iter().map(|(_, _, text)| text).chain(kept.posted.iter().map(|posted| posted.to_string()).collect::<Vec<_>>().iter()) {
            assert!(!said.contains("这句话不出本机"), "what was written left the machine: {said}");
        }
    }
    click(cx, ("channel-log", 0));
    click(cx, ("channel-log", 0));
    until(cx, &shell, "the event in the log", |_, cx| view.read(cx).log().is_some_and(|(_, lines)| lines.iter().any(|line| line.kind == "event_push" && line.status == "sent")));

    click(cx, ("channel-disconnect", 0));
    assert_eq!(said(cx, "the channel to be disconnected"), (false, "渠道已断开。".to_string()));
    until(cx, &shell, "the channel to show it is not connected", |_, cx| view.read(cx).channels().first().is_some_and(|channel| channel.status == Status::Disconnected));
    std::thread::sleep(Duration::from_millis(600));
    let polls = kept.lock().unwrap().polls;
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(kept.lock().unwrap().polls, polls, "a channel that was disconnected is not polled");

    // ---- WeChat with no token: signed in to by a code, which this run does not ask for ----------

    let draft = Draft { name: "微信二号".into(), place: Place::Weixin { address: address.clone() }, daily: None };
    let unsigned = runtime.block_on(core.add_channel(draft, None)).unwrap();
    view.update(cx, |view, cx| view.reload(cx));
    until(cx, &shell, "the second WeChat channel to be listed", |_, cx| view.read(cx).channels().len() == 2);
    let at = view.read_with(cx, |view, _| view.channels().iter().position(|channel| channel.id == unsigned).unwrap());
    assert!(!view.read_with(cx, |view, _| view.channels()[at].has_token));
    click(cx, ("channel-connect", at));
    until(cx, &shell, "the sign-in to give up", |_, cx| matches!(view.read(cx).scanning(), Some((_, Scan::Over(Some(_))))));
    let (scanning, failed) = view.read_with(cx, |view, _| (view.scanning().map(|(id, _)| id), view.said()));
    assert_eq!(scanning, Some(unsigned));
    assert_eq!(failed, Some((true, "连接失败: Token not set".to_string())));
    let Some((_, Scan::Over(Some(why)))) = view.read_with(cx, |view, _| view.scanning().map(|(id, scan)| (id, scan.clone()))) else { unreachable!() };
    assert_eq!(why.as_ref(), "this run does not reach the chat services");
    press(cx, "channel-scan-close");
    assert!(view.read_with(cx, |view, _| view.scanning().is_none()));
    assert_ne!(weixin, unsigned);

    runtime.block_on(core.shut_down());
    assert_eq!(sandbox.agents_running(), 0, "no agent outlives the test");
}
