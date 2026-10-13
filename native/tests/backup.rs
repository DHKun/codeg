//! Backing up and putting back, in a whole window and across starts of the
//! core, on a data directory of the test's own.
//!
//! A backup is made into a file, locked with a passphrase that has to be
//! typed the same twice; what was typed into the application's data is not
//! to be read in it. Opened again, it wants its passphrase, refuses a
//! wrong one, and says what it is with the right one. Laid ready, it
//! changes nothing until the application starts again, and can be thrown
//! away before that. When the core starts again the backup has taken the
//! place of what was there, what was there is kept as a snapshot, and going
//! back to the snapshot brings it back the same way.

mod common;

use std::time::{Duration, Instant};

use codeg_native::core::Core;
use codeg_native::ui::{Booted, Launch, Section, Shell};
use common::Sandbox;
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
        let bounds = Bounds { origin: Point::default(), size: size(px(1400.), px(1600.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    })
}

#[gpui_kit::test]
fn the_data_is_packed_into_a_file_and_put_back_from_it(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);

    let booted = Booted::default();
    let (window, shell) = open_shell(cx, &sandbox, &runtime, &booted);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    let core: std::sync::Arc<Core> = booted.lock().unwrap().clone().expect("the core is up");
    let titles = |core: &Core| runtime.block_on(core.quick_messages()).unwrap().into_iter().map(|quick| quick.title).collect::<Vec<_>>();

    // Something to tell before from after by.
    let before = runtime.block_on(core.quick_create("备份前".into(), "这句话在备份里".into())).unwrap();
    assert_eq!(titles(&core), ["备份前"]);

    let press = |cx: &mut TestAppContext, id: &'static str| {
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
            window.input(text, cx);
        })
        .unwrap();
    };

    shell.update(cx, |shell, cx| shell.show_settings(Section::Backup, cx));
    until(cx, &shell, "the backup part of the page", |shell, _| shell.backup_view().is_some());
    let backup = shell.update(cx, |shell, _| shell.backup_view()).unwrap();
    let told = |cx: &mut TestAppContext, what: &str| {
        until(cx, &shell, what, |_, cx| !backup.read(cx).is_busy() && backup.read(cx).said().is_some());
        backup.update(cx, |backup, _| backup.said()).unwrap()
    };

    // Made into a file, locked with a passphrase that has to be typed the same twice.
    let archive = sandbox.workspace.join("out.codegbak");
    type_into(cx, "backup-dest", archive.to_str().unwrap());
    type_into(cx, "backup-passphrase", "correct horse");
    type_into(cx, "backup-passphrase-again", "correct hors");
    press(cx, "backup-export");
    assert_eq!(backup.update(cx, |backup, _| backup.said()), Some((true, "两次输入的口令不一致。".to_string())));
    assert!(!archive.exists());
    type_into(cx, "backup-passphrase-again", "correct horse");
    press(cx, "backup-export");
    assert_eq!(told(cx, "the backup to be made"), (false, "备份已创建。".to_string()));
    assert!(archive.is_file() && !sandbox.workspace.join("out.codegbak.part").exists());
    assert!(codeg_lib::commands::backup::crypto::is_encrypted(&archive).is_ok_and(|encrypted| encrypted));
    let packed = std::fs::read(&archive).unwrap();
    let needle = "这句话在备份里".as_bytes();
    assert!(!packed.windows(needle.len()).any(|window| window == needle), "what the data says is not to be read in a locked archive");

    // What is there changes after the backup was made.
    runtime.block_on(async {
        core.quick_delete(before).await.unwrap();
        core.quick_create("备份后".into(), "这句话不在备份里".into()).await.unwrap();
    });
    assert_eq!(titles(&core), ["备份后"]);

    // Opened to be put back: it wants its passphrase, refuses a wrong one, and says what it is with the right one.
    press(cx, "backup-tab-restore");
    assert!(backup.update(cx, |backup, _| !backup.is_pending() && backup.snapshots().is_empty() && backup.preview().is_none()));
    type_into(cx, "backup-source", archive.to_str().unwrap());
    press(cx, "backup-read");
    until(cx, &shell, "the archive to be looked at", |_, cx| !backup.read(cx).is_busy() && backup.read(cx).preview().is_some());
    let locked = backup.update(cx, |backup, _| backup.preview().cloned()).unwrap();
    assert!(locked.needs_passphrase && locked.encrypted && locked.source.is_none(), "{locked:?}");
    assert!(!backup.update(cx, |backup, _| backup.can_restore()));
    type_into(cx, "backup-unlock", "wrong");
    press(cx, "backup-read");
    assert_eq!(told(cx, "the refusal of a wrong passphrase"), (true, "口令错误或备份已损坏。".to_string()));
    type_into(cx, "backup-unlock", "correct horse");
    press(cx, "backup-read");
    until(cx, &shell, "the archive to be opened", |_, cx| !backup.read(cx).is_busy() && backup.read(cx).preview().is_some_and(|preview| preview.source.is_some()));
    let opened = backup.update(cx, |backup, _| backup.preview().cloned()).unwrap();
    assert!(opened.encrypted && opened.compatible && !opened.with_sessions && opened.created.is_some() && opened.version.is_some(), "{opened:?}");

    // Laid ready: asked about first; then nothing has changed, and nothing will until the application starts again.
    press(cx, "backup-restore");
    assert!(backup.update(cx, |backup, _| backup.asks_to_restore()));
    cx.run_until_parked();
    assert!(!core.restore_pending(), "asking lays nothing ready");
    press(cx, "backup-restore-confirm");
    until(cx, &shell, "the backup to be laid ready", |_, cx| !backup.read(cx).is_busy() && backup.read(cx).is_pending());
    assert!(backup.update(cx, |backup, _| backup.said()).is_some_and(|(failed, said)| !failed && said.starts_with("恢复已暂存")));
    assert!(core.restore_pending() && !backup.update(cx, |backup, _| backup.can_restore()));
    assert_eq!(titles(&core), ["备份后"]);
    // Thrown away before that: nothing is pending, and the data is as it is.
    press(cx, "backup-discard");
    assert_eq!(backup.update(cx, |backup, _| (backup.is_pending(), backup.said())), (false, Some((false, "已放弃暂存的恢复。".to_string()))));
    assert!(!core.restore_pending());

    // Laid ready once more, and this time the application starts again.
    press(cx, "backup-read");
    until(cx, &shell, "the archive to be opened again", |_, cx| !backup.read(cx).is_busy() && backup.read(cx).preview().is_some_and(|preview| preview.source.is_some()));
    press(cx, "backup-restore");
    press(cx, "backup-restore-confirm");
    until(cx, &shell, "the backup to be laid ready again", |_, cx| !backup.read(cx).is_busy() && backup.read(cx).is_pending());
    drop(backup);
    // The first core lets go of everything, as a program that ends does.
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    runtime.block_on(async {
        core.shut_down().await;
        let _ = core.state.db.conn.clone().close().await;
    });
    drop(core);

    // Before it opens anything, the backup takes the place of what was there. What was there is kept.
    let again = runtime.block_on(Core::boot(sandbox.data.clone())).expect("the core starts on the restored data");
    assert_eq!(titles(&again), ["备份前"]);
    assert!(!again.restore_pending());
    let kept = again.safety_snapshots();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].can_go_back && kept[0].bytes > 0);

    // Going back to what was kept is laid ready the same way, and holds from the next start.
    again.roll_back(&kept[0].id).expect("the snapshot can be gone back to");
    assert!(again.restore_pending());
    assert_eq!(titles(&again), ["备份前"], "nothing has changed yet");
    runtime.block_on(async {
        again.shut_down().await;
        let _ = again.state.db.conn.clone().close().await;
    });
    drop(again);
    let third = runtime.block_on(Core::boot(sandbox.data.clone())).expect("the core starts on what was gone back to");
    assert_eq!(titles(&third), ["备份后"]);
    assert!(!third.restore_pending());
    runtime.block_on(third.shut_down());
}
