//! The settings page, in the whole window, against a home of its own.
//!
//! Agents: the list says what is installed, an agent switched off is no
//! longer offered for new conversations, and removing one asks first. Only
//! the two agents this test registers are looked at closely. What the
//! built-in ones report depends on the machine, and nothing of the machine's
//! is to be touched: the search path is cut down to the system's own tools,
//! so no agent of the developer's is found, run or removed.
//!
//! An agent's environment: a variable set under the agent's row is stored,
//! one whose name says it is a secret is not shown back, and an agent
//! started afterwards has them both.
//!
//! An agent registered by hand: the form says what is missing or wrong, a
//! definition the core takes is listed and offered at once, it can be
//! changed, and it is removed after asking.
//!
//! The shell of new terminals: a path typed into the page is stored by the
//! core, a terminal opened afterwards starts that program, and the system's
//! own shell can be gone back to.
//!
//! Accounts on git servers: a token the server refuses is said to be
//! refused and not kept, one it takes is kept apart from the list (in this
//! run's own directory, never the keyring), a plain server's name and
//! password are taken as given, and signing out forgets the token.
//!
//! The agents' skills: a run that has not said its home is its own is
//! refused the agents' directories; after that a skill is listed, read,
//! changed and saved, a new one needs a name the core takes, the search
//! narrows the list, removing asks first, and a folder's own are shown
//! apart from the agent's.
//!
//! Model providers: one needs a name, an address the core takes and a key;
//! the key does not come back; binding is refused to a run that has not
//! said the agents' files are its own; bound, Claude Code's own settings
//! carry the provider and nothing else in them changes; a change to a bound
//! provider reaches them; one in use is not removed; taken off, everything
//! binding put there is gone; Codex's provider goes into its config and
//! its key into its auth file, and both are as they were once it is off.
//!
//! An agent's own config file: nothing is read until an agent is chosen;
//! text that is not what the file has to be is refused before or by the
//! core and nothing is written; Claude Code's is merged into, with what was
//! taken out here gone from the file; Codex's two switches are merged into
//! the file as it is, and its file is otherwise written whole.
//!
//! The packs of skills: what the application carries is listed before it
//! is in the store and cannot be given until it is; written there, a skill
//! is given to an agent as a link into the store and taken away again; the
//! user's own are made, changed, copied, removed (asked about first) and
//! brought in from a directory; and a skill the agent has under the same
//! name is never written over.
//!
//! The browser the agents borrow: no `bsk` of the machine's is looked for,
//! a stand-in that is named is asked what it knows, its skill is installed
//! and updated for an agent in this run's home, a refusal is shown in its
//! words, and what its check of the connection wrote is kept.
//!
//! The proxy: one switched on needs an address, an address the core refuses
//! is said to be refused, one it takes is stored with its scheme and is in
//! the environment from then on, and switching it off takes it out again.
//!
//! Fonts: a size stepped on the page is on the theme at once and stored, a
//! family that is not installed changes nothing (the toolkit would panic on
//! it), one that is installed is taken from what the page offers, and
//! everything can be put back.

mod common;

use std::time::{Duration, Instant};

use codeg_lib::models::AgentType;
use codeg_lib::db::service::{agent_setting_service, folder_service};
use codeg_native::accounts::Kind as AccountKind;
use codeg_native::agent_config::{Login, Sandbox as AgentSandbox, SignIn, Switch, Switches, Tokens};
use codeg_native::agent_env::Region;
use codeg_native::agent_forms::GrokAuth;
use codeg_native::antigravity::Login as AgyLogin;
use codeg_native::pi::{Provider as PiProvider, Reasoning as PiReasoning};
use codeg_native::agents::{AgentRow, Kind, Standing, HIDDEN};
use codeg_native::browser::{Asked, Outcome, Tool};
use codeg_native::core::Core;
use codeg_native::custom::Kind as Custom;
use codeg_native::fonts::{Fonts, Slot, TerminalFont};
use codeg_native::packs::{Doing as PackDoing, Link as PackLink, Pack};
use codeg_native::providers::{Form as ProviderForm, Models as ProviderModels};
use codeg_native::proxy::Proxy;
use codeg_native::skills::Mode as SkillMode;
use codeg_native::ui::{Booted, Launch, Section, Shell};
use common::{register_fake_agent, register_missing_agent, said, Sandbox};
use gpui_kit::component::ActiveTheme as _;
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
        // Tall enough that every agent's row is on screen to be clicked.
        let bounds = Bounds { origin: Point::default(), size: size(px(1200.), px(2400.)) };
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
fn agents_and_the_shell_of_new_terminals_are_set_from_the_settings_page(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    std::env::set_var("PATH", "/usr/bin:/bin");
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);

    let (window, shell, booted) = open_shell(cx, &sandbox, &runtime);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    let core: std::sync::Arc<Core> = booted.lock().unwrap().clone().expect("the core is up");
    let (fake, missing) = runtime.block_on(async { (register_fake_agent(&core).await, register_missing_agent(&core).await) });
    let installed_entry = std::path::PathBuf::from(&sandbox.agent_entry);
    assert!(installed_entry.exists());

    // Registering announced itself: both are offered for new conversations.
    until(cx, &shell, "the registered agents to be offered", |shell, _| {
        shell.agent_choices().contains(&fake) && shell.agent_choices().contains(&missing)
    });

    shell.update(cx, |shell, cx| shell.show_settings(Section::Agents, cx));
    let view = shell.update(cx, |shell, _| shell.agents_view()).expect("the agents part of the page");
    until(cx, &shell, "the list", |_, cx| view.read(cx).is_loaded() && view.read(cx).row(fake).is_some());
    let row = |cx: &mut TestAppContext, agent: AgentType| -> AgentRow { view.update(cx, |view, _| view.row(agent).cloned()).expect("its row") };
    let place = |cx: &mut TestAppContext, agent: AgentType| view.update(cx, |view, _| view.rows().iter().position(|row| row.agent == agent)).expect("its place");
    let click = |cx: &mut TestAppContext, id: (&'static str, usize)| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };

    // What is installed is told apart from what is not, and the built-in
    // agents are listed along with the registered ones.
    let (there, absent) = (row(cx, fake), row(cx, missing));
    assert_eq!((there.name.as_str(), there.kind, there.installed.as_deref()), ("Fake agent", Kind::Binary, Some("1.0.0")));
    assert!(there.custom && there.enabled && there.available);
    assert_eq!(there.standing(), Standing::Current);
    assert_eq!((absent.installed.as_deref(), absent.standing()), (None, Standing::Missing));
    assert!(view.update(cx, |view, _| view.row(AgentType::ClaudeCode).is_some()), "the built-in agents are listed");

    // ---- an agent's environment ---------------------------------------------

    // Opened under its row. A name that could name no variable is refused.
    let at = place(cx, fake);
    click(cx, ("agent-env", at));
    assert_eq!(view.update(cx, |view, _| view.env_open_for()), Some(fake));
    let set_variable = |cx: &mut TestAppContext, name: &str, value: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click("agent-env-name", cx);
            window.press("ctrl-a", cx);
            window.input(name, cx);
            window.click("agent-env-value", cx);
            window.press("ctrl-a", cx);
            window.input(value, cx);
            window.render_frame(cx);
            window.click("agent-env-save", cx);
        })
        .unwrap();
    };
    let variables = |cx: &mut TestAppContext| row(cx, fake).env;
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    set_variable(cx, "NOT A NAME", "x");
    assert!(view.update(cx, |view, _| view.failure(fake).is_some()));
    cx.run_until_parked();
    assert!(variables(cx).is_empty());

    // One that says what it is, and one whose name says it is to be kept:
    // both stored, the second not shown. A name set again gets the new value.
    set_variable(cx, "CODEG_TEST_FLAVOUR", "vanilla");
    until(cx, &shell, "the variable", |_, cx| view.read(cx).row(fake).is_some_and(|row| row.env.len() == 1));
    assert_eq!(variables(cx), [pair("CODEG_TEST_FLAVOUR", "vanilla")]);
    assert_eq!(view.update(cx, |view, _| view.failure(fake).cloned()), None);
    set_variable(cx, "CODEG_TEST_API_KEY", "sk-not-a-real-one");
    until(cx, &shell, "the second variable", |_, cx| view.read(cx).row(fake).is_some_and(|row| row.env.len() == 2));
    set_variable(cx, "CODEG_TEST_FLAVOUR", "pistachio");
    until(cx, &shell, "the new value", |_, cx| view.read(cx).row(fake).is_some_and(|row| row.env.iter().any(|(_, value)| value == "pistachio")));
    assert_eq!(variables(cx), [pair("CODEG_TEST_API_KEY", HIDDEN), pair("CODEG_TEST_FLAVOUR", "pistachio")]);

    // An agent started now has them, the kept one as it was typed.
    let folder = runtime.block_on(folder_service::add_folder(&core.state.db.conn, &sandbox.workspace())).unwrap().id;
    shell.update(cx, |shell, cx| shell.open_folder(sandbox.workspace.clone(), cx));
    until(cx, &shell, "the folder", |shell, _| shell.has_folder(folder));
    shell.update(cx, |shell, cx| shell.new_conversation(folder, Some(fake), cx));
    until(cx, &shell, "the conversation's view", |shell, _| shell.front_conversation().is_some());
    let conversation = shell.update(cx, |shell, _| shell.front_conversation()).unwrap();
    until(cx, &shell, "the session", |_, cx| conversation.read(cx).is_connected());
    for (name, value) in [("CODEG_TEST_FLAVOUR", "pistachio"), ("CODEG_TEST_API_KEY", "sk-not-a-real-one"), ("CODEG_TEST_NEVER_SET", "（未设置）")] {
        conversation.update(cx, |view, cx| view.submit(format!("环境变量 {name}"), cx));
        let expected = said(&format!("{name}={value}"));
        until(cx, &shell, "the agent to say what it has", |_, cx| {
            let view = conversation.read(cx);
            !view.is_busy() && view.transcript().last() == Some(&expected)
        });
    }
    // The view closes its session as it goes, and it goes when nothing holds it.
    shell.update(cx, |shell, cx| shell.close_tab(0, cx));
    drop(conversation);
    until(cx, &shell, "the agent to be gone", |_, _| sandbox.agents_running() == 0);
    shell.update(cx, |shell, cx| shell.show_settings(Section::Agents, cx));

    // Taken out again by the button on its line; the part closes by the button that opened it.
    click(cx, ("agent-env-remove", at * 1000));
    until(cx, &shell, "the variable to go", |_, cx| view.read(cx).row(fake).is_some_and(|row| row.env.len() == 1));
    assert_eq!(variables(cx), [pair("CODEG_TEST_FLAVOUR", "pistachio")]);
    click(cx, ("agent-env", at));
    assert_eq!(view.update(cx, |view, _| view.env_open_for()), None);

    // Switched off by its button: no longer offered, here or after a restart.
    click(cx, ("agent-enabled", at));
    until(cx, &shell, "the agent to be off", |shell, cx| {
        view.read(cx).row(fake).is_some_and(|row| !row.enabled) && !shell.agent_choices().contains(&fake)
    });
    assert!(shell.update(cx, |shell, _| shell.agent_choices().contains(&missing)), "the others stay");
    assert!(!runtime.block_on(core.agent_choices()).contains(&fake), "stored, not only shown");
    assert_eq!(row(cx, fake).installed.as_deref(), Some("1.0.0"), "switching off removes nothing");
    click(cx, ("agent-enabled", at));
    until(cx, &shell, "the agent to be on again", |shell, cx| {
        view.read(cx).row(fake).is_some_and(|row| row.enabled) && shell.agent_choices().contains(&fake)
    });

    // Removing asks first, and asking removes nothing.
    click(cx, ("agent-remove", at));
    assert_eq!(view.update(cx, |view, _| view.asks_to_remove()), Some(fake));
    cx.run_until_parked();
    assert!(installed_entry.exists(), "asking changes nothing");
    click(cx, ("agent-remove-confirm", at));
    until(cx, &shell, "the agent to be removed", |_, cx| {
        let view = view.read(cx);
        view.busy_with(fake).is_none() && view.row(fake).is_some_and(|row| row.installed.is_none())
    });
    assert!(!installed_entry.exists(), "what was installed is gone from the app's cache");
    assert_eq!(view.update(cx, |view, _| view.failure(fake).cloned()), None);
    assert_eq!(row(cx, fake).standing(), Standing::Missing);
    // Still registered, still offered: starting a conversation with it will offer to install it.
    assert!(shell.update(cx, |shell, _| shell.agent_choices().contains(&fake)));

    // ---- an agent registered by hand ----------------------------------------

    shell.update(cx, |shell, cx| shell.show_settings(Section::Agents, cx));
    let custom = shell.update(cx, |shell, _| shell.custom_agents_view()).expect("the part for agents of one's own");
    until(cx, &shell, "the registered agents", |_, cx| custom.read(cx).is_loaded());
    let registered = |cx: &mut TestAppContext| custom.update(cx, |view, _| view.listed().to_vec());
    assert_eq!(registered(cx).len(), 2, "the two this test registered");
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
    let told = |cx: &mut TestAppContext| custom.update(cx, |view, _| view.said());
    let mine = AgentType::custom("my-agent").expect("an id the core takes");

    // The form comes up for the first channel, with a definition to start
    // from. With nothing typed it says what is missing.
    tap(cx, "custom-add");
    assert_eq!(custom.update(cx, |view, _| (view.form_of().map(|of| of.map(str::to_string)), view.form_kind())), (Some(None), Some(Custom::Npx)));
    tap(cx, "custom-save");
    assert_eq!(told(cx), Some((true, "注册表 ID".to_string())));
    write(cx, "custom-id", "my-agent");
    tap(cx, "custom-save");
    assert_eq!(told(cx), Some((true, "显示名称".to_string())));
    write(cx, "custom-name", "我的智能体");
    write(cx, "custom-version", "0.3.0");

    // What is typed has to be JSON, with a part for the channel chosen.
    write(cx, "custom-spec", "{ nope");
    tap(cx, "custom-save");
    let (failed, words) = told(cx).unwrap();
    assert!(failed && words.starts_with("不是合法的 JSON"), "{words}");
    write(cx, "custom-spec", "{\"npx\": {\"package\": \"@scope/my-agent@0.3.0\", \"args\": [\"--acp\"]}}");
    tap(cx, "custom-kind-uvx");
    assert_eq!(custom.update(cx, |view, _| view.form_kind()), Some(Custom::Uvx));
    tap(cx, "custom-save");
    assert_eq!(told(cx), Some((true, "未找到 npx、uvx 或 binary 分发方式".to_string())), "a definition the user wrote is not swapped for a template");
    assert!(registered(cx).iter().all(|agent| agent.id != "my-agent"), "nothing stored so far");

    // With its own channel it is stored: listed here and among the agents,
    // and offered for new conversations at once.
    tap(cx, "custom-kind-npx");
    tap(cx, "custom-save");
    until(cx, &shell, "the agent to be registered", |_, cx| custom.read(cx).listed().iter().any(|agent| agent.id == "my-agent"));
    assert_eq!(told(cx), Some((false, "已保存 我的智能体".to_string())));
    assert!(!custom.update(cx, |view, _| view.form_of().is_some()), "the form goes once it is stored");
    let stored = registered(cx).into_iter().find(|agent| agent.id == "my-agent").unwrap();
    assert_eq!((stored.name.as_str(), stored.version.as_str(), stored.kind, stored.mcp, stored.agent), ("我的智能体", "0.3.0", Custom::Npx, true, mine));
    assert_eq!(stored.spec["npx"]["package"], "@scope/my-agent@0.3.0");
    until(cx, &shell, "it among the agents", |shell, cx| view.read(cx).row(mine).is_some_and(|row| row.custom) && shell.agent_choices().contains(&mine));

    // An id the core does not take: its words are said, and the form stays for another try.
    tap(cx, "custom-add");
    write(cx, "custom-id", "Not An Id");
    write(cx, "custom-name", "x");
    tap(cx, "custom-save");
    until(cx, &shell, "the refusal", |_, cx| custom.read(cx).said().is_some_and(|(failed, _)| failed));
    assert_eq!(custom.update(cx, |view, _| view.form_of().map(|of| of.map(str::to_string))), Some(None));
    assert_eq!(registered(cx).len(), 3);
    custom.update(cx, |view, cx| view.close_form(cx));

    // Changed: another name, and no companion handed to it. Its id stays.
    let at = registered(cx).iter().position(|agent| agent.id == "my-agent").unwrap();
    click(cx, ("custom-edit", at));
    assert_eq!(custom.update(cx, |view, _| view.form_of().map(|of| of.map(str::to_string))), Some(Some("my-agent".to_string())));
    write(cx, "custom-name", "改过名字");
    tap(cx, "custom-mcp");
    tap(cx, "custom-save");
    until(cx, &shell, "the change", |_, cx| custom.read(cx).listed().iter().any(|agent| agent.name == "改过名字" && !agent.mcp));
    let changed = registered(cx).into_iter().find(|agent| agent.id == "my-agent").unwrap();
    assert_eq!((changed.version.as_str(), changed.kind), ("0.3.0", Custom::Npx), "what the form did not touch is as it was");
    assert_eq!(changed.spec, stored.spec);

    // Removed, after asking.
    click(cx, ("custom-remove", at));
    assert_eq!(custom.update(cx, |view, _| view.asks_to_remove().map(str::to_string)), Some("my-agent".to_string()));
    cx.run_until_parked();
    assert_eq!(registered(cx).len(), 3, "asking removes nothing");
    click(cx, ("custom-remove-confirm", at));
    until(cx, &shell, "the agent to be gone from the list", |shell, cx| {
        custom.read(cx).listed().iter().all(|agent| agent.id != "my-agent") && !shell.agent_choices().contains(&mine)
    });
    assert_eq!(told(cx), Some((false, "已移除 改过名字".to_string())));
    assert_eq!(registered(cx).len(), 2);

    // ---- the shell of new terminals ---------------------------------------

    until(cx, &shell, "the shell part of the page", |shell, cx| {
        shell.shell_setting_view().is_some_and(|view| view.read(cx).is_loaded())
    });
    let setting = shell.update(cx, |shell, _| shell.shell_setting_view()).unwrap();
    let press = |cx: &mut TestAppContext, id: &'static str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
        })
        .unwrap();
    };
    let stored = |cx: &mut TestAppContext| setting.update(cx, |setting, _| setting.stored().map(str::to_string));
    // Nothing chosen yet: the system's own, whatever that is here.
    assert_eq!(stored(cx), None);
    assert!(setting.update(cx, |setting, _| !setting.is_custom() && !setting.effective().is_empty()));

    // A shell of this test's own, that says so when it starts.
    let chosen = sandbox.workspace.join("chosen-shell");
    std::fs::write(&chosen, "#!/bin/sh\necho started-by-the-chosen-shell\nPS1='$ ' exec /bin/sh\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&chosen, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let chosen = chosen.to_str().unwrap().to_string();

    // Asking for a path stores nothing; a path that names nothing is warned about.
    shell.update(cx, |shell, cx| shell.show_settings(Section::System, cx));
    press(cx, "shell-custom");
    assert!(setting.update(cx, |setting, _| setting.is_custom()));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("shell-path", cx);
        window.input("/no/such/shell", cx);
    })
    .unwrap();
    until(cx, &shell, "the warning", |_, cx| setting.read(cx).is_missing());
    assert_eq!(stored(cx), None);

    // The real path, saved: the core has it, and says what it comes to.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("shell-path", cx);
        window.press("ctrl-a", cx);
        window.input(&chosen, cx);
    })
    .unwrap();
    until(cx, &shell, "the warning to go", |_, cx| !setting.read(cx).is_missing());
    press(cx, "shell-save");
    until(cx, &shell, "the shell to be stored", |_, cx| setting.read(cx).stored() == Some(chosen.as_str()));
    assert_eq!(setting.update(cx, |setting, _| setting.effective().to_string()), chosen);
    assert_eq!(runtime.block_on(core.terminal_shell()).0.as_deref(), Some(chosen.as_str()));

    // A terminal opened now starts it.
    shell.update(cx, |shell, cx| {
        shell.open_folder(sandbox.workspace.clone(), cx);
        shell.new_terminal(None, cx);
    });
    let terminal = shell.update(cx, |shell, _| shell.terminal_views().first().cloned()).expect("a terminal");
    until(cx, &shell, "the chosen shell to start", |_, cx| {
        let snapshot = terminal.read(cx).snapshot();
        (0..snapshot.rows).any(|row| snapshot.row_text(row).contains("started-by-the-chosen-shell"))
    });
    terminal.update(cx, |terminal, _| terminal.type_text("exit\r"));
    until(cx, &shell, "the terminal to close", |shell, _| shell.terminal_views().is_empty());
    drop(terminal);

    // Back to the system's own.
    press(cx, "shell-system");
    until(cx, &shell, "the choice to be cleared", |_, cx| setting.read(cx).stored().is_none());
    assert_eq!(runtime.block_on(core.terminal_shell()).0, None);
    assert!(setting.update(cx, |setting, _| !setting.is_custom()));

    // ---- the proxy ------------------------------------------------------------

    let proxy = shell.update(cx, |shell, _| shell.proxy_view()).expect("the proxy's part of the page");
    until(cx, &shell, "the proxy as stored", |_, cx| proxy.read(cx).is_loaded());
    assert_eq!(proxy.update(cx, |proxy, _| proxy.stored().clone()), Proxy::default());
    let said = |cx: &mut TestAppContext| proxy.update(cx, |proxy, _| proxy.said());
    let type_into = |cx: &mut TestAppContext, id: &'static str, text: &str| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
            window.press("ctrl-a", cx);
            window.input(text, cx);
        })
        .unwrap();
    };
    let exported = |name: &str| std::env::var(name).ok();
    // Whatever this run was started with stays until a proxy is stored.
    let inherited = exported("HTTPS_PROXY");

    // Switched on with nowhere to go through: said, and nothing stored.
    press(cx, "proxy-enabled");
    press(cx, "proxy-save");
    assert_eq!(said(cx), Some((true, "启用代理时必须填写代理地址".to_string())));
    assert_eq!(runtime.block_on(core.proxy()).unwrap(), Proxy::default());

    // An address with no host in it: the core's refusal is said, nothing stored.
    type_into(cx, "proxy-address", "socks5://");
    assert_eq!(said(cx), None, "typing takes away what was said of the last try");
    press(cx, "proxy-save");
    until(cx, &shell, "the refusal", |_, cx| !proxy.read(cx).is_saving() && proxy.read(cx).said().is_some());
    let (failed, words) = said(cx).unwrap();
    assert!(failed && words.starts_with("保存失败"), "{words}");
    assert_eq!(runtime.block_on(core.proxy()).unwrap(), Proxy::default());
    assert_eq!(exported("HTTPS_PROXY"), inherited);

    // A bare host and port, and a list with spaces in it: kept the way the
    // core writes them, and in the environment of whatever starts from now on.
    type_into(cx, "proxy-address", "127.0.0.1:7890");
    type_into(cx, "proxy-around", "a.example, 10.0.0.0/8");
    press(cx, "proxy-save");
    until(cx, &shell, "the proxy to be stored", |_, cx| proxy.read(cx).stored().enabled);
    let kept = Proxy { enabled: true, address: "http://127.0.0.1:7890".into(), around: "a.example,10.0.0.0/8".into() };
    assert_eq!(proxy.update(cx, |proxy, _| proxy.stored().clone()), kept);
    assert_eq!(runtime.block_on(core.proxy()).unwrap(), kept);
    assert_eq!(said(cx), Some((false, "系统代理设置已保存".to_string())));
    assert_eq!(exported("HTTPS_PROXY").as_deref(), Some("http://127.0.0.1:7890"));
    assert_eq!(exported("all_proxy").as_deref(), Some("http://127.0.0.1:7890"));
    let around = exported("NO_PROXY").unwrap();
    assert!(around.starts_with("localhost,127.0.0.1") && around.ends_with("a.example,10.0.0.0/8"), "{around}");

    // Switched off: out of the environment, and the address kept for next time.
    press(cx, "proxy-enabled");
    assert!(!proxy.update(cx, |proxy, _| proxy.is_enabled()));
    press(cx, "proxy-save");
    until(cx, &shell, "the proxy to be off", |_, cx| !proxy.read(cx).stored().enabled);
    assert_eq!(runtime.block_on(core.proxy()).unwrap(), Proxy { enabled: false, ..kept.clone() });
    assert_eq!((exported("HTTPS_PROXY"), exported("NO_PROXY")), (None, None));

    // ---- fonts --------------------------------------------------------------

    let fonts = shell.update(cx, |shell, _| shell.fonts_view()).expect("the fonts part of the page");
    let chosen = |cx: &mut TestAppContext| fonts.update(cx, |fonts, cx| fonts.fonts(cx));
    let on_theme = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let theme = cx.theme();
            (f32::from(theme.font_size), theme.font_family.to_string(), f32::from(theme.mono_font_size), theme.mono_font_family.to_string())
        })
    };
    let (size, family, mono_size, mono_family) = on_theme(cx);
    assert_eq!(chosen(cx), Fonts::default());

    // The interface a pixel larger: on the theme at once, and stored.
    shell.update(cx, |shell, cx| shell.show_settings(Section::Appearance, cx));
    press(cx, "font-larger-interface");
    assert_eq!(chosen(cx).interface.size, Some(size + 1.));
    assert_eq!(on_theme(cx).0, size + 1.);
    let deadline = Instant::now() + Duration::from_secs(10);
    while runtime.block_on(core.fonts()).interface.size != Some(size + 1.) {
        assert!(Instant::now() < deadline, "the size was never stored");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    // Many changes in one breath: what ends up stored is the last of them.
    // (Each is saved on its own; saved side by side they landed in any order.)
    fonts.update(cx, |fonts, cx| {
        for _ in 0..8 {
            fonts.step(Slot::Editor, 1., cx);
        }
        fonts.step(Slot::Editor, -3., cx);
    });
    assert_eq!(on_theme(cx).2, mono_size + 5.);
    // After everything handed to the core before this has been done:
    runtime.block_on(core.in_order(async {})).unwrap();
    assert_eq!(runtime.block_on(core.fonts()).editor.size, Some(mono_size + 5.));
    fonts.update(cx, |fonts, cx| fonts.set_size(Slot::Editor, None, cx));
    assert_eq!(on_theme(cx).2, mono_size);
    // The terminal has a size of its own.
    let terminal_size = cx.update(|cx| TerminalFont::current(cx).size);
    press(cx, "font-smaller-terminal");
    assert_eq!(cx.update(|cx| TerminalFont::current(cx).size), terminal_size - 1.);
    assert_eq!(on_theme(cx).2, mono_size, "code keeps its own");

    // A family this machine does not have: said so, and nothing changes.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("font-family-editor", cx);
        window.input("No Such Family 4711", cx);
        window.press("enter", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(fonts.update(cx, |fonts, _| fonts.is_unknown(Slot::Editor)));
    assert_eq!(chosen(cx).editor.family, None);
    assert_eq!(on_theme(cx).3, mono_family);

    // One it has, picked from what the page offers for the first letters
    // typed. (The toolkit's test platform has no fonts at all, so here this
    // part is skipped; it runs where there are fonts, and the smoke check
    // of the settings page does it in a real window.)
    let installed = fonts.update(cx, |fonts, _| fonts.installed().to_vec());
    let wanted = installed.iter().find(|name| name.len() > 4 && name.is_ascii() && **name != mono_family).cloned();
    if let Some(wanted) = wanted {
        let begins: String = wanted.chars().take(wanted.len() - 1).collect();
        cx.update_window(window, |_, window, cx| {
            window.click("font-family-editor", cx);
            window.press("ctrl-a", cx);
            window.input(&begins, cx);
            window.render_frame(cx);
        })
        .unwrap();
        let (slot, offered) = fonts.update(cx, |fonts, _| fonts.offered()).expect("families are offered");
        assert_eq!(slot, Slot::Editor);
        let at = offered.iter().position(|name| *name == wanted).expect("the family is among those offered");
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(gpui_kit::SharedString::from(format!("font-offer-editor-{at}")), cx);
            window.render_frame(cx);
        })
        .unwrap();
        assert_eq!(chosen(cx).editor.family.as_deref(), Some(wanted.as_str()));
        assert_eq!(on_theme(cx).3, wanted);
        assert!(!fonts.update(cx, |fonts, _| fonts.is_unknown(Slot::Editor)));
    }

    // Everything back to what it was.
    press(cx, "fonts-reset");
    assert_eq!(chosen(cx), Fonts::default());
    assert_eq!(on_theme(cx), (size, family, mono_size, mono_family));
    assert_eq!(cx.update(|cx| TerminalFont::current(cx).size), terminal_size);
    runtime.block_on(core.in_order(async {})).unwrap();
    assert_eq!(runtime.block_on(core.fonts()), Fonts::default());

    runtime.block_on(core.shut_down());
    // ---- model providers: kept and changed --------------------------------------

    let claude_settings = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".claude/settings.json");
    shell.update(cx, |shell, cx| shell.show_settings(Section::Providers, cx));
    until(cx, &shell, "the providers part of the page", |shell, _| shell.providers_view().is_some());
    let providers = shell.update(cx, |shell, _| shell.providers_view()).unwrap();
    until(cx, &shell, "the providers", |_, cx| providers.read(cx).is_settled());
    assert!(providers.update(cx, |providers, _| providers.providers().is_empty() && providers.failure().is_none()));
    let provider_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| providers.read(cx).is_settled() && providers.read(cx).said().is_some());
        providers.update(cx, |providers, _| providers.said()).unwrap()
    };
    let provider_said = |cx: &mut TestAppContext| providers.update(cx, |providers, _| providers.said());
    let stored_providers = |cx: &mut TestAppContext| providers.update(cx, |providers, _| providers.providers().to_vec());
    // Typed into one of a row of boxes; with nothing to type, what is there is deleted.
    let type_at = |cx: &mut TestAppContext, id: (&'static str, usize), text: &str| {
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

    // A new one needs a name, an address and a key, and an address the core takes.
    let secret = "sk-test-secret-0123456789";
    press(cx, "providers-new");
    assert_eq!(providers.update(cx, |providers, _| providers.form()), Some(ProviderForm::New(AgentType::ClaudeCode)));
    press(cx, "provider-save");
    assert_eq!(provider_said(cx), Some((true, "供应商名称不能为空。".to_string())));
    type_into(cx, "provider-name", "网关");
    press(cx, "provider-save");
    assert_eq!(provider_said(cx), Some((true, "API 地址不能为空。".to_string())));
    type_into(cx, "provider-address", "gateway.example/v1");
    press(cx, "provider-save");
    assert_eq!(provider_said(cx), Some((true, "API 密钥不能为空。".to_string())));
    type_into(cx, "provider-key", secret);
    press(cx, "provider-save");
    let refused = provider_told(cx, "the refusal of an address that is not one");
    assert!(refused.0 && refused.1.starts_with("保存更改失败。") && refused.1.contains("http://"), "{refused:?}");
    assert!(providers.update(cx, |providers, _| providers.form().is_some() && providers.providers().is_empty()), "what was typed is still there to be put right");
    type_into(cx, "provider-address", "https://gateway.example/v1");
    type_at(cx, ("provider-claude", 0), "gw/sonnet-5");
    type_at(cx, ("provider-claude", 4), "gw/opus-5");
    press(cx, "provider-save");
    until(cx, &shell, "the new provider", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers().len() == 1);
    assert_eq!(providers.update(cx, |providers, _| (providers.said(), providers.form())), (Some((false, "供应商已创建。".to_string())), None));
    let gateway = stored_providers(cx).remove(0);
    assert_eq!((gateway.name.as_str(), gateway.address.as_str(), gateway.agent, gateway.bound), ("网关", "https://gateway.example/v1", AgentType::ClaudeCode, false));
    assert_eq!(codeg_native::providers::summary(&gateway.models).as_deref(), Some("main: gw/sonnet-5 · opus: gw/opus-5"));
    // The key does not come back: what is listed is its two ends.
    assert!(gateway.key_masked.starts_with("sk-t") && gateway.key_masked.ends_with("6789") && !gateway.key_masked.contains("secret"), "{}", gateway.key_masked);

    // One for Gemini, which asks for one model by name.
    press(cx, "providers-new");
    click(cx, ("provider-agent", 2));
    type_into(cx, "provider-name", "Gemini 网关");
    type_into(cx, "provider-address", "https://other.example/v1");
    type_into(cx, "provider-key", "another-key-000000");
    type_into(cx, "provider-model", "gemini-3-pro");
    press(cx, "provider-save");
    until(cx, &shell, "Gemini's provider", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers().iter().any(|provider| provider.name == "Gemini 网关"));
    // And one for Codex, which offers a list: Codex's own models (those the application comes knowing,
    // here: nothing has asked the installed Codex), less one taken out, and one of the user's making.
    press(cx, "providers-new");
    click(cx, ("provider-agent", 1));
    let codex_models = providers.update(cx, |providers, _| providers.codex_editor());
    until(cx, &shell, "Codex's own models", |_, cx| codex_models.read(cx).is_loaded() && !codex_models.read(cx).models().is_empty());
    let officials = codex_models.update(cx, |editor, _| codeg_native::codex_models::officials(editor.models()));
    assert!(officials.len() >= 2, "{officials:?}");
    type_into(cx, "provider-name", "Codex 网关");
    type_into(cx, "provider-address", "https://other.example/v1");
    type_into(cx, "provider-key", "another-key-000000");
    click(cx, ("codex-official-remove", 1));
    press(cx, "codex-custom-add-compat");
    type_at(cx, ("codex-custom-slug", 0), "gpt-6-luna");
    type_at(cx, ("codex-custom-name", 0), "Luna");
    type_at(cx, ("codex-custom-context", 0), "200000");
    // The first of the user's models is the default without being chosen: nothing is stored for it.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("codex-custom-default", 0usize)).is_none() && window.try_find(("codex-official-default", 0usize)).is_some());
    })
    .unwrap();
    // Asking the installed Codex again runs it: only the program does.
    press(cx, "codex-models-refresh");
    until(cx, &shell, "the refusal to run Codex", |_, cx| codex_models.read(cx).is_loaded() && codex_models.read(cx).failure().is_some());
    press(cx, "provider-save");
    until(cx, &shell, "Codex's provider", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers().iter().any(|provider| provider.name == "Codex 网关"));
    let all = stored_providers(cx);
    assert_eq!(all.iter().map(|provider| (provider.name.as_str(), provider.agent, provider.models.clone())).collect::<Vec<_>>(), [
        ("网关", AgentType::ClaudeCode, gateway.models.clone()),
        ("Gemini 网关", AgentType::Gemini, ProviderModels::Plain("gemini-3-pro".into())),
        ("Codex 网关", AgentType::Codex, ProviderModels::Codex { customs: 1, removed: 1, default: None }),
    ]);
    // Stored in the web front end's form: the model of the user's making speaks plain OpenAI Responses.
    let stored: serde_json::Value = serde_json::from_str(all[2].stored.as_deref().unwrap()).unwrap();
    assert_eq!((stored["customs"][0]["slug"].as_str(), stored["customs"][0]["displayName"].as_str(), stored["customs"][0]["contextWindow"].as_u64()), (Some("gpt-6-luna"), Some("Luna"), Some(200000)));
    assert_eq!((stored["excludedOfficials"][0].as_str(), stored.get("default")), (Some(officials[1].slug.as_str()), None));
    let base = codex_models.update(cx, |editor, _| editor.models().iter().find(|model| model["slug"] == stored["customs"][0]["base"]).cloned()).unwrap();
    assert!(codeg_native::codex_models::is_compat(stored["customs"][0]["overrides"].as_object().unwrap_or(&serde_json::Map::new()), &base));
    // Opened again, the list is what was stored.
    click(cx, ("provider-edit", 2));
    until(cx, &shell, "the list in the form", |_, cx| codex_models.read(cx).is_loaded());
    assert_eq!(codex_models.update(cx, |editor, cx| editor.stored(cx)), all[2].stored.clone());
    press(cx, "provider-cancel");
    let codex_provider = all[2].id;
    click(cx, ("providers-filter", 2));
    assert_eq!(providers.update(cx, |providers, _| providers.listed().iter().map(|provider| provider.id).collect::<Vec<_>>()), [codex_provider]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find(("provider-bind", 0usize)).is_some() && window.try_find(("provider-edit", 0usize)).is_some());
    })
    .unwrap();
    click(cx, ("providers-filter", 0));
    assert_eq!(providers.update(cx, |providers, _| providers.listed().len()), 3);

    // Binding writes into the agent's own files: a run that has not said those are its own is refused it.
    click(cx, ("provider-bind", 0));
    let refused = provider_told(cx, "the refusal to bind");
    assert!(refused.0 && refused.1.contains("agents' own directories"), "{refused:?}");
    assert!(!claude_settings.exists() && !stored_providers(cx)[0].bound);

    // ---- the agents' skills ---------------------------------------------------

    // One that Claude Code has everywhere, and one it has in the folder only.
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    let review = "---\nname: review\ndescription: Read a change before it lands.\n---\n\n# Review\n\nRead it twice.\n";
    let own = home.join(".claude/skills");
    std::fs::create_dir_all(own.join("review")).unwrap();
    std::fs::write(own.join("review/SKILL.md"), review).unwrap();
    let local = sandbox.workspace.join(".claude/skills");
    std::fs::create_dir_all(local.join("house-rules")).unwrap();
    std::fs::write(local.join("house-rules/SKILL.md"), "# House rules\n").unwrap();

    shell.update(cx, |shell, cx| shell.show_settings(Section::Skills, cx));
    until(cx, &shell, "the skills part of the page", |shell, _| shell.skills_view().is_some());
    let skills = shell.update(cx, |shell, _| shell.skills_view()).unwrap();
    // The agents the application comes knowing are offered; one registered by hand is not.
    let offered = skills.update(cx, |skills, _| skills.agents());
    assert!(offered.contains(&AgentType::ClaudeCode) && !offered.contains(&fake), "{offered:?}");
    let claude = offered.iter().position(|agent| *agent == AgentType::ClaudeCode).unwrap();
    click(cx, ("skills-agent", claude));
    // The agents' directories are not looked into by a run that has not
    // said its home is its own: nothing is listed, and that is said.
    until(cx, &shell, "the refusal to look", |_, cx| skills.read(cx).is_settled() && skills.read(cx).failure().is_some());
    assert!(skills.update(cx, |skills, cx| skills.listed(cx).is_empty()));
    core.allow_agent_files();
    press(cx, "skills-refresh");
    let names = |cx: &mut TestAppContext| skills.update(cx, |skills, cx| skills.listed(cx).iter().map(|skill| skill.id.clone()).collect::<Vec<_>>());
    until(cx, &shell, "the skills", |_, cx| skills.read(cx).is_settled() && skills.read(cx).listed(cx).len() == 1);
    assert_eq!(names(cx), ["review"]);
    skills.update(cx, |skills, _| {
        assert_eq!((skills.agent(), skills.supported(), skills.failure()), (Some(AgentType::ClaudeCode), Some(true), None));
        assert_eq!(skills.directories(), [own.to_string_lossy().to_string()]);
    });

    // Chosen, it is read; changed and saved, it is on the disk.
    click(cx, ("skill-row", 0));
    until(cx, &shell, "the skill's text", |_, cx| skills.read(cx).content().is_some());
    assert_eq!(skills.update(cx, |skills, _| (skills.mode(), skills.content().map(str::to_string))), (SkillMode::Reading, Some(review.to_string())));
    press(cx, "skill-edit");
    assert_eq!(skills.update(cx, |skills, _| skills.mode()), SkillMode::Editing);
    let rewritten = "---\nname: review\ndescription: Read a change before it lands.\n---\n\n# Review\n\nRead it three times.\n";
    type_into(cx, "skill-text", rewritten);
    press(cx, "skill-save");
    let told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| skills.read(cx).is_settled() && skills.read(cx).said().is_some());
        skills.update(cx, |skills, _| skills.said()).unwrap()
    };
    assert_eq!(told(cx, "the skill to be stored"), (false, "Skill 已更新".to_string()));
    assert_eq!(std::fs::read_to_string(own.join("review/SKILL.md")).unwrap(), rewritten);
    assert_eq!(skills.update(cx, |skills, _| (skills.mode(), skills.content().map(str::to_string))), (SkillMode::Reading, Some(rewritten.to_string())));

    // A new one: it needs a name the core takes, and starts from the catalog's example.
    press(cx, "skills-new");
    assert_eq!(skills.update(cx, |skills, _| skills.mode()), SkillMode::Drafting);
    press(cx, "skill-save");
    assert_eq!(skills.update(cx, |skills, _| skills.said()), Some((true, "Skill 名称不能为空".to_string())));
    type_into(cx, "skill-id", "no/such");
    press(cx, "skill-save");
    let refused = told(cx, "the refusal of the name");
    assert!(refused.0 && refused.1.contains("path separators"), "{refused:?}");
    assert!(!own.join("no").exists());
    type_into(cx, "skill-id", "release-notes");
    press(cx, "skill-save");
    until(cx, &shell, "the new skill", |_, cx| skills.read(cx).is_settled() && skills.read(cx).listed(cx).len() == 2);
    assert_eq!(skills.update(cx, |skills, _| skills.said()), Some((false, "Skill 已创建".to_string())));
    assert!(std::fs::read_to_string(own.join("release-notes/SKILL.md")).unwrap().starts_with("---\nname: example-skill\n"));
    assert_eq!(names(cx), ["release-notes", "review"]);

    // The search narrows the list.
    type_into(cx, "skills-search", "three times");
    assert_eq!(names(cx), Vec::<String>::new(), "the search reads names and descriptions, not the text");
    type_into(cx, "skills-search", "lands");
    assert_eq!(names(cx), ["review"]);
    // (Typing nothing over what is selected leaves it there: it is deleted.)
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("skills-search", cx);
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
    })
    .unwrap();
    assert_eq!(names(cx).len(), 2);

    // Removing asks first, and then the directory is gone. The new one is still the one shown.
    press(cx, "skill-remove");
    assert!(skills.update(cx, |skills, _| skills.asks_to_remove()));
    cx.run_until_parked();
    assert!(own.join("release-notes").exists(), "asking removes nothing");
    press(cx, "skill-remove-confirm");
    until(cx, &shell, "the skill to go", |_, cx| skills.read(cx).is_settled() && skills.read(cx).listed(cx).len() == 1);
    assert_eq!(skills.update(cx, |skills, _| (skills.said(), skills.mode())), (Some((false, "Skill 已删除".to_string())), SkillMode::Idle));
    assert!(!own.join("release-notes").exists() && own.join("review/SKILL.md").exists());

    // Those kept in a folder: the folder that is open is looked in.
    press(cx, "skills-scope-folder");
    until(cx, &shell, "the folder's skills", |_, cx| skills.read(cx).is_settled() && skills.read(cx).listed(cx).len() == 1);
    assert_eq!(names(cx), ["house-rules"]);
    assert_eq!(skills.update(cx, |skills, _| skills.directories().to_vec()), [local.to_string_lossy().to_string()]);
    press(cx, "skills-scope-global");
    until(cx, &shell, "the agent's own again", |_, cx| skills.read(cx).is_settled() && skills.read(cx).listed(cx).len() == 1);
    assert_eq!(names(cx), ["review"]);

    // ---- the packs of skills --------------------------------------------------

    // The store is under the home directory, and nothing has written it yet.
    let store = home.join(".codeg/skills");
    assert!(!store.exists());
    shell.update(cx, |shell, cx| shell.show_settings(Section::SkillPacks, cx));
    until(cx, &shell, "the packs part of the page", |shell, _| shell.packs_view().is_some());
    let packs = shell.update(cx, |shell, _| shell.packs_view()).unwrap();
    until(cx, &shell, "the experts", |_, cx| packs.read(cx).is_settled());
    let in_pack = |cx: &mut TestAppContext| packs.update(cx, |packs, cx| packs.listed(cx).into_iter().cloned().collect::<Vec<_>>());
    let pack_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| packs.read(cx).is_settled() && packs.read(cx).said().is_some());
        packs.update(cx, |packs, _| packs.said()).unwrap()
    };
    // What the application carries is listed, in the language of the page,
    // before any of it is in the store.
    let experts = in_pack(cx);
    assert_eq!((packs.update(cx, |packs, _| packs.pack()), experts.len(), packs.update(cx, |packs, _| packs.failure())), (Pack::Experts, 14, None));
    assert!(experts.iter().all(|skill| !skill.stored && !skill.changed), "{experts:?}");
    let first = experts[0].clone();
    assert_eq!((first.id.as_str(), first.name.as_str(), first.category.as_deref()), ("brainstorming", "头脑风暴", Some("discovery")));
    let offered = packs.update(cx, |packs, _| packs.agents());
    assert!(offered.contains(&AgentType::ClaudeCode) && !offered.contains(&fake), "{offered:?}");
    let claude = offered.iter().position(|agent| *agent == AgentType::ClaudeCode).unwrap();
    // Chosen, it is read from the application's own copy; it cannot be given
    // to an agent while there is nothing in the store to link to.
    click(cx, ("pack-row", 0));
    until(cx, &shell, "the expert's text", |_, cx| packs.read(cx).text().is_some());
    assert!(packs.update(cx, |packs, _| packs.text().is_some_and(|text| text.starts_with("---\nname: brainstorming"))));
    assert_eq!(packs.update(cx, |packs, _| packs.link("brainstorming", AgentType::ClaudeCode)), Some(PackLink::Off));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("pack-not-written").is_some(), "it is said that the store does not hold it yet");
    })
    .unwrap();
    packs.update(cx, |packs, cx| packs.toggle(AgentType::ClaudeCode, cx));
    cx.run_until_parked();
    assert!(packs.update(cx, |packs, _| packs.is_settled() && packs.said().is_none()) && !own.join("brainstorming").exists() && !store.exists());

    // Written into the store (the installed program does it when it starts): all of both packs, none twice.
    assert_eq!(runtime.block_on(core.install_bundled_packs()), Ok((27, 0, 0)));
    assert_eq!(runtime.block_on(core.install_bundled_packs()), Ok((0, 0, 0)));
    assert!(store.join("brainstorming/SKILL.md").is_file());
    press(cx, "pack-refresh");
    until(cx, &shell, "the experts in the store", |_, cx| packs.read(cx).is_settled() && packs.read(cx).listed(cx).iter().all(|skill| skill.stored));

    // Given to Claude Code: a link in its skills that leads into the store. Taken away, the link is gone and the store is as it was.
    click(cx, ("pack-agent", claude));
    assert_eq!(pack_told(cx, "the expert to be given"), (false, "已启用 1 个链接".to_string()));
    until(cx, &shell, "the link to be seen", |_, cx| packs.read(cx).is_settled() && packs.read(cx).link("brainstorming", AgentType::ClaudeCode) == Some(PackLink::On));
    assert!(own.join("brainstorming").is_symlink());
    assert_eq!(std::fs::canonicalize(own.join("brainstorming")).unwrap(), std::fs::canonicalize(store.join("brainstorming")).unwrap());
    click(cx, ("pack-agent", claude));
    assert_eq!(pack_told(cx, "the expert to be taken away"), (false, "已禁用 1 个链接".to_string()));
    until(cx, &shell, "the link to be gone", |_, cx| packs.read(cx).is_settled() && packs.read(cx).link("brainstorming", AgentType::ClaudeCode) == Some(PackLink::Off));
    assert!(!own.join("brainstorming").exists() && !own.join("brainstorming").is_symlink() && store.join("brainstorming/SKILL.md").is_file());

    // The science skills are another pack of the same store; the search narrows either.
    press(cx, "pack-science");
    until(cx, &shell, "the science skills", |_, cx| packs.read(cx).is_settled() && packs.read(cx).listed(cx).len() == 13);
    assert!(packs.update(cx, |packs, _| packs.pack() == Pack::Science && packs.selected().is_none()));
    let wanted = in_pack(cx)[3].id.clone();
    type_into(cx, "pack-search", &wanted);
    assert!(in_pack(cx).iter().any(|skill| skill.id == wanted) && in_pack(cx).len() < 13);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("pack-search", cx);
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
    })
    .unwrap();
    assert_eq!(in_pack(cx).len(), 13);

    // The user's own: none yet. A new one needs an id, and one that no pack of the application's has.
    press(cx, "pack-custom");
    until(cx, &shell, "the user's own skills", |_, cx| packs.read(cx).is_settled() && packs.read(cx).pack() == Pack::Custom);
    assert!(in_pack(cx).is_empty());
    press(cx, "pack-new");
    assert_eq!(packs.update(cx, |packs, _| packs.doing()), PackDoing::Drafting);
    press(cx, "pack-confirm");
    assert_eq!(packs.update(cx, |packs, _| packs.said()), Some((true, "请输入技能 ID".to_string())));
    type_into(cx, "pack-name", "brainstorming");
    press(cx, "pack-confirm");
    let refused = pack_told(cx, "the refusal of an id that is taken");
    assert!(refused.0 && refused.1.starts_with("保存技能失败") && refused.1.contains("built-in"), "{refused:?}");
    assert_eq!(packs.update(cx, |packs, _| packs.doing()), PackDoing::Drafting, "what was typed is still there to be put right");
    type_into(cx, "pack-name", "house-style");
    press(cx, "pack-confirm");
    until(cx, &shell, "the new skill", |_, cx| packs.read(cx).is_settled() && packs.read(cx).listed(cx).len() == 1 && packs.read(cx).text().is_some());
    assert_eq!(packs.update(cx, |packs, _| (packs.said(), packs.doing(), packs.selected().map(str::to_string))), (Some((false, "已创建自定义技能".to_string())), PackDoing::Reading, Some("house-style".to_string())));
    assert!(std::fs::read_to_string(store.join("house-style/SKILL.md")).unwrap().starts_with("---\nname: my-skill\n"));
    assert_eq!(in_pack(cx)[0].name, "my-skill", "it goes by the name its head gives it");

    // Changed and stored.
    press(cx, "pack-edit");
    assert_eq!(packs.update(cx, |packs, _| packs.doing()), PackDoing::Editing);
    let house = "---\nname: house-style\ndescription: How this house writes.\n---\n\n# House style\n\nShort sentences.\n";
    type_into(cx, "pack-text", house);
    press(cx, "pack-confirm");
    until(cx, &shell, "the change to be stored", |_, cx| packs.read(cx).is_settled() && packs.read(cx).text() == Some(house));
    assert_eq!(packs.update(cx, |packs, _| packs.said()), Some((false, "已更新自定义技能".to_string())));
    assert_eq!(std::fs::read_to_string(store.join("house-style/SKILL.md")).unwrap(), house);
    until(cx, &shell, "its new name", |_, cx| packs.read(cx).is_settled() && packs.read(cx).listed(cx)[0].name == "house-style");

    // Copied under another id: the copy is the one shown.
    press(cx, "pack-copy");
    assert_eq!(packs.update(cx, |packs, _| packs.doing()), PackDoing::Copying);
    press(cx, "pack-confirm");
    until(cx, &shell, "the copy", |_, cx| packs.read(cx).is_settled() && packs.read(cx).listed(cx).len() == 2 && packs.read(cx).text().is_some());
    assert_eq!(packs.update(cx, |packs, _| (packs.said(), packs.selected().map(str::to_string))), (Some((false, "已复制技能".to_string())), Some("house-style-copy".to_string())));
    assert_eq!(std::fs::read_to_string(store.join("house-style-copy/SKILL.md")).unwrap(), house);

    // Given to an agent and then removed: asked about first, and then gone from the store and from the agent.
    click(cx, ("pack-agent", claude));
    until(cx, &shell, "the copy to be given", |_, cx| packs.read(cx).is_settled() && packs.read(cx).link("house-style-copy", AgentType::ClaudeCode) == Some(PackLink::On));
    assert!(own.join("house-style-copy").is_symlink());
    press(cx, "pack-remove");
    assert!(packs.update(cx, |packs, _| packs.asks_to_remove()));
    cx.run_until_parked();
    assert!(store.join("house-style-copy").exists(), "asking removes nothing");
    press(cx, "pack-remove-confirm");
    until(cx, &shell, "the copy to go", |_, cx| packs.read(cx).is_settled() && packs.read(cx).listed(cx).len() == 1);
    assert_eq!(packs.update(cx, |packs, _| (packs.said(), packs.selected().map(str::to_string))), (Some((false, "已删除 1 个技能".to_string())), None));
    assert!(!store.join("house-style-copy").exists() && !own.join("house-style-copy").is_symlink() && store.join("house-style/SKILL.md").is_file());

    // Brought in from a directory: it keeps the directory's name. Claude Code
    // has a skill of its own by that name (a real directory, from above):
    // that is said, the skill is not given, and Claude Code's own is as it was.
    let elsewhere = sandbox.workspace.join("review");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("SKILL.md"), "---\nname: review\ndescription: The shared way to review.\n---\n\n# Review\n").unwrap();
    std::fs::write(elsewhere.join("checklist.md"), "- read it\n").unwrap();
    press(cx, "pack-import");
    assert_eq!(packs.update(cx, |packs, _| packs.doing()), PackDoing::Importing);
    press(cx, "pack-confirm");
    assert_eq!(packs.update(cx, |packs, _| packs.said()), Some((true, "请输入技能 ID".to_string())));
    type_into(cx, "pack-path", "/no/such/place");
    press(cx, "pack-confirm");
    let refused = pack_told(cx, "the refusal of a place that is not there");
    assert!(refused.0 && refused.1.starts_with("导入技能失败"), "{refused:?}");
    type_into(cx, "pack-path", elsewhere.to_str().unwrap());
    press(cx, "pack-confirm");
    until(cx, &shell, "the skill brought in", |_, cx| packs.read(cx).is_settled() && packs.read(cx).listed(cx).len() == 2 && packs.read(cx).text().is_some());
    assert_eq!(packs.update(cx, |packs, _| (packs.said(), packs.selected().map(str::to_string))), (Some((false, "已导入技能".to_string())), Some("review".to_string())));
    assert!(store.join("review/SKILL.md").is_file() && store.join("review/checklist.md").is_file());
    assert_eq!(packs.update(cx, |packs, _| packs.link("review", AgentType::ClaudeCode)), Some(PackLink::Blocked));
    click(cx, ("pack-agent", claude));
    let refused = pack_told(cx, "the refusal to write over the agent's own");
    assert!(refused.0 && refused.1.starts_with("应用更改失败") && refused.1.contains("real directory"), "{refused:?}");
    assert!(!own.join("review").is_symlink());
    assert_eq!(std::fs::read_to_string(own.join("review/SKILL.md")).unwrap(), rewritten);

    // ---- model providers: bound, changed while bound, and taken off again ---------

    // Claude Code's own settings, with things of the user's in them.
    std::fs::write(&claude_settings, r#"{"effortLevel":"high","env":{"KEEP":"1","ANTHROPIC_MODEL":"mine"}}"#).unwrap();
    let settings_now = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&claude_settings).unwrap()).unwrap();
    let setting_of = |agent: AgentType| runtime.block_on(agent_setting_service::get_by_agent_type(&core.state.db.conn, agent)).unwrap();
    let env_before = setting_of(AgentType::ClaudeCode).and_then(|setting| setting.env_json);
    shell.update(cx, |shell, cx| shell.show_settings(Section::Providers, cx));
    until(cx, &shell, "the providers again", |_, cx| providers.read(cx).is_settled());
    click(cx, ("provider-bind", 0));
    assert_eq!(provider_told(cx, "Claude Code to be bound"), (false, "Claude Code 已改用「网关」".to_string()));
    until(cx, &shell, "the binding to be seen", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers()[0].bound);
    // The address, the key and the models are in Claude Code's own settings, over what was there under those names; the rest is left.
    assert_eq!(settings_now(), serde_json::json!({
        "effortLevel": "high",
        "env": {
            "KEEP": "1",
            "ANTHROPIC_BASE_URL": "https://gateway.example/v1",
            "ANTHROPIC_AUTH_TOKEN": secret,
            "ANTHROPIC_MODEL": "gw/sonnet-5",
            "ANTHROPIC_DEFAULT_OPUS_MODEL": "gw/opus-5",
        }
    }));
    let bound = setting_of(AgentType::ClaudeCode).unwrap();
    assert_eq!(bound.model_provider_id, Some(gateway.id));
    assert!(bound.env_json.as_deref().is_some_and(|env| env.contains("gw/sonnet-5")));

    // Changed while bound (the key left as it is): what Claude Code has changes with it.
    click(cx, ("provider-edit", 0));
    assert_eq!(providers.update(cx, |providers, _| providers.form()), Some(ProviderForm::Edit(gateway.id)));
    type_into(cx, "provider-address", "https://gateway2.example/v1");
    type_at(cx, ("provider-claude", 0), "gw/sonnet-6");
    type_at(cx, ("provider-claude", 4), "");
    press(cx, "provider-save");
    assert_eq!(provider_told(cx, "the change to be stored"), (false, "供应商已更新。".to_string()));
    until(cx, &shell, "the change to be seen", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers()[0].address.ends_with("gateway2.example/v1"));
    let changed = stored_providers(cx).remove(0);
    assert_eq!(codeg_native::providers::summary(&changed.models).as_deref(), Some("main: gw/sonnet-6"));
    assert!(changed.bound && changed.key_masked == gateway.key_masked);
    assert_eq!(settings_now()["env"], serde_json::json!({
        "KEEP": "1",
        "ANTHROPIC_BASE_URL": "https://gateway2.example/v1",
        "ANTHROPIC_AUTH_TOKEN": secret,
        "ANTHROPIC_MODEL": "gw/sonnet-6",
    }));

    // One an agent is bound to is not removed: who uses it is said.
    click(cx, ("provider-remove", 0));
    assert_eq!(providers.update(cx, |providers, _| providers.asks_to_remove()), Some(gateway.id));
    press(cx, "provider-remove-confirm");
    assert_eq!(provider_told(cx, "the refusal to remove one in use"), (true, "Claude Code 正在使用该配置，请先解除关联后再删除。".to_string()));
    until(cx, &shell, "the list again", |_, cx| providers.read(cx).is_settled());
    assert_eq!(stored_providers(cx).len(), 3);

    // Taken off it: everything binding and the change put there is gone, from the settings and from what is stored; the rest is as it was.
    click(cx, ("provider-bind", 0));
    assert_eq!(provider_told(cx, "Claude Code to be taken off"), (false, "Claude Code 已不再使用模型供应商".to_string()));
    until(cx, &shell, "the unbinding to be seen", |_, cx| providers.read(cx).is_settled() && !providers.read(cx).providers()[0].bound);
    assert_eq!(settings_now(), serde_json::json!({ "effortLevel": "high", "env": { "KEEP": "1" } }));
    let unbound = setting_of(AgentType::ClaudeCode).unwrap();
    assert_eq!((unbound.model_provider_id, unbound.env_json), (None, env_before));

    // Gemini is bound in what is stored (its address and key go with it when it is started), and taken off again.
    click(cx, ("provider-bind", 1));
    assert_eq!(provider_told(cx, "Gemini to be bound"), (false, "Gemini CLI 已改用「Gemini 网关」".to_string()));
    let bound = setting_of(AgentType::Gemini).unwrap();
    assert_eq!(bound.model_provider_id, Some(all[1].id));
    assert!(bound.env_json.as_deref().is_some_and(|env| env.contains("gemini-3-pro")));
    until(cx, &shell, "Gemini's binding to be seen", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers()[1].bound);
    click(cx, ("provider-bind", 1));
    assert_eq!(provider_told(cx, "Gemini to be taken off"), (false, "Gemini CLI 已不再使用模型供应商".to_string()));
    let unbound = setting_of(AgentType::Gemini).unwrap();
    assert!(unbound.model_provider_id.is_none() && !unbound.env_json.unwrap_or_default().contains("gemini-3-pro"));
    // Codex keeps a provider in two files of its own. They hold a sign-in through ChatGPT and things of the user's.
    let codex_home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    let config_before = "approval_policy = \"on-request\"\n\n[projects.\"/work/app\"]\ntrust_level = \"trusted\"\n";
    std::fs::write(codex_home.join("config.toml"), config_before).unwrap();
    std::fs::write(codex_home.join("auth.json"), r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"id_token":"kept"}}"#).unwrap();
    let codex_config = || std::fs::read_to_string(codex_home.join("config.toml")).unwrap().parse::<toml::Table>().unwrap();
    let codex_auth = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(codex_home.join("auth.json")).unwrap()).unwrap();
    until(cx, &shell, "the list to settle before Codex", |_, cx| providers.read(cx).is_settled());
    click(cx, ("provider-bind", 2));
    assert_eq!(provider_told(cx, "Codex to be bound"), (false, "Codex CLI 已改用「Codex 网关」".to_string()));
    until(cx, &shell, "Codex's binding to be seen", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers()[2].bound);
    // Its config names the provider of the application's making, with the address; the model is the provider's; the rest is there.
    let bound = codex_config();
    assert_eq!((bound["model_provider"].as_str(), bound["model"].as_str(), bound["approval_policy"].as_str()), (Some("codeg"), Some("gpt-6-luna"), Some("on-request")));
    assert_eq!(bound["model_providers"]["codeg"]["base_url"].as_str(), Some("https://other.example/v1"));
    assert_eq!(bound["projects"]["/work/app"]["trust_level"].as_str(), Some("trusted"));
    // The key signs in, and not ChatGPT; the tokens of that sign-in are still there for when it does again.
    assert_eq!(codex_auth(), serde_json::json!({ "OPENAI_API_KEY": "another-key-000000", "tokens": { "id_token": "kept" } }));
    assert_eq!(setting_of(AgentType::Codex).unwrap().model_provider_id, Some(codex_provider));
    // Taken off: the provider is gone from both files, ChatGPT signs in again, and everything of the user's is as it was.
    click(cx, ("provider-bind", 2));
    assert_eq!(provider_told(cx, "Codex to be taken off"), (false, "Codex CLI 已不再使用模型供应商".to_string()));
    assert_eq!(codex_config(), config_before.parse::<toml::Table>().unwrap());
    assert_eq!(codex_auth(), serde_json::json!({ "auth_mode": "chatgpt", "OPENAI_API_KEY": null, "tokens": { "id_token": "kept" } }));
    let unbound = setting_of(AgentType::Codex).unwrap();
    assert!(unbound.model_provider_id.is_none() && !unbound.env_json.unwrap_or_default().contains("OPENAI"));
    until(cx, &shell, "Codex's unbinding to be seen", |_, cx| providers.read(cx).is_settled() && !providers.read(cx).providers()[2].bound);

    // Not in use any more, it is removed.
    until(cx, &shell, "the list to settle", |_, cx| providers.read(cx).is_settled());
    click(cx, ("provider-remove", 0));
    press(cx, "provider-remove-confirm");
    assert_eq!(provider_told(cx, "the provider to go"), (false, "供应商已删除。".to_string()));
    until(cx, &shell, "the list without it", |_, cx| providers.read(cx).is_settled() && providers.read(cx).providers().len() == 2);

    // ---- an agent's own config file ------------------------------------------------

    shell.update(cx, |shell, cx| shell.show_settings(Section::AgentConfig, cx));
    until(cx, &shell, "the config part of the page", |shell, _| shell.agent_config_view().is_some());
    let config = shell.update(cx, |shell, _| shell.agent_config_view()).unwrap();
    // Nothing is read until an agent is chosen. The agents offered are those whose file this page knows how to write.
    let offered = config.update(cx, |config, _| config.agents());
    assert!(offered.contains(&AgentType::ClaudeCode) && offered.contains(&AgentType::Codex) && !offered.contains(&fake) && !offered.contains(&AgentType::OpenCode), "{offered:?}");
    assert!(offered.contains(&AgentType::CodeBuddy) && offered.contains(&AgentType::DeepSeek), "{offered:?}");
    assert!(offered.contains(&AgentType::Cline) && offered.contains(&AgentType::OpenClaw), "{offered:?}");
    assert!(config.update(cx, |config, _| config.agent().is_none() && config.config().is_none()));
    let config_at = |agent: AgentType| offered.iter().position(|offered| *offered == agent).unwrap();
    let config_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| config.read(cx).is_settled() && config.read(cx).said().is_some());
        config.update(cx, |config, _| config.said()).unwrap()
    };
    // Claude Code's: the file as it is, as text.
    click(cx, ("agent-config", config_at(AgentType::ClaudeCode)));
    until(cx, &shell, "Claude Code's config", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some());
    assert_eq!(serde_json::from_str::<serde_json::Value>(&config.update(cx, |config, cx| config.typed(cx))).unwrap(), settings_now());
    assert!(config.update(cx, |config, _| config.config().unwrap().sandbox.is_none() && config.config().unwrap().path.as_deref().is_some_and(|path| path.ends_with(".claude/settings.json"))));
    // Text that is no JSON object is said to be none, and nothing is written.
    let before = settings_now();
    type_into(cx, "agent-config-text", "[1, 2]");
    press(cx, "agent-config-save");
    let refused = config.update(cx, |config, _| config.said()).unwrap();
    assert!(refused.0 && refused.1.starts_with("保存配置管理失败") && refused.1.contains("JSON object"), "{refused:?}");
    assert_eq!(settings_now(), before);
    // A value changed, a key taken out, a key added: the file is merged into, and what was taken out here is gone from it.
    type_into(cx, "agent-config-text", r#"{"effortLevel":"low","env":{},"theme":"dark"}"#);
    press(cx, "agent-config-save");
    assert_eq!(config_told(cx, "Claude Code's config to be written"), (false, "配置已保存".to_string()));
    assert_eq!(settings_now(), serde_json::json!({ "effortLevel": "low", "env": {}, "theme": "dark" }));
    until(cx, &shell, "the file read again", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some());
    assert_eq!(serde_json::from_str::<serde_json::Value>(&config.update(cx, |config, cx| config.typed(cx))).unwrap(), settings_now());

    // Codex's: its two switches, which the core merges into the file as it is on disk.
    click(cx, ("agent-config", config_at(AgentType::Codex)));
    until(cx, &shell, "Codex's config", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.sandbox.is_some()));
    let switches = |cx: &mut TestAppContext| config.update(cx, |config, _| config.config().and_then(|config| config.sandbox.clone())).unwrap();
    assert_eq!(switches(cx), AgentSandbox { approval: Some("on-request".into()), mode: None, network: false });
    click(cx, ("codex-approval", 3));
    until(cx, &shell, "Codex never to ask", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.sandbox.as_ref().is_some_and(|sandbox| sandbox.approval.as_deref() == Some("never"))));
    assert_eq!((codex_config()["approval_policy"].as_str(), codex_config()["projects"]["/work/app"]["trust_level"].as_str()), (Some("never"), Some("trusted")));
    click(cx, ("codex-mode", 2));
    until(cx, &shell, "a workspace Codex may write in", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.sandbox.as_ref().is_some_and(|sandbox| sandbox.mode.as_deref() == Some("workspace-write"))));
    press(cx, "codex-network");
    until(cx, &shell, "the network there", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.sandbox.as_ref().is_some_and(|sandbox| sandbox.network)));
    let written = codex_config();
    assert_eq!((written["sandbox_mode"].as_str(), written["sandbox_workspace_write"]["network_access"].as_bool()), (Some("workspace-write"), Some(true)));
    // Not set: the key is out of the file, and Codex does what it does by itself.
    click(cx, ("codex-approval", 0));
    until(cx, &shell, "Codex's own way of asking", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.sandbox.as_ref().is_some_and(|sandbox| sandbox.approval.is_none())));
    assert!(codex_config().get("approval_policy").is_none());
    // How it signs in: an id token and no access token is no sign-in.
    assert_eq!(config.update(cx, |config, _| config.config().unwrap().sign_in.clone()), Some(SignIn::Nobody));
    // Its four switches: each is set in the file as it is on disk, and nothing else of the file with it.
    let codex_switches = |cx: &mut TestAppContext| config.update(cx, |config, _| config.config().and_then(|config| config.switches)).unwrap();
    assert_eq!(codex_switches(cx), Switches::default());
    let before = codex_config();
    for (index, switch) in Switch::ALL.into_iter().enumerate() {
        click(cx, ("codex-switch", index));
        until(cx, &shell, "a switch to be on", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.switches.is_some_and(|switches| switches.get(switch))));
    }
    let written = codex_config();
    let features = written["features"].as_table().unwrap();
    assert_eq!(
        (features["responses_websockets_v2"].as_bool(), features["skills"].as_bool(), features["default_mode_request_user_input"].as_bool(), written["service_tier"].as_str()),
        (Some(true), Some(true), Some(true), Some("fast"))
    );
    let mut rest = written.clone();
    rest.remove("features");
    rest.remove("service_tier");
    assert_eq!(rest, before);
    // Off again: the keys are taken out, not written as false, and the file is what it was.
    for (index, switch) in Switch::ALL.into_iter().enumerate() {
        click(cx, ("codex-switch", index));
        until(cx, &shell, "a switch to be off", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.switches.is_some_and(|switches| !switches.get(switch))));
    }
    assert_eq!(codex_config(), before);
    // A ChatGPT sign-in asks OpenAI for a code: only the program does.
    press(cx, "codex-login");
    until(cx, &shell, "the sign-in to be refused", |_, cx| matches!(config.read(cx).login(), Some(Login::Failed(_))));
    assert_eq!(config.update(cx, |config, _| config.login().cloned()), Some(Login::Failed("this run does not sign agents in".into())));
    press(cx, "codex-login-retry");
    until(cx, &shell, "the sign-in to be refused again", |_, cx| matches!(config.read(cx).login(), Some(Login::Failed(_))));
    // What a sign-in hands over is kept by the core: auth.json as the web front end writes it,
    // and a key in Codex's environment that would send it elsewhere taken out.
    runtime.block_on(core.set_agent_env_var(AgentType::Codex, "OPENAI_API_KEY".into(), Some("sk-elsewhere-000".into()))).unwrap();
    let tokens = Tokens { id: "id-token-test".into(), access: "access-token-test".into(), refresh: "refresh-token-test".into(), account: Some("account-test".into()) };
    runtime.block_on(core.keep_codex_sign_in(tokens)).unwrap();
    let auth = codex_auth();
    assert_eq!((auth["auth_mode"].as_str(), &auth["OPENAI_API_KEY"]), (Some("chatgpt"), &serde_json::Value::Null));
    assert_eq!(auth["tokens"], serde_json::json!({ "id_token": "id-token-test", "access_token": "access-token-test", "refresh_token": "refresh-token-test", "account_id": "account-test" }));
    assert!(auth["last_refresh"].as_str().is_some_and(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok()));
    assert!(!runtime.block_on(core.agent_envs()).get(&AgentType::Codex).is_some_and(|env| env.contains_key("OPENAI_API_KEY")));
    assert_eq!(codex_config(), before);
    config.update(cx, |config, cx| config.reload(cx));
    until(cx, &shell, "Codex to be signed in", |_, cx| config.read(cx).config().is_some_and(|config| config.sign_in == Some(SignIn::ChatGpt)));
    // The file itself is written whole. What is no TOML the core refuses, and the file is as it was.
    let before = std::fs::read_to_string(codex_home.join("config.toml")).unwrap();
    type_into(cx, "agent-config-text", "model = ");
    press(cx, "agent-config-save");
    let refused = config_told(cx, "the refusal of what is no TOML");
    assert!(refused.0 && refused.1.contains("config.toml"), "{refused:?}");
    assert_eq!(std::fs::read_to_string(codex_home.join("config.toml")).unwrap(), before);
    type_into(cx, "agent-config-text", "model = \"gpt-6\"");
    press(cx, "agent-config-save");
    assert_eq!(config_told(cx, "Codex's config to be written"), (false, "配置已保存".to_string()));
    assert_eq!(codex_config(), "model = \"gpt-6\"".parse::<toml::Table>().unwrap());
    // Chosen again, it is put away.
    click(cx, ("agent-config", config_at(AgentType::Codex)));
    assert!(config.update(cx, |config, _| config.agent().is_none() && config.config().is_none()));

    // CodeBuddy and DeepSeek are set up through their environment: a form over the names they read.
    let env_of = |agent: AgentType| runtime.block_on(core.agent_envs()).remove(&agent).unwrap_or_default();
    runtime.block_on(core.set_agent_env_var(AgentType::CodeBuddy, "UNRELATED".into(), Some("kept".into()))).unwrap();
    click(cx, ("agent-config", config_at(AgentType::CodeBuddy)));
    until(cx, &shell, "CodeBuddy's form", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.env.is_some()));
    assert_eq!(config.update(cx, |config, _| config.region()), Region::Overseas);
    type_into(cx, "agent-form-key", "cb-key-000");
    click(cx, ("codebuddy-region", 1));
    press(cx, "agent-form-save");
    assert_eq!(config_told(cx, "CodeBuddy's key and build"), (false, "CodeBuddy 配置已保存".to_string()));
    let env = env_of(AgentType::CodeBuddy);
    assert_eq!((env.get("CODEBUDDY_API_KEY").map(String::as_str), env.get("CODEBUDDY_INTERNET_ENVIRONMENT").map(String::as_str), env.get("UNRELATED").map(String::as_str)), (Some("cb-key-000"), Some("internal"), Some("kept")));
    // A server of one's own needs an address that is one; then the build is no longer named.
    click(cx, ("codebuddy-region", 3));
    type_into(cx, "agent-form-address", "cb.example");
    press(cx, "agent-form-save");
    assert_eq!(config.update(cx, |config, _| config.said()), Some((true, "请输入合法的 http(s) 地址。".to_string())));
    type_into(cx, "agent-form-address", "https://cb.example/");
    press(cx, "agent-form-save");
    config_told(cx, "CodeBuddy's own server");
    let env = env_of(AgentType::CodeBuddy);
    assert_eq!((env.get("CODEBUDDY_BASE_URL").map(String::as_str), env.get("CODEBUDDY_INTERNET_ENVIRONMENT")), (Some("https://cb.example"), None));
    until(cx, &shell, "the form read again", |_, cx| config.read(cx).is_settled() && config.read(cx).region() == Region::OwnServer);
    // Back overseas with no key: neither name is left, not even empty.
    click(cx, ("codebuddy-region", 0));
    type_into(cx, "agent-form-key", " ");
    press(cx, "agent-form-save");
    config_told(cx, "CodeBuddy overseas");
    assert_eq!(env_of(AgentType::CodeBuddy).into_iter().collect::<Vec<_>>(), [("UNRELATED".to_string(), "kept".to_string())]);
    // DeepSeek: the endpoint first; one with a query is refused, as the adapter would mangle it.
    runtime.block_on(core.set_agent_env_var(AgentType::DeepSeek, "DEEPSEEK_ACP_PROVIDER".into(), Some("https://api.deepseek.com".into()))).unwrap();
    click(cx, ("agent-config", config_at(AgentType::DeepSeek)));
    until(cx, &shell, "DeepSeek's form", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::DeepSeek) && config.read(cx).config().is_some_and(|config| config.env.is_some()));
    type_into(cx, "agent-form-address", "https://gw.example/v1?api-version=1");
    press(cx, "agent-form-save");
    assert!(config.update(cx, |config, _| config.said()).is_some_and(|(failed, said)| failed && said.starts_with("请填写完整的 http(s) 地址")));
    type_into(cx, "agent-form-address", "https://gw.example/v1/");
    type_into(cx, "agent-form-key", "ds-key-000");
    press(cx, "agent-form-save");
    assert_eq!(config_told(cx, "DeepSeek's key and endpoint"), (false, "配置已保存".to_string()));
    let env = env_of(AgentType::DeepSeek);
    assert_eq!((env.get("DEEPSEEK_BASE_URL").map(String::as_str), env.get("DEEPSEEK_API_KEY").map(String::as_str), env.get("DEEPSEEK_ACP_PROVIDER")), (Some("https://gw.example/v1"), Some("ds-key-000"), None));
    // Its list of models: the agent's own while none is stored, pinned with one more, refused when wrong, and the agent's own again.
    let dsh = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".dsh/settings.yaml");
    std::fs::create_dir_all(dsh.parent().unwrap()).unwrap();
    std::fs::write(&dsh, "# the harness's own\nllm-deepseek:\n  baseURL: https://gw.example/v1\n").unwrap();
    let models = config.update(cx, |config, _| config.deepseek_models());
    config.update(cx, |config, cx| config.reload(cx));
    until(cx, &shell, "DeepSeek's list of models", |_, cx| config.read(cx).is_settled() && models.read(cx).read().is_some_and(|read| read.exists));
    let models_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !models.read(cx).is_busy() && models.read(cx).said().is_some() && config.read(cx).is_settled());
        models.update(cx, |models, _| models.said()).unwrap()
    };
    let can_save = |cx: &mut TestAppContext| models.update(cx, |models, cx| models.can_save(cx));
    let own = models.update(cx, |models, _| models.read().unwrap().models.len());
    assert!(own >= 1 && models.update(cx, |models, _| !models.read().unwrap().configured));
    assert!(can_save(cx), "the agent's own list can be pinned");
    // A row with no id: said, and nothing to save.
    press(cx, "deepseek-model-add");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("deepseek-models-issue").is_some());
    })
    .unwrap();
    assert!(!can_save(cx));
    type_at(cx, ("deepseek-model-id", own), "my-model");
    type_at(cx, ("deepseek-model-name", own), "My model");
    type_at(cx, ("deepseek-model-context", own), "128000");
    // Images on, with a limit of nought: refused.
    click(cx, ("deepseek-model-more", own));
    click(cx, ("deepseek-model-images", own));
    type_at(cx, ("deepseek-model-bytes", own), "0");
    assert!(!can_save(cx));
    type_at(cx, ("deepseek-model-bytes", own), "2097152");
    assert!(can_save(cx));
    press(cx, "deepseek-models-save");
    assert_eq!(models_told(cx, "DeepSeek's list saved"), (false, "模型列表已保存".to_string()));
    let yaml = std::fs::read_to_string(&dsh).unwrap();
    assert!(yaml.contains("# the harness's own") && yaml.contains("baseURL: https://gw.example/v1") && yaml.contains("my-model") && yaml.contains("2097152"), "{yaml}");
    let read = models.update(cx, |models, _| models.read().cloned().unwrap());
    assert!(read.configured && read.invalid.is_none() && read.models.len() == own + 1);
    assert_eq!(read.models[own].input_modalities.as_deref(), Some(&["text".to_string(), "image".to_string()][..]));
    // Read again it is as stored: nothing to save; two of one id: said.
    assert!(!can_save(cx));
    type_at(cx, ("deepseek-model-id", own), "deepseek-flash");
    assert!(!can_save(cx));
    // Only one model, not the one sessions start on: both said.
    type_at(cx, ("deepseek-model-id", own), "my-model");
    for _ in 0..own {
        click(cx, ("deepseek-model-remove", 0));
    }
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("deepseek-models-launch-missing").is_some() && window.try_find("deepseek-models-issue").is_none());
    })
    .unwrap();
    // The agent's own again: the key taken out, the rest of the document kept.
    press(cx, "deepseek-models-restore");
    assert_eq!(models_told(cx, "DeepSeek's own list again"), (false, "已改用代理内置模型列表".to_string()));
    let yaml = std::fs::read_to_string(&dsh).unwrap();
    assert!(!yaml.contains("my-model") && yaml.contains("# the harness's own") && yaml.contains("baseURL"), "{yaml}");
    assert!(models.update(cx, |models, _| !models.read().unwrap().configured && models.read().unwrap().models.len() == own));
    click(cx, ("agent-config", config_at(AgentType::DeepSeek)));

    // Grok: its settings merged into its own file, its key and how it signs in in its environment.
    click(cx, ("agent-config", config_at(AgentType::Grok)));
    until(cx, &shell, "Grok's config", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.grok.is_some()));
    // Where Grok keeps it: under the home directory (the test's), as `GROK_HOME` is not set.
    let grok_file = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".grok/config.toml");
    std::fs::create_dir_all(grok_file.parent().unwrap()).unwrap();
    std::fs::write(&grok_file, "# mine\n[cli]\nauto_update = true # keep me\n").unwrap();
    config.update(cx, |config, cx| config.reload(cx));
    until(cx, &shell, "Grok's file read", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.text.contains("# mine")));
    let grok = config.update(cx, |config, _| config.grok_form());
    let grok_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !grok.read(cx).is_busy() && grok.read(cx).said().is_some());
        grok.update(cx, |grok, _| grok.said()).unwrap()
    };
    assert_eq!(grok.update(cx, |grok, _| grok.auth()), GrokAuth::Account);
    click(cx, ("grok-permission", 2));
    click(cx, ("grok-effort", 3));
    // An endpoint of one's own: a block of its own in the file, made the default.
    click(cx, ("grok-auth", 2));
    type_into(cx, "grok-model", "my-grok");
    type_into(cx, "grok-address", "https://gw.example/v1");
    type_into(cx, "grok-model-key", "gk-test-000");
    type_into(cx, "grok-context", "131072");
    click(cx, ("grok-backend", 1));
    type_into(cx, "grok-compact", "70");
    press(cx, "grok-save");
    assert_eq!(grok_told(cx, "Grok's settings to be written"), (false, "Grok 配置已保存".to_string()));
    let written = std::fs::read_to_string(&grok_file).unwrap();
    assert!(written.contains("# mine") && written.contains("# keep me"), "{written}");
    let table: toml::Table = written.parse().unwrap();
    assert_eq!((table["ui"]["permission_mode"].as_str(), table["models"]["default_reasoning_effort"].as_str(), table["models"]["default"].as_str()), (Some("acceptEdits"), Some("high"), Some("my-grok")));
    let block = &table["model"]["my-grok"];
    assert_eq!((block["base_url"].as_str(), block["api_key"].as_str(), block["api_backend"].as_str(), block["context_window"].as_integer()), (Some("https://gw.example/v1"), Some("gk-test-000"), Some("chat_completions"), Some(131072)));
    assert_eq!((table["session"]["auto_compact_threshold_percent"].as_integer(), table["cli"]["auto_update"].as_bool()), (Some(70), Some(true)));
    assert_eq!(env_of(AgentType::Grok).get("GROK_AUTH_MODE").map(String::as_str), Some("custom"));
    // A key of its own: in the environment, and the endpoint's block gone from the file.
    until(cx, &shell, "Grok read again", |_, cx| config.read(cx).is_settled() && grok.read(cx).auth() == GrokAuth::Endpoint);
    click(cx, ("grok-auth", 1));
    type_into(cx, "grok-key", "xai-test-000");
    press(cx, "grok-save");
    grok_told(cx, "Grok's key");
    let env = env_of(AgentType::Grok);
    assert_eq!((env.get("GROK_AUTH_MODE").map(String::as_str), env.get("XAI_API_KEY").map(String::as_str)), (Some("api_key"), Some("xai-test-000")));
    let table: toml::Table = std::fs::read_to_string(&grok_file).unwrap().parse().unwrap();
    assert!(table.get("model").is_none_or(|models| models.get("my-grok").is_none()) && table["models"].get("default").is_none(), "{table:?}");
    assert_eq!(table["ui"]["permission_mode"].as_str(), Some("acceptEdits"));
    // The account: the key goes, as it would win over the account.
    until(cx, &shell, "Grok read again", |_, cx| config.read(cx).is_settled() && grok.read(cx).auth() == GrokAuth::ApiKey);
    click(cx, ("grok-auth", 0));
    click(cx, ("grok-permission", 0));
    press(cx, "grok-save");
    grok_told(cx, "Grok on the account");
    let env = env_of(AgentType::Grok);
    assert_eq!((env.get("GROK_AUTH_MODE").map(String::as_str), env.get("XAI_API_KEY")), (Some("subscription"), None));
    let table: toml::Table = std::fs::read_to_string(&grok_file).unwrap().parse().unwrap();
    assert!(table.get("ui").is_none_or(|ui| ui.get("permission_mode").is_none()), "{table:?}");

    // Cursor: its sandbox and rules, and nothing else of its file.
    click(cx, ("agent-config", config_at(AgentType::Cursor)));
    until(cx, &shell, "Cursor's config", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::Cursor) && config.read(cx).config().is_some_and(|config| config.cursor.is_some()));
    // Where Cursor keeps it: under the config directory the test named.
    let cursor_file = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap()).join("cursor/cli-config.json");
    std::fs::create_dir_all(cursor_file.parent().unwrap()).unwrap();
    std::fs::write(&cursor_file, r#"{"version":1,"editor":{"vimMode":true},"permissions":{"allow":["Shell(ls)"],"deny":[]}}"#).unwrap();
    config.update(cx, |config, cx| config.reload(cx));
    until(cx, &shell, "Cursor's file read", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.cursor.as_ref().is_some_and(|cursor| cursor.permissions_allow.len() == 1)));
    let cursor = config.update(cx, |config, _| config.cursor_form());
    let cursor_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !cursor.read(cx).is_busy() && cursor.read(cx).said().is_some());
        cursor.update(cx, |cursor, _| cursor.said()).unwrap()
    };
    click(cx, ("cursor-sandbox", 1));
    type_into(cx, "cursor-allow", "Shell(ls)\n\nRead(src/**)");
    type_into(cx, "cursor-deny", "Shell(rm)");
    press(cx, "cursor-save");
    assert_eq!(cursor_told(cx, "Cursor's rules to be written"), (false, "Cursor 配置已保存".to_string()));
    let cursor_json = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&cursor_file).unwrap()).unwrap();
    assert_eq!(
        cursor_json(),
        serde_json::json!({ "version": 1, "editor": { "vimMode": true }, "sandbox": { "mode": "enabled" }, "permissions": { "allow": ["Shell(ls)", "Read(src/**)"], "deny": ["Shell(rm)"] } })
    );
    // The sandbox as the CLI decides: its key taken out.
    until(cx, &shell, "Cursor read again", |_, cx| config.read(cx).is_settled());
    click(cx, ("cursor-sandbox", 0));
    press(cx, "cursor-save");
    cursor_told(cx, "Cursor's sandbox left to the CLI");
    assert!(cursor_json()["sandbox"].get("mode").is_none());
    click(cx, ("agent-config", config_at(AgentType::Cursor)));

    // Kimi Code: a provider and a model of the application's in its file, and the token `kimi acp` wants.
    let kimi_home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".kimi-code");
    let endpoint = kimi_endpoint("sk-kimi-test-000", &["kimi-k2", "kimi-k2-turbo"]);
    click(cx, ("agent-config", config_at(AgentType::KimiCode)));
    until(cx, &shell, "Kimi's form", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::KimiCode) && config.read(cx).config().is_some_and(|config| config.kimi.is_some()));
    let kimi = config.update(cx, |config, _| config.kimi_form());
    let kimi_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !kimi.read(cx).is_busy() && kimi.read(cx).said().is_some());
        kimi.update(cx, |kimi, _| kimi.said()).unwrap()
    };
    // Nothing filled in: what is missing is said, and nothing is written.
    press(cx, "kimi-save");
    assert_eq!(kimi.update(cx, |kimi, _| kimi.said()), Some((true, "请先修正标红的字段".to_string())));
    assert!(!kimi_home.join("config.toml").exists());
    // Kimi's own provider at an endpoint of one's own; what the key may use is asked of it.
    click(cx, ("kimi-region", 2));
    type_into(cx, "kimi-address", &format!("{endpoint}/v1"));
    type_into(cx, "kimi-key", "sk-kimi-test-000");
    press(cx, "kimi-list-models");
    until(cx, &shell, "the endpoint's models", |_, cx| !kimi.read(cx).is_busy() && kimi.read(cx).probe().is_some());
    assert_eq!(kimi.update(cx, |kimi, _| kimi.probe().unwrap().models.clone()), Ok(vec!["kimi-k2".to_string(), "kimi-k2-turbo".to_string()]));
    click(cx, ("kimi-model-pick", 1));
    type_into(cx, "kimi-context", "131072");
    press(cx, "kimi-reasoning");
    click(cx, ("kimi-effort", 1));
    click(cx, ("kimi-effort", 3));
    click(cx, ("kimi-default-effort", 2));
    press(cx, "kimi-save");
    assert_eq!(kimi_told(cx, "Kimi's provider to be written"), (false, "Kimi Code 配置已保存".to_string()));
    let table: toml::Table = std::fs::read_to_string(kimi_home.join("config.toml")).unwrap().parse().unwrap();
    let (provider, model) = (&table["providers"]["codeg"], &table["models"]["codeg-managed"]);
    assert_eq!((provider["type"].as_str(), provider["base_url"].as_str(), provider["api_key"].as_str()), (Some("kimi"), Some(format!("{endpoint}/v1").as_str()), Some("sk-kimi-test-000")));
    assert_eq!((model["model"].as_str(), model["max_context_size"].as_integer(), model["default_effort"].as_str()), (Some("kimi-k2-turbo"), Some(131072), Some("high")));
    assert_eq!(model["support_efforts"].as_array().unwrap().iter().filter_map(|effort| effort.as_str()).collect::<Vec<_>>(), ["low", "high"]);
    assert!(kimi_home.join("credentials/kimi-code.json").exists(), "the token kimi acp wants is seeded");
    // Read back as written.
    until(cx, &shell, "Kimi read again", |_, cx| config.read(cx).is_settled() && config.read(cx).config().is_some_and(|config| config.kimi.as_ref().is_some_and(|kimi| kimi.has_managed_block)));
    assert_eq!(kimi.update(cx, |kimi, cx| kimi.draft(cx).model), "kimi-k2-turbo");
    // A Kimi account instead: the application's block and its token go.
    click(cx, ("kimi-mode", 1));
    press(cx, "kimi-save");
    kimi_told(cx, "Kimi on its account");
    let table: toml::Table = std::fs::read_to_string(kimi_home.join("config.toml")).unwrap_or_default().parse().unwrap();
    assert!(table.get("providers").is_none_or(|providers| providers.get("codeg").is_none()), "{table:?}");
    assert!(!kimi_home.join("credentials/kimi-code.json").exists());
    click(cx, ("agent-config", config_at(AgentType::KimiCode)));

    // Pi: its provider, model, level and key in its own files; a provider of one's own and what its model reasons at.
    let pi_dir = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".pi/agent");
    let pi_json = |name: &str| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(pi_dir.join(name)).unwrap_or_default()).unwrap_or_default();
    std::fs::create_dir_all(&pi_dir).unwrap();
    std::fs::write(pi_dir.join("trust.json"), r#"{"/work/a": true, "/work/b": false, "/work/c": null}"#).unwrap();
    click(cx, ("agent-config", config_at(AgentType::Pi)));
    until(cx, &shell, "Pi's form", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::Pi) && config.read(cx).config().is_some_and(|config| config.pi.is_some()));
    let pi = config.update(cx, |config, _| config.pi_form());
    // What pi was told to trust, listed; a decision taken back.
    until(cx, &shell, "Pi's trust list", |_, cx| pi.read(cx).trust().is_some());
    assert_eq!(pi.update(cx, |pi, _| pi.trust().cloned()), Some(Ok(vec![("/work/a".to_string(), true), ("/work/b".to_string(), false)])));
    click(cx, ("pi-trust-revoke", 0));
    until(cx, &shell, "the decision taken back", |_, cx| pi.read(cx).trust().is_some_and(|trust| trust.as_ref().is_ok_and(|entries| entries.len() == 1)));
    assert_eq!(pi_json("trust.json").get("/work/a"), None);
    // Whether pi is there, and what it says of its models, is asked of pi itself: a test runs neither.
    assert!(pi.update(cx, |pi, _| pi.binary().is_some_and(|binary| binary.as_ref().is_err_and(|why| why.contains("is not installed")))));
    assert!(pi.update(cx, |pi, _| pi.models_told().is_some_and(|told| told.is_err())));
    // Nor does it install pi.
    press(cx, "pi-binary-install");
    until(cx, &shell, "the install to be refused", |_, cx| pi.read(cx).said().is_some());
    assert!(pi.update(cx, |pi, _| pi.said()).is_some_and(|(failed, said)| failed && said.starts_with("pi 安装失败")));
    let pi_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !pi.read(cx).is_busy() && pi.read(cx).said().is_some());
        pi.update(cx, |pi, _| pi.said()).unwrap()
    };
    let pi_provider = |cx: &mut TestAppContext, provider: PiProvider| {
        cx.update_window(window, |_, window, cx| pi.update(cx, |pi, cx| pi.set_provider(provider, window, cx))).unwrap();
    };
    press(cx, "pi-save");
    assert_eq!(pi.update(cx, |pi, _| pi.said()), Some((true, "提供方和模型为必填".to_string())));
    // One of pi's own providers.
    pi_provider(cx, PiProvider::Named("openai".into()));
    type_into(cx, "pi-model", "gpt-6");
    type_into(cx, "pi-key", "sk-pi-test-000");
    click(cx, ("pi-level", 4));
    press(cx, "pi-save");
    assert_eq!(pi_told(cx, "Pi's provider to be written"), (false, "Pi 配置已保存".to_string()));
    let settings = pi_json("settings.json");
    assert_eq!((settings["defaultProvider"].as_str(), settings["defaultModel"].as_str(), settings["defaultThinkingLevel"].as_str()), (Some("openai"), Some("gpt-6"), Some("medium")));
    assert_eq!(pi_json("auth.json")["openai"]["key"].as_str(), Some("sk-pi-test-000"));
    // A provider of one's own, whose model reasons at two levels, one sent as Google-style text.
    until(cx, &shell, "Pi read again", |_, cx| config.read(cx).is_settled() && !pi.read(cx).is_busy());
    pi_provider(cx, PiProvider::Own);
    type_into(cx, "pi-own-id", "gw");
    type_into(cx, "pi-address", "https://gw.example/v1");
    click(cx, ("pi-api", 1));
    type_into(cx, "pi-model", "gw-model");
    press(cx, "pi-reasoning");
    press(cx, "pi-save");
    assert_eq!(pi.update(cx, |pi, _| pi.said()), Some((true, "至少选一个档位——一个都不选时 pi 只会退回 Off。".to_string())));
    click(cx, ("pi-offer", 2));
    click(cx, ("pi-offer", 4));
    type_at(cx, ("pi-wire", 2), "LOW");
    click(cx, ("pi-level", 2));
    press(cx, "pi-save");
    assert_eq!(pi_told(cx, "Pi's own provider to be written"), (false, "Pi 配置已保存".to_string()));
    let provider = &pi_json("models.json")["providers"]["gw"];
    assert_eq!((provider["baseUrl"].as_str(), provider["api"].as_str()), (Some("https://gw.example/v1"), Some("openai-responses")));
    let model = provider["models"].as_array().unwrap().iter().find(|model| model["id"] == "gw-model").unwrap();
    assert_eq!(model["reasoning"].as_bool(), Some(true));
    assert_eq!(model["thinkingLevelMap"], serde_json::json!({ "off": null, "minimal": null, "low": "LOW", "medium": null, "xhigh": null, "max": null }));
    assert_eq!(pi_json("settings.json")["defaultThinkingLevel"].as_str(), Some("high"));
    // Read back as written.
    until(cx, &shell, "Pi's own provider read again", |_, cx| config.read(cx).is_settled() && pi.read(cx).provider() == &PiProvider::Named("gw".into()));
    assert_eq!(pi.update(cx, |pi, _| pi.reasoning().clone()), PiReasoning { enabled: true, levels: vec!["low".into(), "high".into()], wire: [("low".to_string(), "LOW".to_string())].into_iter().collect() });
    // Which pi runs: a command of one's own, which must be a whole path; asking it its version runs it, which a test does not.
    press(cx, "pi-runtime-custom");
    type_into(cx, "pi-command", "bin/pi");
    press(cx, "pi-runtime-save");
    assert_eq!(pi.update(cx, |pi, _| pi.said()), Some((true, "请使用 Pi 命令的绝对路径或 PATH 中的命令名。".to_string())));
    type_into(cx, "pi-command", "/opt/pi/bin/pi");
    type_into(cx, "pi-agent-dir", "~/.pi-alt");
    press(cx, "pi-check-command");
    until(cx, &shell, "the check to be refused", |_, cx| !pi.read(cx).is_busy() && pi.read(cx).checked().is_some());
    assert!(pi.update(cx, |pi, _| pi.checked().unwrap().as_ref().is_err_and(|why| why.contains("is not installed"))));
    press(cx, "pi-runtime-save");
    assert_eq!(pi_told(cx, "Pi's runtime"), (false, "Pi 运行时已保存".to_string()));
    let env = env_of(AgentType::Pi);
    assert_eq!((env.get("PI_ACP_PI_COMMAND").map(String::as_str), env.get("PI_CODING_AGENT_DIR").map(String::as_str)), (Some("/opt/pi/bin/pi"), Some("~/.pi-alt")));
    until(cx, &shell, "Pi read again", |_, cx| config.read(cx).is_settled() && !pi.read(cx).is_busy());
    press(cx, "pi-runtime-default");
    press(cx, "pi-runtime-save");
    pi_told(cx, "Pi's own runtime again");
    let env = env_of(AgentType::Pi);
    assert!(!env.contains_key("PI_ACP_PI_COMMAND") && !env.contains_key("PI_CODING_AGENT_DIR"), "{env:?}");
    click(cx, ("agent-config", config_at(AgentType::Pi)));

    // Antigravity: its sign-in method and only that method's credentials, and the method written where its server reads it.
    click(cx, ("agent-config", config_at(AgentType::Antigravity)));
    until(cx, &shell, "Antigravity's form", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::Antigravity));
    let agy = config.update(cx, |config, _| config.antigravity_form());
    let agy_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !agy.read(cx).is_busy() && agy.read(cx).said().is_some());
        agy.update(cx, |agy, _| agy.said()).unwrap()
    };
    assert_eq!(agy.update(cx, |agy, _| agy.method()), "oauth-personal");
    click(cx, ("agy-method", 2));
    type_into(cx, "agy-gemini-key", "AIza-test-000");
    press(cx, "agy-save");
    assert_eq!(agy_told(cx, "Antigravity's key"), (false, "已保存 Antigravity 配置".to_string()));
    let env = env_of(AgentType::Antigravity);
    assert_eq!((env.get("AGY_AUTH_METHOD").map(String::as_str), env.get("GEMINI_API_KEY").map(String::as_str)), (Some("gemini-api-key"), Some("AIza-test-000")));
    let agy_settings = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".gemini/antigravity-acp/settings.json");
    let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agy_settings).expect("Antigravity's settings written")).unwrap();
    assert_eq!(written["auth"]["type"].as_str(), Some("gemini-api-key"));
    // Gemini Enterprise wants a project and a location: said while they are missing.
    until(cx, &shell, "Antigravity read again", |_, cx| config.read(cx).is_settled() && !agy.read(cx).is_busy());
    click(cx, ("agy-method", 1));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("agy-incomplete").is_some());
    })
    .unwrap();
    type_into(cx, "agy-project", "my-project");
    type_into(cx, "agy-location", "global");
    press(cx, "agy-save");
    agy_told(cx, "Antigravity's enterprise sign-in");
    let env = env_of(AgentType::Antigravity);
    assert_eq!((env.get("AGY_AUTH_METHOD").map(String::as_str), env.get("GOOGLE_CLOUD_PROJECT").map(String::as_str), env.get("GEMINI_API_KEY")), (Some("oauth-business"), Some("my-project"), None));
    // Signing in without a browser starts the agent and reaches Google; looking in the system's temporary directory reaches outside the test: neither is done.
    until(cx, &shell, "Antigravity read again", |_, cx| config.read(cx).is_settled() && !agy.read(cx).is_busy());
    press(cx, "agy-login-start");
    until(cx, &shell, "the sign-in to be refused", |_, cx| matches!(agy.read(cx).login(), Some(AgyLogin::Failed(_))));
    press(cx, "agy-temp-scan");
    until(cx, &shell, "the scan to be refused", |_, cx| agy.read(cx).scan().is_some());
    assert!(agy.update(cx, |agy, _| agy.scan().is_some_and(|scan| scan.is_err())));
    // Signing out goes through the installed Antigravity, which the test has not: said so.
    press(cx, "agy-sign-out");
    press(cx, "agy-sign-out-confirm");
    let signed_out = agy_told(cx, "Antigravity's sign-out");
    assert!(signed_out.0 && signed_out.1.starts_with("退出登录失败") && signed_out.1.contains("not installed"), "{signed_out:?}");
    click(cx, ("agent-config", config_at(AgentType::Antigravity)));

    // Hermes: a provider's key into its .env, the provider and model into its config.yaml.
    let hermes_home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".hermes");
    let hermes_yaml = || std::fs::read_to_string(hermes_home.join("config.yaml")).unwrap_or_default();
    let hermes_env = || std::fs::read_to_string(hermes_home.join(".env")).unwrap_or_default();
    click(cx, ("agent-config", config_at(AgentType::Hermes)));
    until(cx, &shell, "Hermes's form", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::Hermes) && config.read(cx).config().is_some_and(|config| config.hermes.is_some()));
    let hermes = config.update(cx, |config, _| config.hermes_form());
    let hermes_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !hermes.read(cx).is_busy() && hermes.read(cx).said().is_some());
        hermes.update(cx, |hermes, _| hermes.said()).unwrap()
    };
    assert_eq!(hermes.update(cx, |hermes, _| hermes.provider().to_string()), "openrouter");
    type_into(cx, "hermes-key", "sk-or-test-000");
    type_into(cx, "hermes-model", "anthropic/claude-sonnet-5");
    press(cx, "hermes-save");
    assert_eq!(hermes_told(cx, "Hermes's provider"), (false, "配置已保存".to_string()));
    assert!(hermes_env().contains("sk-or-test-000"), "the key is in .env");
    let yaml = hermes_yaml();
    assert!(yaml.contains("provider: openrouter") && yaml.contains("anthropic/claude-sonnet-5"), "{yaml}");
    // A custom endpoint: its address and key in config.yaml; the key of before is not wiped from .env.
    until(cx, &shell, "Hermes read again", |_, cx| config.read(cx).is_settled() && !hermes.read(cx).is_busy());
    // Another provider: the key typed for OpenRouter is not carried into it; back on OpenRouter, it is shown again.
    cx.update_window(window, |_, window, cx| hermes.update(cx, |hermes, cx| hermes.set_provider("custom", window, cx))).unwrap();
    assert_eq!(hermes.update(cx, |hermes, cx| hermes.key(cx)), "");
    cx.update_window(window, |_, window, cx| hermes.update(cx, |hermes, cx| hermes.set_provider("openrouter", window, cx))).unwrap();
    assert_eq!(hermes.update(cx, |hermes, cx| hermes.key(cx)), "sk-or-test-000");
    cx.update_window(window, |_, window, cx| hermes.update(cx, |hermes, cx| hermes.set_provider("custom", window, cx))).unwrap();
    type_into(cx, "hermes-address", "http://127.0.0.1:1234/v1");
    type_into(cx, "hermes-key", "sk-custom-test-000");
    type_into(cx, "hermes-model", "local-model");
    press(cx, "hermes-save");
    hermes_told(cx, "Hermes's custom endpoint");
    let yaml = hermes_yaml();
    assert!(yaml.contains("provider: custom") && yaml.contains("http://127.0.0.1:1234/v1") && yaml.contains("local-model"), "{yaml}");
    assert!(hermes_env().contains("sk-or-test-000"));
    // config.yaml written whole, as typed.
    until(cx, &shell, "Hermes read again", |_, cx| config.read(cx).is_settled() && !hermes.read(cx).is_busy());
    type_into(cx, "hermes-raw", "model:\n  provider: openrouter\n  default: written-whole\n");
    press(cx, "hermes-raw-save");
    hermes_told(cx, "Hermes's config.yaml whole");
    assert!(hermes_yaml().contains("default: written-whole"), "{}", hermes_yaml());
    click(cx, ("agent-config", config_at(AgentType::Hermes)));

    // Cline: the provider it uses, its key, model and address into its providers.json; the other providers kept.
    let cline_store = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".cline/data/settings/providers.json");
    std::fs::create_dir_all(cline_store.parent().unwrap()).unwrap();
    let before = serde_json::json!({"version": 1, "lastUsedProvider": "anthropic", "providers": {
        "anthropic": {"settings": {"provider": "anthropic", "apiKey": "sk-ant-test-000", "model": "claude-sonnet-5-5"}, "tokenSource": "manual"},
        "cline": {"settings": {"provider": "cline", "auth": {"accessToken": "tok-test-000"}}, "tokenSource": "oauth"}
    }});
    std::fs::write(&cline_store, serde_json::to_string_pretty(&before).unwrap()).unwrap();
    let cline_file = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&cline_store).unwrap()).unwrap();
    click(cx, ("agent-config", config_at(AgentType::Cline)));
    until(cx, &shell, "Cline's form", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::Cline) && config.read(cx).config().is_some_and(|config| config.cline.is_some()));
    let cline = config.update(cx, |config, _| config.cline_form());
    let cline_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !cline.read(cx).is_busy() && cline.read(cx).said().is_some());
        cline.update(cx, |cline, _| cline.said()).unwrap()
    };
    let cline_provider = |cx: &mut TestAppContext, provider: &str| {
        cx.update_window(window, |_, window, cx| cline.update(cx, |cline, cx| cline.set_provider(provider, window, cx))).unwrap();
    };
    let cline_key = |cx: &mut TestAppContext| cline.update(cx, |cline, cx| cline.key(cx));
    assert_eq!((cline.update(cx, |cline, _| cline.provider().to_string()), cline_key(cx)), ("anthropic".to_string(), "sk-ant-test-000".to_string()));
    // Another provider: Anthropic's key is not carried into it.
    cline_provider(cx, "openrouter");
    assert_eq!(cline_key(cx), "");
    type_into(cx, "cline-key", "sk-or-test-000");
    type_into(cx, "cline-model", "anthropic/claude-sonnet-5");
    type_into(cx, "cline-address", "https://openrouter.ai/api/v1");
    press(cx, "cline-save");
    assert_eq!(cline_told(cx, "Cline's provider"), (false, "Cline 配置已保存".to_string()));
    let written = cline_file();
    assert_eq!(written["lastUsedProvider"], "openrouter");
    assert_eq!(written["providers"]["openrouter"]["settings"]["apiKey"], "sk-or-test-000");
    assert_eq!(written["providers"]["openrouter"]["settings"]["baseUrl"], "https://openrouter.ai/api/v1");
    assert_eq!(written["providers"]["anthropic"]["settings"]["apiKey"], "sk-ant-test-000", "the other provider is kept");
    assert_eq!(written["providers"]["cline"]["settings"]["auth"]["accessToken"], "tok-test-000", "and a sign-in's token");
    // Read again, on OpenRouter; Anthropic chosen again shows its key from the store.
    until(cx, &shell, "Cline read again", |_, cx| config.read(cx).is_settled() && !cline.read(cx).is_busy());
    assert_eq!((cline.update(cx, |cline, _| cline.provider().to_string()), cline_key(cx)), ("openrouter".to_string(), "sk-or-test-000".to_string()));
    cline_provider(cx, "anthropic");
    assert_eq!(cline_key(cx), "sk-ant-test-000");
    // An address Cline would not take: refused by the core, and the file as it was.
    cline_provider(cx, "openai-compatible");
    type_into(cx, "cline-key", "sk-compat-test-000");
    type_into(cx, "cline-address", "not an address");
    press(cx, "cline-save");
    let refused = cline_told(cx, "Cline's address refused");
    assert!(refused.0 && refused.1.starts_with("保存 Cline 配置失败") && refused.1.contains("invalid Cline base URL"), "{refused:?}");
    assert_eq!(cline_file()["lastUsedProvider"], "openrouter");
    // A sign-in of Cline's own: no key or address, the command to sign in, and its token left alone.
    until(cx, &shell, "Cline read again", |_, cx| config.read(cx).is_settled() && !cline.read(cx).is_busy());
    cline_provider(cx, "cline");
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("cline-key").is_none() && window.try_find("cline-address").is_none() && window.try_find("cline-run-sign-in").is_some());
    })
    .unwrap();
    type_into(cx, "cline-model", "cline/model-test");
    press(cx, "cline-save");
    cline_told(cx, "Cline's sign-in provider");
    let written = cline_file();
    assert_eq!(written["lastUsedProvider"], "cline");
    assert_eq!(written["providers"]["cline"]["settings"]["auth"]["accessToken"], "tok-test-000");
    assert_eq!(written["providers"]["cline"]["settings"]["model"], "cline/model-test");
    assert_eq!(written["providers"]["cline"]["tokenSource"], "oauth");
    click(cx, ("agent-config", config_at(AgentType::Cline)));

    // OpenClaw: its gateway, into the environment it is started with.
    click(cx, ("agent-config", config_at(AgentType::OpenClaw)));
    until(cx, &shell, "OpenClaw's form", |_, cx| config.read(cx).is_settled() && config.read(cx).agent() == Some(AgentType::OpenClaw) && config.read(cx).config().is_some_and(|config| config.env.is_some()));
    let claw = config.update(cx, |config, _| config.openclaw_form());
    let claw_told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !claw.read(cx).is_busy() && claw.read(cx).said().is_some());
        claw.update(cx, |claw, _| claw.said()).unwrap()
    };
    type_into(cx, "openclaw-url", "wss://gateway-test:18789");
    type_into(cx, "openclaw-token", "tok-claw-test-000");
    type_into(cx, "openclaw-session", "agent:main:main");
    press(cx, "openclaw-save");
    assert_eq!(claw_told(cx, "OpenClaw's gateway"), (false, "OpenClaw 配置已保存".to_string()));
    let claw_env = env_of(AgentType::OpenClaw);
    assert_eq!(
        (claw_env.get("OPENCLAW_GATEWAY_URL").map(String::as_str), claw_env.get("OPENCLAW_GATEWAY_TOKEN").map(String::as_str), claw_env.get("OPENCLAW_SESSION_KEY").map(String::as_str)),
        (Some("wss://gateway-test:18789"), Some("tok-claw-test-000"), Some("agent:main:main"))
    );
    // The session key emptied: taken out; nothing named in the config file.
    until(cx, &shell, "OpenClaw read again", |_, cx| config.read(cx).is_settled() && !claw.read(cx).is_busy());
    assert_eq!(claw.update(cx, |claw, _| claw.in_file()), [false; 3]);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("openclaw-session", cx);
        window.press("ctrl-a", cx);
        window.press("backspace", cx);
    })
    .unwrap();
    press(cx, "openclaw-save");
    claw_told(cx, "OpenClaw's session key taken out");
    let claw_env = env_of(AgentType::OpenClaw);
    assert!(!claw_env.contains_key("OPENCLAW_SESSION_KEY") && claw_env.contains_key("OPENCLAW_GATEWAY_URL"), "{:?}", claw_env.keys().collect::<Vec<_>>());
    click(cx, ("agent-config", config_at(AgentType::OpenClaw)));

    // ---- MCP servers --------------------------------------------------------

    // Claude Code is set up with one server, with a token in its environment.
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    let claude = serde_json::json!({
        "numStartups": 3,
        "mcpServers": { "files": { "command": "npx", "args": ["-y", "@x/server-files"], "env": { "FILES_TOKEN": "tok_secret_not_shown" } } }
    });
    std::fs::write(home.join(".claude.json"), serde_json::to_string_pretty(&claude).unwrap()).unwrap();
    // Nothing is read until the part is shown.
    let mcp = loop {
        if let Some(view) = shell.update(cx, |shell, _| shell.mcp_view()) {
            break view;
        }
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
    };
    assert!(mcp.update(cx, |mcp, _| mcp.servers().is_empty() && !mcp.is_loaded()));
    shell.update(cx, |shell, cx| shell.show_settings(Section::Mcp, cx));
    until(cx, &shell, "the servers", |_, cx| mcp.read(cx).is_loaded());
    let servers = mcp.update(cx, |mcp, _| mcp.servers().to_vec());
    assert_eq!(servers.iter().map(|server| (server.id.as_str(), server.apps.iter().map(String::as_str).collect::<Vec<_>>())).collect::<Vec<_>>(), [("files", vec!["claude_code"])]);
    assert_eq!(codeg_native::mcp::summary(&servers[0].spec), ("stdio".to_string(), "npx @x/server-files".to_string()));
    assert!(mcp.update(cx, |mcp, _| mcp.unreadable().is_empty()));

    // Given to Codex as well: it is written into Codex's own file, and Claude Code's keeps the rest of what it had.
    press(cx, "mcp-app-0-codex");
    until(cx, &shell, "Codex to have it", |_, cx| mcp.read(cx).is_loaded() && mcp.read(cx).servers()[0].apps.contains("codex"));
    assert!(std::fs::read_to_string(home.join(".codex/config.toml")).unwrap().contains("files"));
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(kept["numStartups"], 3, "what else is in the file is left alone");
    // Taken from Claude Code again.
    press(cx, "mcp-app-0-claude_code");
    until(cx, &shell, "Claude Code to lose it", |_, cx| mcp.read(cx).is_loaded() && !mcp.read(cx).servers()[0].apps.contains("claude_code"));
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join(".claude.json")).unwrap()).unwrap();
    assert!(kept["mcpServers"].get("files").is_none());
    // Taken from the last agent that has it would remove it: that is asked about, not done.
    press(cx, "mcp-app-0-codex");
    assert_eq!(mcp.update(cx, |mcp, _| mcp.asks_to_remove().map(str::to_string)).as_deref(), Some("files"));
    assert!(mcp.update(cx, |mcp, _| mcp.servers()[0].apps.contains("codex")));
    mcp.update(cx, |mcp, cx| mcp.remove("no-such".into(), cx));
    until(cx, &shell, "the list again", |_, cx| mcp.read(cx).is_loaded());

    // A new one, typed into the form: what is wrong with it is said, and nothing is written.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("mcp-new", cx);
        window.render_frame(cx);
        window.click("mcp-id", cx);
        window.input("search", cx);
        window.click("mcp-spec", cx);
        window.input("[1, 2]", cx);
        window.click("mcp-save", cx);
    })
    .unwrap();
    assert_eq!(mcp.update(cx, |mcp, _| mcp.said()).as_deref(), Some("MCP 配置必须是 JSON 对象。"));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click("mcp-spec", cx);
        window.press("ctrl-a", cx);
        window.input("{\"type\": \"http\", \"url\": \"https://mcp.example.com/v1?key=k\"}", cx);
        window.click("mcp-save", cx);
    })
    .unwrap();
    assert_eq!(mcp.update(cx, |mcp, _| mcp.said()).as_deref(), Some("请至少选择一个目标应用"));
    mcp.update(cx, |mcp, cx| mcp.toggle_form_app("claude_code", cx));
    press(cx, "mcp-save");
    until(cx, &shell, "the new server", |_, cx| mcp.read(cx).is_loaded() && mcp.read(cx).servers().len() == 2);
    assert_eq!(mcp.update(cx, |mcp, _| mcp.said()).as_deref(), Some("MCP 已创建"));
    let search = mcp.update(cx, |mcp, _| mcp.servers().iter().find(|server| server.id == "search").cloned()).unwrap();
    assert_eq!(codeg_native::mcp::summary(&search.spec), ("http".to_string(), "mcp.example.com".to_string()));
    assert!(search.apps.contains("claude_code"));

    // Removed, after its line has asked: gone from every file.
    let at = mcp.update(cx, |mcp, _| mcp.servers().iter().position(|server| server.id == "files")).unwrap();
    click(cx, ("mcp-remove", at));
    assert_eq!(mcp.update(cx, |mcp, _| mcp.servers().len()), 2, "asking removes nothing");
    press(cx, "mcp-remove-confirm");
    until(cx, &shell, "the removal", |_, cx| mcp.read(cx).is_loaded() && mcp.read(cx).servers().len() == 1);
    assert!(!std::fs::read_to_string(home.join(".codex/config.toml")).unwrap().contains("files"));

    // ---- the log ------------------------------------------------------------

    // Nothing of it is read until its part of the page is shown; the level
    // chosen there is stored.
    use codeg_lib::logging::LogLevel;
    let logs = shell.update(cx, |shell, _| shell.logs_view()).expect("the log's part of the page");
    until(cx, &shell, "the level", |_, cx| logs.read(cx).level().is_some());
    let (level, locked) = runtime.block_on(core.log_level()).unwrap();
    assert!(!sandbox.data.join("logs").exists(), "the page being open made no directory");
    shell.update(cx, |shell, cx| shell.show_settings(Section::Logs, cx));
    if !locked {
        assert_eq!(level, LogLevel::Info, "what the core starts with");
        press(cx, "log-level-debug");
        assert_eq!(logs.update(cx, |logs, _| logs.level()), Some(LogLevel::Debug));
        runtime.block_on(core.in_order(async {})).unwrap();
        assert_eq!(runtime.block_on(core.log_level()).unwrap().0, LogLevel::Debug, "stored");
    }
    // Looking again reads whatever there is, and is no failure where there is nothing.
    press(cx, "log-refresh");
    assert!(logs.update(cx, |logs, _| logs.files().is_empty()));
    assert!(!sandbox.data.join("logs").exists(), "looking made no directory either");

    // ---- starting at login, and what closing the window does -------------------

    // Where this run keeps what the desktop would start at login: its own
    // home, never that of whoever runs the test.
    let entry = codeg_native::autostart::entry_path().expect("a place for the entry");
    assert!(entry.starts_with(std::env::var("HOME").unwrap()), "{}", entry.display());
    // A run from the source tree has no launcher to start at login: the switch is not offered.
    assert_eq!(shell.update(cx, |shell, _| shell.autostart()), (false, false));
    shell.update(cx, |shell, cx| shell.set_autostart(true, cx));
    assert!(!entry.exists());
    // Started through its launcher, it can be: the entry is the whole of it.
    std::env::set_var("CODEG_NATIVE_LAUNCHER", "/opt/somewhere/codeg");
    shell.update(cx, |shell, cx| shell.show_settings(Section::System, cx));
    assert_eq!(shell.update(cx, |shell, _| shell.autostart()), (false, true));
    press(cx, "autostart-toggle");
    assert_eq!(shell.update(cx, |shell, _| shell.autostart()), (true, true));
    assert!(std::fs::read_to_string(&entry).unwrap().contains("\nExec=/opt/somewhere/codeg\n"));
    press(cx, "autostart-toggle");
    assert_eq!(shell.update(cx, |shell, _| shell.autostart()), (false, true));
    assert!(!entry.exists());
    std::env::remove_var("CODEG_NATIVE_LAUNCHER");

    // Closing the window ends the application unless set to leave it in the
    // tray; the choice is stored. (No tray is asked for here: this window
    // is a test's, and nothing of it goes on the desktop.)
    shell.update(cx, |shell, cx| shell.show_settings(Section::General, cx));
    assert!(!shell.update(cx, |shell, _| shell.closes_to_tray()));
    press(cx, "close-stays");
    assert!(shell.update(cx, |shell, _| shell.closes_to_tray()));
    runtime.block_on(core.in_order(async {})).unwrap();
    assert!(runtime.block_on(core.close_to_tray()));
    assert_eq!(shell.update(cx, |shell, _| shell.tray_is_up()), None, "no tray was asked for");
    press(cx, "close-exits");
    runtime.block_on(core.in_order(async {})).unwrap();
    assert!(!runtime.block_on(core.close_to_tray()));

    // ---- accounts on git servers ----------------------------------------------

    // A server of this test's own stands in for a GitHub of one's own: it
    // knows one token, and says whose it is.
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
            let known = request.starts_with("get /api/v3/user ") && request.contains("authorization: bearer good-token");
            let (status, extra, body) = match known {
                true => ("200 OK", "x-oauth-scopes: repo, read:org\r\n", r#"{"login":"tester","avatar_url":null}"#),
                false => ("401 Unauthorized", "", r#"{"message":"Bad credentials"}"#),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    let stored_token = |id: &str| runtime.block_on(codeg_lib::commands::version_control::get_account_token(id.to_string())).unwrap();

    shell.update(cx, |shell, cx| shell.show_settings(Section::VersionControl, cx));
    let accounts = shell.update(cx, |shell, _| shell.accounts_view()).expect("the accounts' part of the page");
    until(cx, &shell, "the accounts", |_, cx| accounts.read(cx).is_loaded());
    assert!(accounts.update(cx, |accounts, _| accounts.listed().is_empty()));
    assert!(accounts.update(cx, |accounts, _| accounts.git().is_some_and(|git| git.is_some_and(|(version, path)| !version.is_empty() && !path.is_empty()))), "git is on this machine");
    let heard = |cx: &mut TestAppContext| accounts.update(cx, |accounts, _| accounts.said());
    let settled = |cx: &mut TestAppContext, what: &str| until(cx, &shell, what, |_, cx| !accounts.read(cx).is_busy() && accounts.read(cx).said().is_some());

    // A GitHub of one's own. Nothing typed: the token is asked for.
    press(cx, "account-kind-github");
    assert_eq!(accounts.update(cx, |accounts, _| accounts.adding()), Some(AccountKind::GitHub));
    press(cx, "account-add");
    assert_eq!(heard(cx), Some((true, "请输入密码。".to_string())));
    // A token the server does not know: its refusal is said, and nothing is kept.
    type_into(cx, "account-server", &address);
    type_into(cx, "account-token", "bad-token");
    press(cx, "account-add");
    settled(cx, "the server's refusal");
    let (failed, words) = heard(cx).unwrap();
    assert!(failed && words.starts_with("添加账号失败") && !words.contains("bad-token"), "{words}");
    assert!(accounts.update(cx, |accounts, _| accounts.listed().is_empty() && accounts.adding().is_some()), "the form stays for another try");
    // The one it knows: listed under the name the server gave, with what the token may do.
    type_into(cx, "account-token", "good-token");
    press(cx, "account-add");
    until(cx, &shell, "the account", |_, cx| accounts.read(cx).listed().len() == 1);
    let github = accounts.update(cx, |accounts, _| accounts.listed()[0].clone());
    assert_eq!((github.username.as_str(), github.kind, github.server.as_str(), github.default), ("tester", AccountKind::GitHub, address.as_str(), true));
    assert_eq!(github.scopes, ["repo", "read:org"]);
    assert_eq!(heard(cx), Some((false, "账号 tester 添加成功。".to_string())));
    assert!(accounts.update(cx, |accounts, _| accounts.adding().is_none()), "the form goes once it is in");
    // Its token is kept apart from the list, in this run's own directory: not in the list's row, not in the keyring.
    assert_eq!(stored_token(&github.id).as_deref(), Some("good-token"));
    assert!(sandbox.data.join("tokens.json").is_file(), "kept in a file of this run's own data directory");
    let listed_raw = runtime.block_on(codeg_lib::db::service::app_metadata_service::get_value(&core.state.db.conn, "github_accounts")).unwrap().unwrap();
    assert!(listed_raw.contains("tester") && !listed_raw.contains("good-token"), "the list holds no token");

    // Any other git server: a name and a password, taken as given.
    press(cx, "account-kind-plain");
    type_into(cx, "account-token", "a-password");
    press(cx, "account-add");
    assert_eq!(heard(cx), Some((true, "请输入服务器地址。".to_string())));
    type_into(cx, "account-server", "https://git.example.invalid/");
    press(cx, "account-add");
    assert_eq!(heard(cx), Some((true, "请输入用户名。".to_string())));
    type_into(cx, "account-username", "me");
    type_into(cx, "account-token", "a-password");
    press(cx, "account-add");
    until(cx, &shell, "the second account", |_, cx| accounts.read(cx).listed().len() == 2);
    let plain = accounts.update(cx, |accounts, _| accounts.listed()[1].clone());
    assert_eq!((plain.username.as_str(), plain.kind, plain.server.as_str(), plain.default), ("me", AccountKind::Plain, "https://git.example.invalid", true));
    assert_eq!(stored_token(&plain.id).as_deref(), Some("a-password"));

    // Signed in again where there is an account already: the same account, with the new token.
    press(cx, "account-kind-github");
    type_into(cx, "account-server", &address);
    type_into(cx, "account-token", "good-token");
    press(cx, "account-add");
    settled(cx, "the second signing in");
    assert_eq!(accounts.update(cx, |accounts, _| accounts.listed().iter().map(|account| account.id.clone()).collect::<Vec<_>>()), [github.id.clone(), plain.id.clone()]);

    // Signed out, after asking: off the list, and its token forgotten.
    click(cx, ("account-remove", 0));
    assert_eq!(accounts.update(cx, |accounts, _| accounts.asks_to_remove().map(str::to_string)), Some(github.id.clone()));
    cx.run_until_parked();
    assert_eq!(accounts.update(cx, |accounts, _| accounts.listed().len()), 2, "asking removes nothing");
    click(cx, ("account-remove-confirm", 0));
    until(cx, &shell, "the account to go", |_, cx| accounts.read(cx).listed().len() == 1);
    assert_eq!(heard(cx), Some((false, "账号已删除。".to_string())));
    assert_eq!(stored_token(&github.id), None);
    assert_eq!(stored_token(&plain.id).as_deref(), Some("a-password"), "the other's is untouched");

    // ---- the browser the agents borrow ----------------------------------------

    shell.update(cx, |shell, cx| shell.show_settings(Section::Browser, cx));
    let browser = shell.update(cx, |shell, _| shell.browser_view()).expect("the browser part of the page");
    // A window that only tests the application looks for no `bsk` on the
    // machine it runs on, whatever is installed there: none is found.
    until(cx, &shell, "the look for bsk", |_, cx| *browser.read(cx).tool() == Tool::Missing);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("browser-project").is_some() && window.try_find("browser-doctor").is_none());
    })
    .unwrap();

    // A stand-in is named, and looked at again: its version, and the agents
    // it knows with where each keeps its skills.
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    core.set_browser_tool(Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_bsk.sh")));
    press(cx, "browser-look");
    until(cx, &shell, "what bsk reports", |_, cx| browser.read(cx).harnesses().len() == 3);
    let skill = home.join(".claude/skills/browser-skill");
    browser.update(cx, |browser, _| {
        assert!(matches!(browser.tool(), Tool::Found { version, .. } if version == "0.3.0-standin"), "{:?}", browser.tool());
        let claude = browser.harness("claude-code").expect("listed");
        assert_eq!((claude.detected, claude.installed, claude.skills_dir.clone()), (true, false, home.join(".claude/skills")));
        assert!(!browser.harness("cursor").unwrap().detected);
    });
    // An agent that is not on the machine is listed, with nothing to press.
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("browser-install-claude-code").is_some() && window.try_find("browser-install-cursor").is_none());
    })
    .unwrap();

    // The skill, for the agent that is there: installed, in this run's own home.
    let settled = |cx: &mut TestAppContext, what: &str, id: &'static str| until(cx, &shell, what, |_, cx| !browser.read(cx).is_busy() && browser.read(cx).asked(id).is_some());
    press(cx, "browser-install-claude-code");
    settled(cx, "the skill to be installed", "claude-code");
    assert_eq!(browser.update(cx, |browser, _| browser.asked("claude-code").cloned()), Some(Asked::Done(Outcome::Installed, skill.clone())));
    assert_eq!(std::fs::read_to_string(skill.join("SKILL.md")).unwrap(), "# browser-skill (installed)\n");
    until(cx, &shell, "the list to say so", |_, cx| browser.read(cx).harness("claude-code").is_some_and(|claude| claude.installed));
    // Pressed again it is an update: the one that is there is written over.
    press(cx, "browser-install-claude-code");
    until(cx, &shell, "the skill to be updated", |_, cx| !browser.read(cx).is_busy() && matches!(browser.read(cx).asked("claude-code"), Some(Asked::Done(Outcome::Updated, _))));
    assert_eq!(std::fs::read_to_string(skill.join("SKILL.md")).unwrap(), "# browser-skill (updated)\n");

    // An agent whose directory cannot be written: what `bsk` said of it.
    press(cx, "browser-install-codex");
    settled(cx, "the refusal", "codex");
    assert_eq!(browser.update(cx, |browser, _| browser.asked("codex").cloned()), Some(Asked::Failed("permission denied".into())));

    // The check of the connection: what `bsk doctor` wrote, on both of its
    // streams and without a terminal's colours, and that it ended badly.
    press(cx, "browser-doctor");
    until(cx, &shell, "the check", |_, cx| browser.read(cx).checked().is_some());
    let checked = browser.update(cx, |browser, _| browser.checked().cloned()).unwrap();
    assert_eq!((checked.ok, checked.said.as_ref()), (false, "✓ daemon running\n× no browser connected"));

    runtime.shutdown_timeout(Duration::from_secs(2));
}

/// An endpoint that lists models the way OpenAI's API does, for the key it is
/// given only. Returns its address.
fn kimi_endpoint(key: &'static str, models: &'static [&'static str]) -> String {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut piece = [0u8; 4096];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut piece) {
                    Ok(read) if read > 0 => request.extend_from_slice(&piece[..read]),
                    _ => break,
                }
            }
            let head = String::from_utf8_lossy(&request).to_lowercase();
            let (status, body) = match (head.starts_with("get /v1/models "), head.contains(&format!("authorization: bearer {key}"))) {
                (true, true) => ("200 OK", serde_json::json!({ "data": models.iter().map(|id| serde_json::json!({ "id": id })).collect::<Vec<_>>() })),
                (true, false) => ("401 Unauthorized", serde_json::json!({ "error": { "message": "invalid key" } })),
                _ => ("404 Not Found", serde_json::json!({ "error": { "message": "no such path" } })),
            };
            let body = body.to_string();
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    address
}
