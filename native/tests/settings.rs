//! The settings page, in the whole window, against a home of its own.
//!
//! Agents: the list says what is installed, an agent switched off is no
//! longer offered for new conversations, and removing one asks first. Only
//! the two agents this test registers are looked at closely. What the
//! built-in ones report depends on the machine, and nothing of the machine's
//! is to be touched: the search path is cut down to the system's own tools,
//! so no agent of the developer's is found, run or removed.
//!
//! The shell of new terminals: a path typed into the page is stored by the
//! core, a terminal opened afterwards starts that program, and the system's
//! own shell can be gone back to.

mod common;

use std::time::{Duration, Instant};

use codeg_lib::models::AgentType;
use codeg_native::agents::{AgentRow, Kind, Standing};
use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Shell};
use common::{register_fake_agent, register_missing_agent, Sandbox};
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

    shell.update(cx, |shell, cx| shell.toggle_settings(cx));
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

    // Switched off by its button: no longer offered, here or after a restart.
    let at = place(cx, fake);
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

    runtime.block_on(core.shut_down());
    runtime.shutdown_timeout(Duration::from_secs(2));
}
