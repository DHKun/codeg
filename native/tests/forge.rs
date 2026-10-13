//! The repository panel, in a whole window, against a forge of the test's
//! own: a Gitea that keeps one repository (`acme/app`) in memory, knows one
//! token, and remembers what it was asked.
//!
//! A folder whose host no stored account says anything about is not a forge
//! the panel knows; a folder on a forge it knows by name, with no account
//! for it, is told so in the catalog's words, offered the way to add one,
//! and nothing is asked of that forge. With an account: the open issues are
//! listed with how many there are and how many pull requests there are
//! beside them; the list is narrowed by state, by a search, to what is
//! assigned to the account, and turned a page at a time; an item is opened
//! with its comments, a comment is posted as the forge stored it, the item
//! is closed and reopened (asked about first) and shows what the forge
//! answered; a new issue is opened and shown. The list is narrowed by the
//! repository's own labels. A pull request says where it lands, how large
//! it is and what its checks say; its files are asked for when they are
//! shown, each with its own changes; a merged one and a draft are not
//! merged; an open one is, once that was asked about, in the way that is
//! chosen and naming the commit that was looked at. An item is made a
//! task of, handled the way that is chosen, by the agent that is chosen;
//! one already at work on it is said and not doubled unless asked for; a
//! merged pull request is not made one of; and the board is a press away.
//! The panel's settings are kept for every folder and, in place of those,
//! for a folder of its own; words too long are refused; and a task's form
//! starts out as they say, with their words in what the agent is told.

mod common;

use std::collections::{BTreeMap, HashMap};
use std::io::{Read as _, Write as _};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use codeg_lib::db::service::folder_service;
use codeg_lib::forge::{ForgeFileStatus, ForgeMergeMethod, ForgeProvider, ForgeTab};
use codeg_native::accounts::Kind as AccountKind;
use codeg_native::core::Core;
use codeg_native::forge::{Panel, Start, Which};
use codeg_native::tasks::Status as TaskStatus;
use codeg_native::ui::{Booted, Launch, Section, Shell};
use common::{register_fake_agent, Sandbox};
use gpui_kit::test::TestWindowExt as _;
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

fn open_shell(cx: &mut TestAppContext, sandbox: &Sandbox, runtime: &tokio::runtime::Runtime, booted: &Booted) -> (AnyWindowHandle, Entity<Shell>) {
    let launch = Launch { data_dir: sandbox.data.clone(), ..Default::default() };
    let (runtime, slot) = (runtime.handle().clone(), booted.clone());
    cx.update(|cx| {
        let bounds = Bounds { origin: Point::default(), size: size(px(1400.), px(900.)) };
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            cx,
            move |window, cx| cx.new(|cx| Shell::new(launch, runtime, slot, window, cx)),
        )
        .expect("open the test window")
    })
}

/// An issue or a pull request, as the stand-in keeps it.
#[derive(Clone)]
struct Item {
    number: i64,
    title: String,
    body: String,
    open: bool,
    /// For a pull request: whether it was merged, and whether it is a draft.
    pull: Option<(bool, bool)>,
    assignee: Option<&'static str>,
    labels: Vec<&'static str>,
    comments: Vec<(i64, String, String)>,
}

/// The labels the stand-in's repository has.
const LABELS: [(i64, &str, &str); 2] = [(3, "bug", "d73a4a"), (4, "docs", "0075ca")];

/// What the stand-in's pull requests change, as one diff of two files.
const DIFF: &str = "diff --git a/src/files.rs b/src/files.rs\nindex 1..2 100644\n--- a/src/files.rs\n+++ b/src/files.rs\n@@ -40,4 +40,6 @@ fn read(dir: &Path) {\n     let entries = list(dir);\n-    let first = entries[0];\n+    let Some(first) = entries.first() else {\n+        return;\n+    };\n     show(first);\ndiff --git a/tests/empty.rs b/tests/empty.rs\nnew file mode 100644\n--- /dev/null\n+++ b/tests/empty.rs\n@@ -0,0 +1,5 @@\n+#[test]\n+fn an_empty_folder_opens() {\n+    let dir = tempdir();\n+    open(dir.path());\n+}\n";

impl Item {
    fn json(&self) -> serde_json::Value {
        let mut json = serde_json::json!({
            "number": self.number,
            "title": self.title,
            "body": self.body,
            "state": if self.open { "open" } else { "closed" },
            "comments": self.comments.len(),
            "updated_at": "2026-09-01T08:30:00Z",
            "html_url": format!("http://forge.invalid/acme/app/issues/{}", self.number),
            "user": { "login": "alice" },
            "labels": LABELS.iter().filter(|(_, name, _)| self.labels.contains(name)).map(|(id, name, colour)| serde_json::json!({ "id": id, "name": name, "color": colour })).collect::<Vec<_>>(),
        });
        if let Some((merged, draft)) = self.pull {
            json["pull_request"] = serde_json::json!({ "merged": merged, "draft": draft });
            // What `/pulls/{n}` answers with has these at the top, with the branches and the size.
            json["merged"] = merged.into();
            json["draft"] = draft.into();
            json["mergeable"] = true.into();
            json["additions"] = 8.into();
            json["deletions"] = 1.into();
            json["changed_files"] = 2.into();
            json["head"] = serde_json::json!({ "ref": "fix-empty", "sha": "deadbee", "repo": { "full_name": "acme/app" } });
            json["base"] = serde_json::json!({ "ref": "main", "sha": "cafe", "repo": { "full_name": "acme/app" } });
        }
        json
    }
}

fn comment_json(number: i64, (id, author, body): &(i64, String, String)) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "body": body,
        "created_at": "2026-09-02T10:00:00Z",
        "updated_at": "2026-09-02T10:00:00Z",
        "html_url": format!("http://forge.invalid/acme/app/issues/{number}#issuecomment-{id}"),
        "user": { "login": author },
    })
}

#[derive(Default)]
struct Kept {
    items: Vec<Item>,
    next_comment: i64,
    /// Every request that came with the token, as its first line.
    asked: Vec<String>,
    /// Requests that came without it.
    refused: usize,
    /// What each merge was asked for with.
    merges: Vec<serde_json::Value>,
}

/// A Gitea of the test's own. Returns its address.
fn stand_in(kept: Arc<Mutex<Kept>>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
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
            let first = head.lines().next().unwrap_or_default().to_string();
            let mut words = first.split_whitespace();
            let (method, target) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
            let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
            let query: HashMap<String, String> = query.split('&').filter_map(|pair| pair.split_once('=')).map(|(name, value)| (name.to_string(), value.replace("%20", " ").replace('+', " "))).collect();
            let mut kept = kept.lock().unwrap();
            // A diff is the one thing that is not answered in JSON.
            let mut plain: Option<&str> = None;
            let (status, extra, answer): (&str, String, serde_json::Value) = if !head.to_lowercase().contains("authorization: token good-token") {
                kept.refused += 1;
                ("401 Unauthorized", String::new(), serde_json::json!({ "message": "token is required" }))
            } else {
                kept.asked.push(format!("{method} {target}"));
                let rest = path.strip_prefix("/api/v1/").unwrap_or_default();
                let parts: Vec<&str> = rest.split('/').collect();
                match (method.as_str(), parts.as_slice()) {
                    ("GET", ["user"]) => ("200 OK", String::new(), serde_json::json!({ "login": "tester", "avatar_url": null })),
                    ("GET", ["repos", "acme", "app", "issues"]) => {
                        let pulls = query.get("type").map(String::as_str) == Some("pulls");
                        let state = query.get("state").map(String::as_str).unwrap_or("open");
                        let found: Vec<&Item> = kept
                            .items
                            .iter()
                            .filter(|item| item.pull.is_some() == pulls)
                            .filter(|item| match state {
                                "open" => item.open,
                                "closed" => !item.open,
                                _ => true,
                            })
                            .filter(|item| query.get("q").is_none_or(|text| item.title.contains(text.as_str())))
                            .filter(|item| query.get("labels").is_none_or(|wanted| wanted.split(',').all(|label| item.labels.contains(&label))))
                            .filter(|item| query.get("assigned_by").is_none_or(|who| item.assignee == Some(who.as_str())))
                            .collect();
                        let page: usize = query.get("page").and_then(|page| page.parse().ok()).unwrap_or(1);
                        let limit: usize = query.get("limit").and_then(|limit| limit.parse().ok()).unwrap_or(20);
                        let mut extra = format!("x-total-count: {}\r\n", found.len());
                        if found.len() > page * limit {
                            extra.push_str(&format!("link: </api/v1/repos/acme/app/issues?page={}>; rel=\"next\"\r\n", page + 1));
                        }
                        let rows: Vec<serde_json::Value> = found.into_iter().skip((page - 1) * limit).take(limit).map(Item::json).collect();
                        ("200 OK", extra, rows.into())
                    }
                    ("POST", ["repos", "acme", "app", "issues"]) => {
                        let number = kept.items.iter().map(|item| item.number).max().unwrap_or(0) + 1;
                        let item = Item {
                            number,
                            title: body["title"].as_str().unwrap_or_default().to_string(),
                            body: body["body"].as_str().unwrap_or_default().to_string(),
                            open: true,
                            pull: None,
                            assignee: None,
                            labels: Vec::new(),
                            comments: Vec::new(),
                        };
                        kept.items.push(item.clone());
                        ("201 Created", String::new(), item.json())
                    }
                    // The repository itself: how it lets pull requests be merged.
                    ("GET", ["repos", "acme", "app"]) => {
                        ("200 OK", String::new(), serde_json::json!({ "allow_merge_commits": true, "allow_squash_merge": true, "allow_rebase": false, "default_merge_style": "squash" }))
                    }
                    ("GET", ["repos", "acme", "app", "labels"]) => {
                        let labels: Vec<serde_json::Value> = LABELS.iter().map(|(id, name, colour)| serde_json::json!({ "id": id, "name": name, "color": colour })).collect();
                        ("200 OK", format!("x-total-count: {}\r\n", LABELS.len()), labels.into())
                    }
                    ("GET", ["repos", "acme", "app", "commits", "deadbee", "status"]) => (
                        "200 OK",
                        String::new(),
                        serde_json::json!({ "statuses": [
                            { "id": 1, "status": "success", "context": "ci/build", "description": "built in 41s", "target_url": "http://forge.invalid/ci/1" },
                            { "id": 2, "status": "pending", "context": "ci/test" },
                        ] }),
                    ),
                    ("GET", ["repos", "acme", "app", "pulls", number, "files"]) if kept.items.iter().any(|item| item.pull.is_some() && item.number.to_string() == *number) => (
                        "200 OK",
                        String::new(),
                        serde_json::json!([
                            { "filename": "src/files.rs", "status": "modified", "additions": 3, "deletions": 1 },
                            { "filename": "tests/empty.rs", "status": "added", "additions": 5, "deletions": 0 },
                        ]),
                    ),
                    ("GET", ["repos", "acme", "app", "pulls", number]) if number.ends_with(".diff") => {
                        plain = Some(DIFF);
                        ("200 OK", String::new(), serde_json::Value::Null)
                    }
                    ("GET", ["repos", "acme", "app", "pulls", number]) => match kept.items.iter().find(|item| item.pull.is_some() && item.number.to_string() == *number) {
                        Some(item) => ("200 OK", String::new(), item.json()),
                        None => ("404 Not Found", String::new(), serde_json::json!({ "message": "not found" })),
                    },
                    ("POST", ["repos", "acme", "app", "pulls", number, "merge"]) => {
                        kept.merges.push(body.clone());
                        match kept.items.iter_mut().find(|item| item.pull.is_some() && item.number.to_string() == *number) {
                            Some(item) => {
                                (item.open, item.pull) = (false, Some((true, false)));
                                ("200 OK", String::new(), serde_json::json!({}))
                            }
                            None => ("404 Not Found", String::new(), serde_json::json!({ "message": "not found" })),
                        }
                    }
                    ("GET", ["repos", "acme", "app", "issues", number, "comments"]) => {
                        let number: i64 = number.parse().unwrap_or(0);
                        match kept.items.iter().find(|item| item.number == number) {
                            Some(item) => ("200 OK", String::new(), item.comments.iter().map(|comment| comment_json(number, comment)).collect::<Vec<_>>().into()),
                            None => ("404 Not Found", String::new(), serde_json::json!({ "message": "not found" })),
                        }
                    }
                    ("POST", ["repos", "acme", "app", "issues", number, "comments"]) => {
                        let number: i64 = number.parse().unwrap_or(0);
                        kept.next_comment += 1;
                        // What is stored is not quite what was sent: the forge trims it.
                        let comment = (1000 + kept.next_comment, "tester".to_string(), body["body"].as_str().unwrap_or_default().trim().to_string());
                        match kept.items.iter_mut().find(|item| item.number == number) {
                            Some(item) => {
                                item.comments.push(comment.clone());
                                ("201 Created", String::new(), comment_json(number, &comment))
                            }
                            None => ("404 Not Found", String::new(), serde_json::json!({ "message": "not found" })),
                        }
                    }
                    ("PATCH", ["repos", "acme", "app", "issues" | "pulls", number]) => {
                        let number: i64 = number.parse().unwrap_or(0);
                        match kept.items.iter_mut().find(|item| item.number == number) {
                            Some(item) => {
                                item.open = body["state"].as_str() == Some("open");
                                ("200 OK", String::new(), item.json())
                            }
                            None => ("404 Not Found", String::new(), serde_json::json!({ "message": "not found" })),
                        }
                    }
                    _ => ("404 Not Found", String::new(), serde_json::json!({ "message": "not found" })),
                }
            };
            drop(kept);
            let (kind, answer) = match plain {
                Some(text) => ("text/plain", text.to_string()),
                None => ("application/json", answer.to_string()),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
        }
    });
    address
}

/// A repository in `at` whose `origin` is `remote`.
fn repository(at: &std::path::Path, remote: &str) {
    std::fs::create_dir_all(at).unwrap();
    for args in [vec!["init", "-q"], vec!["remote", "add", "origin", remote]] {
        let done = std::process::Command::new("git").arg("-C").arg(at).args(&args).output().unwrap();
        assert!(done.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&done.stderr));
    }
}

#[gpui_kit::test]
fn a_folders_issues_and_pull_requests_are_read_and_answered_from_the_panel(cx: &mut TestAppContext) {
    // SAFETY: the only test in this process, and nothing has started yet.
    let sandbox = unsafe { Sandbox::enter() };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    cx.executor().allow_parking();
    cx.update(gpui_kit::init);

    // The forge: twenty-three open issues (one of them the account's), one closed, and three pull requests.
    let kept = Arc::new(Mutex::new(Kept::default()));
    {
        let mut kept = kept.lock().unwrap();
        for number in 1..=24 {
            let comments = if number == 7 { (1..=23).map(|at| (at, "alice".to_string(), format!("note {at}"))).collect() } else { Vec::new() };
            kept.items.push(Item {
                number,
                title: if number == 7 { "Crash when the folder is empty".into() } else { format!("issue {number}") },
                body: if number == 7 { "It **crashes**.\n\n- open an empty folder".into() } else { String::new() },
                open: number != 24,
                pull: None,
                assignee: (number == 3).then_some("tester"),
                labels: if number == 5 { vec!["bug", "docs"] } else { vec!["bug"] },
                comments,
            });
        }
        for (number, open, merged, draft) in [(31, true, false, false), (32, true, false, true), (33, false, true, false)] {
            kept.items.push(Item { number, title: format!("change {number}"), body: String::new(), open, pull: Some((merged, draft)), assignee: None, labels: Vec::new(), comments: Vec::new() });
        }
    }
    let address = stand_in(kept.clone());
    let asked = |what: &str| kept.lock().unwrap().asked.iter().filter(|line| line.contains(what)).count();

    // Two folders: one on that forge, one on a forge known by its name.
    let (own, named) = (sandbox.workspace.join("app"), sandbox.workspace.join("elsewhere"));
    repository(&own, &format!("{address}/acme/app.git"));
    repository(&named, "https://github.com/acme/elsewhere.git");

    let booted = Booted::default();
    let (window, shell) = open_shell(cx, &sandbox, &runtime, &booted);
    until(cx, &shell, "the shell to start", |shell, _| shell.is_started());
    let core: Arc<Core> = booted.lock().unwrap().clone().expect("the core is up");
    let (own_id, named_id, agent) = runtime.block_on(async {
        let agent = register_fake_agent(&core).await;
        let own = folder_service::add_folder(&core.state.db.conn, own.to_str().unwrap()).await.unwrap().id;
        (own, folder_service::add_folder(&core.state.db.conn, named.to_str().unwrap()).await.unwrap().id, agent)
    });
    shell.update(cx, |shell, cx| shell.open_folder(own.clone(), cx));
    shell.update(cx, |shell, cx| shell.open_folder(named.clone(), cx));
    until(cx, &shell, "the folders and the agent", |shell, _| shell.has_folder(own_id) && shell.has_folder(named_id) && shell.agent_choices().contains(&agent));
    let agent_at = shell.update(cx, |shell, _| shell.agent_choices().iter().position(|choice| *choice == agent)).unwrap();
    // Opening a folder said so, over the foot of the sidebar; what is said
    // slides in past the buttons there. They are pressed once it has gone.
    let wait_out_what_was_said = |cx: &mut TestAppContext| {
        for _ in 0..120 {
            cx.executor().advance_clock(Duration::from_millis(60));
            cx.run_until_parked();
        }
    };
    wait_out_what_was_said(cx);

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
    let type_into = |cx: &mut TestAppContext, id: &'static str, text: &str, enter: bool| {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            window.click(id, cx);
            window.press("ctrl-a", cx);
            match text.is_empty() {
                true => window.press("backspace", cx),
                false => window.input(text, cx),
            }
            if enter {
                window.press("enter", cx);
            }
        })
        .unwrap();
    };

    // Nothing is asked of any forge before the panel is shown.
    assert_eq!((shell.update(cx, |shell, _| shell.page_name()), kept.lock().unwrap().asked.len()), ("conversations", 0));
    press(cx, "forge-toggle");
    until(cx, &shell, "the panel", |shell, _| shell.forge_page().is_some());
    let forge = shell.update(cx, |shell, _| shell.forge_page()).unwrap();
    until(cx, &shell, "the folder's remote", |_, cx| forge.read(cx).is_settled());
    let folders: Vec<i32> = [own_id, named_id].into();
    let at = |folder: i32| folders.iter().position(|id| *id == folder).unwrap();
    assert_eq!(shell.update(cx, |shell, _| shell.page_name()), "forge");

    // A host nothing is known of: no stored account says which forge it is.
    forge.update(cx, |forge, cx| forge.choose_folder(own_id, cx));
    until(cx, &shell, "the unknown host", |_, cx| forge.read(cx).is_settled() && forge.read(cx).remote().is_some());
    forge.update(cx, |forge, _| {
        let remote = forge.remote().unwrap();
        assert_eq!((remote.server_host.as_str(), remote.owner_repo.as_str(), remote.supported), ("127.0.0.1", "acme/app", false));
        assert!(forge.rows().is_empty() && forge.failure().is_none());
    });
    // A forge known by its name, with no account for it: said in the page's
    // words, with the way to add one. Nothing was asked of it (there is nothing to ask it with).
    click(cx, ("forge-folder", at(named_id)));
    until(cx, &shell, "the refusal for want of an account", |_, cx| forge.read(cx).is_settled() && forge.read(cx).failure().is_some());
    forge.update(cx, |forge, _| {
        let remote = forge.remote().unwrap();
        assert_eq!((remote.server_host.as_str(), remote.provider, remote.supported), ("github.com", ForgeProvider::GitHub, true));
        let failure = forge.failure().unwrap();
        assert!(failure.wants_account(), "{failure:?}");
    });
    press(cx, "forge-add-account");
    until(cx, &shell, "the accounts' part of the settings", |shell, _| shell.page_name() == "settings" && shell.settings_section() == Section::VersionControl);

    // An account on the test's forge: now the host is a Gitea, and its items are read.
    runtime.block_on(core.add_account(AccountKind::Gitea, address.clone(), String::new(), "good-token".into())).unwrap();
    press(cx, "forge-toggle");
    until(cx, &shell, "the panel again", |shell, _| shell.forge_page().is_some());
    let forge = shell.update(cx, |shell, _| shell.forge_page()).unwrap();
    forge.update(cx, |forge, cx| forge.choose_folder(own_id, cx));
    until(cx, &shell, "the issues", |_, cx| forge.read(cx).is_settled() && !forge.read(cx).rows().is_empty());
    forge.update(cx, |forge, _| {
        let remote = forge.remote().unwrap();
        assert_eq!((remote.provider, remote.supported), (ForgeProvider::Gitea, true));
        assert_eq!((forge.tab(), forge.page(), forge.rows().len(), forge.has_next()), (ForgeTab::Issues, 1, 20, true));
        // How many open issues there are, and how many open pull requests beside them.
        assert_eq!(forge.counts(), (Some(23), Some(2)));
        let first = &forge.rows()[0];
        assert_eq!((first.number, first.title.as_str(), first.state.as_str(), first.is_pr, first.author.as_deref()), (1, "issue 1", "open", false, Some("alice")));
        assert_eq!(first.labels.iter().map(|label| label.name.as_str()).collect::<Vec<_>>(), ["bug"]);
    });

    // Turned a page, and back.
    press(cx, "forge-next");
    until(cx, &shell, "the second page", |_, cx| forge.read(cx).is_settled() && forge.read(cx).page() == 2 && forge.read(cx).rows().len() == 3);
    assert!(!forge.update(cx, |forge, _| forge.has_next()));
    press(cx, "forge-prev");
    until(cx, &shell, "the first page again", |_, cx| forge.read(cx).is_settled() && forge.read(cx).page() == 1 && forge.read(cx).rows().len() == 20);

    // Narrowed: the closed ones, what is assigned to the account, a search (asked for on Enter).
    press(cx, "forge-state-closed");
    until(cx, &shell, "the closed issue", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 1);
    assert_eq!(forge.update(cx, |forge, _| (forge.rows()[0].number, forge.rows()[0].state.clone(), forge.counts())), (24, "closed".to_string(), (Some(1), Some(1))));
    press(cx, "forge-state-open");
    press(cx, "forge-mine");
    until(cx, &shell, "what is the account's", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 1);
    assert_eq!(forge.update(cx, |forge, _| forge.rows()[0].number), 3);
    assert!(asked("assigned_by=tester") >= 1, "the forge was asked by the account's own name");
    press(cx, "forge-mine");
    until(cx, &shell, "all of them again", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 20);
    // By label: the repository's own labels are known once the first page is in.
    assert_eq!(forge.update(cx, |forge, _| forge.labels().1.map(|known| known.iter().map(|label| label.name.clone()).collect::<Vec<_>>())), Some(vec!["bug".to_string(), "docs".to_string()]));
    forge.update(cx, |forge, cx| forge.toggle_label("docs".into(), cx));
    until(cx, &shell, "what carries the label", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 1);
    assert_eq!(forge.update(cx, |forge, _| (forge.rows()[0].number, forge.labels().0.to_vec(), forge.counts())), (5, vec!["docs".to_string()], (Some(1), Some(0))));
    assert!(asked("labels=docs") >= 2, "the list and the other tab's count are both narrowed by it");
    forge.update(cx, |forge, cx| forge.clear_labels(cx));
    until(cx, &shell, "all of them once more", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 20);
    assert_eq!(asked("/repos/acme/app/labels"), 1, "the labels were asked for once");

    let before = asked("q=");
    type_into(cx, "forge-search", "Crash", false);
    cx.run_until_parked();
    assert_eq!(asked("q="), before, "typing asks nothing");
    type_into(cx, "forge-search", "Crash", true);
    until(cx, &shell, "what the search finds", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 1);
    assert_eq!(forge.update(cx, |forge, _| (forge.rows()[0].number, forge.counts().0)), (7, Some(1)));

    // Opened beside the list: its comments come a page at a time.
    click(cx, ("forge-row", 0));
    until(cx, &shell, "the item's comments", |_, cx| forge.read(cx).is_settled() && !forge.read(cx).comments().is_empty());
    forge.update(cx, |forge, _| {
        let opened = forge.opened().unwrap();
        assert_eq!((opened.number, opened.comments, opened.body.as_deref().is_some_and(|body| body.contains("**crashes**"))), (7, 23, true));
        assert_eq!((forge.comments().len(), forge.more_comments_wait(), forge.me()), (20, true, Some("tester")));
        assert_eq!(forge.comments()[0].body, "note 1");
    });
    press(cx, "forge-comments-more");
    until(cx, &shell, "the rest of the comments", |_, cx| forge.read(cx).is_settled() && forge.read(cx).comments().len() == 23);
    assert!(!forge.update(cx, |forge, _| forge.more_comments_wait()));

    // A comment: what is shown is what the forge stored (it trims), under the account's name.
    type_into(cx, "forge-comment", "  I can reproduce it.  ", false);
    press(cx, "forge-comment-send");
    until(cx, &shell, "the comment", |_, cx| forge.read(cx).is_settled() && forge.read(cx).comments().len() == 24);
    forge.update(cx, |forge, _| {
        let last = forge.comments().last().unwrap();
        assert_eq!((last.body.as_str(), last.author.as_deref()), ("I can reproduce it.", Some("tester")));
        assert_eq!((forge.opened().unwrap().comments, forge.rows()[0].comments, forge.said()), (24, 24, None));
    });
    assert_eq!(kept.lock().unwrap().items.iter().find(|item| item.number == 7).unwrap().comments.len(), 24);
    // Nothing in the box: nothing is posted.
    let before = asked("POST ");
    press(cx, "forge-comment-send");
    cx.run_until_parked();
    assert_eq!(asked("POST "), before);

    // Closed: asked about first; then the row is what the forge answered, and the open ones no longer list it.
    press(cx, "forge-state-change");
    assert!(forge.update(cx, |forge, _| forge.asks_about_state()));
    cx.run_until_parked();
    assert_eq!(asked("PATCH "), 0, "asking changes nothing");
    press(cx, "forge-state-confirm");
    until(cx, &shell, "the item to be closed", |_, cx| forge.read(cx).is_settled() && forge.read(cx).opened().is_some_and(|opened| opened.state == "closed"));
    until(cx, &shell, "the list without it", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().is_empty());
    assert!(!kept.lock().unwrap().items.iter().find(|item| item.number == 7).unwrap().open);
    // Reopened from where it still is, beside the list.
    press(cx, "forge-state-change");
    press(cx, "forge-state-confirm");
    until(cx, &shell, "the item to be open again", |_, cx| forge.read(cx).is_settled() && forge.read(cx).opened().is_some_and(|opened| opened.state == "open") && forge.read(cx).rows().len() == 1);
    assert_eq!(asked("PATCH /api/v1/repos/acme/app/issues/7"), 2);
    press(cx, "forge-item-close");
    assert!(forge.update(cx, |forge, _| forge.opened().is_none()));
    type_into(cx, "forge-search", "", true);
    until(cx, &shell, "the whole list", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 20);

    // The pull requests: open and draft; with the closed ones, the merged one says it was merged.
    press(cx, "forge-tab-prs");
    until(cx, &shell, "the pull requests", |_, cx| forge.read(cx).is_settled() && forge.read(cx).tab() == ForgeTab::Prs && forge.read(cx).rows().len() == 2);
    forge.update(cx, |forge, _| {
        assert_eq!(forge.rows().iter().map(|row| (row.number, row.is_pr, row.draft)).collect::<Vec<_>>(), [(31, true, false), (32, true, true)]);
        assert_eq!(forge.counts(), (Some(2), Some(23)));
    });
    forge.update(cx, |forge, cx| forge.set_which(Which::All, cx));
    until(cx, &shell, "all the pull requests", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 3);
    assert_eq!(forge.update(cx, |forge, _| forge.rows()[2].state.clone()), "merged");
    // A merged one is neither closed nor reopened from here, and there is nothing left of it to merge:
    // how its repository merges is not even asked.
    click(cx, ("forge-row", 2));
    until(cx, &shell, "the merged one", |_, cx| forge.read(cx).is_settled() && forge.read(cx).change().is_some());
    forge.update(cx, |forge, cx| forge.ask_about_state(cx));
    assert!(!forge.update(cx, |forge, _| forge.asks_about_state()));
    forge.update(cx, |forge, cx| {
        assert_eq!((forge.change().unwrap().state.as_str(), forge.merge_methods(), forge.can_merge()), ("merged", (Vec::new(), None), false));
        forge.ask_to_merge(cx);
        assert!(!forge.asks_to_merge());
    });
    let asked_exactly = |line: &str| kept.lock().unwrap().asked.iter().filter(|asked| asked.as_str() == line).count();
    assert_eq!(asked_exactly("GET /api/v1/repos/acme/app"), 0);

    // A draft says it is one, and is not merged while it is.
    click(cx, ("forge-row", 1));
    until(cx, &shell, "the draft", |_, cx| forge.read(cx).is_settled() && forge.read(cx).change().is_some_and(|change| change.number == 32) && forge.read(cx).merge_methods().1.is_some());
    forge.update(cx, |forge, cx| {
        assert_eq!((forge.change().unwrap().draft, codeg_native::forge::merge_blocked(forge.change().unwrap()), forge.can_merge()), (true, Some("Forge.mergeBlockedDraft"), false));
        forge.ask_to_merge(cx);
        assert!(!forge.asks_to_merge());
    });

    // The open one: where it lands and from where, its size, its checks, and the ways its repository merges
    // (a merge commit or a squash, and a squash unless told otherwise).
    click(cx, ("forge-row", 0));
    until(cx, &shell, "the pull request", |_, cx| forge.read(cx).is_settled() && forge.read(cx).change().is_some_and(|change| change.number == 31) && forge.read(cx).merge_methods().1.is_some());
    forge.update(cx, |forge, _| {
        let change = forge.change().unwrap();
        assert_eq!((change.head_ref.as_str(), change.base_ref.as_str(), change.head_repo.as_deref(), change.head_sha.as_deref()), ("fix-empty", "main", None, Some("deadbee")));
        assert_eq!((change.additions, change.deletions, change.changed_files, change.mergeable, change.state.as_str()), (Some(8), Some(1), Some(2), Some(true), "open"));
        assert_eq!(codeg_native::forge::check_counts(change), (1, 0, 1));
        assert_eq!(change.checks.checks.iter().map(|check| check.name.as_str()).collect::<Vec<_>>(), ["ci/build", "ci/test"]);
        assert_eq!(forge.merge_methods(), (vec![ForgeMergeMethod::Merge, ForgeMergeMethod::Squash], Some(ForgeMergeMethod::Squash)));
        assert!(forge.can_merge());
    });

    // Its files are asked for when they are first shown; a file's changes unfold when it is pressed.
    assert_eq!(asked("/pulls/31/files"), 0);
    press(cx, "forge-tab-files");
    until(cx, &shell, "the files", |_, cx| forge.read(cx).is_settled() && forge.read(cx).shows_files() && forge.read(cx).files().len() == 2);
    forge.update(cx, |forge, _| {
        let files = forge.files();
        assert_eq!(files.iter().map(|file| (file.path.as_str(), file.status, file.additions, file.deletions, file.binary)).collect::<Vec<_>>(), [
            ("src/files.rs", ForgeFileStatus::Modified, Some(3), Some(1), false),
            ("tests/empty.rs", ForgeFileStatus::Added, Some(5), Some(0), false),
        ]);
        assert!(files[0].patch.as_deref().is_some_and(|patch| patch.contains("entries.first()") && !patch.contains("an_empty_folder_opens")), "each file has its own part of the diff");
        assert!(!forge.is_unfolded("src/files.rs"));
    });
    click(cx, ("forge-file", 0));
    assert!(forge.update(cx, |forge, _| forge.is_unfolded("src/files.rs") && !forge.is_unfolded("tests/empty.rs")));
    cx.update_window(window, |_, window, cx| window.render_frame(cx)).unwrap();
    click(cx, ("forge-file", 0));
    assert!(!forge.update(cx, |forge, _| forge.is_unfolded("src/files.rs")));
    press(cx, "forge-tab-conversation");
    assert!(!forge.update(cx, |forge, _| forge.shows_files()));
    assert_eq!(asked("/pulls/31/files"), 1);

    // Merged: asked about first; in the way that is chosen (one the repository does not allow cannot be),
    // and naming the commit that was looked at.
    forge.update(cx, |forge, cx| forge.set_method(ForgeMergeMethod::Rebase, cx));
    assert_eq!(forge.update(cx, |forge, _| forge.merge_methods().1), Some(ForgeMergeMethod::Squash));
    press(cx, "forge-merge");
    assert!(forge.update(cx, |forge, _| forge.asks_to_merge()));
    cx.run_until_parked();
    assert!(kept.lock().unwrap().merges.is_empty(), "asking merges nothing");
    press(cx, "forge-merge-confirm");
    until(cx, &shell, "the merge", |_, cx| forge.read(cx).is_settled() && forge.read(cx).opened().is_some_and(|opened| opened.state == "merged") && forge.read(cx).change().is_some_and(|change| change.state == "merged"));
    assert_eq!(kept.lock().unwrap().merges, [serde_json::json!({ "do": "squash", "head_commit_id": "deadbee" })]);
    assert_eq!(forge.update(cx, |forge, _| (forge.said(), forge.can_merge())), (Some((false, "已合并".to_string())), false));
    until(cx, &shell, "the list to say so too", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().first().is_some_and(|row| row.number == 31 && row.state == "merged"));

    // ---- a task of an item ---------------------------------------------------------

    // Of the draft pull request: only reviewed, by the scripted agent, with a word added and nothing written back.
    let tasks = |cx: &mut TestAppContext| {
        let _ = cx;
        runtime.block_on(core.tasks()).unwrap()
    };
    assert!(tasks(cx).is_empty());
    click(cx, ("forge-row", 1));
    until(cx, &shell, "the draft again", |_, cx| forge.read(cx).is_settled() && forge.read(cx).change().is_some_and(|change| change.number == 32));
    assert_eq!(forge.update(cx, |forge, _| forge.task_of(true, 32).map(|(_, status)| status.to_string())), None);
    press(cx, "forge-start");
    assert_eq!(forge.update(cx, |forge, _| forge.starting().cloned()), Some(Start { way: "review_fix", agent: 0, writeback: true, found: None }));
    click(cx, ("forge-way", 1));
    click(cx, ("forge-task-agent", agent_at));
    type_into(cx, "forge-instruction", "只看错误处理", false);
    press(cx, "forge-writeback");
    assert_eq!(forge.update(cx, |forge, _| forge.starting().cloned()), Some(Start { way: "review_only", agent: agent_at, writeback: false, found: None }));
    // A way that is not one of a pull request's is not taken.
    forge.update(cx, |forge, cx| forge.set_way("fix", cx));
    assert_eq!(forge.update(cx, |forge, _| forge.starting().map(|start| start.way)), Some("review_only"));
    press(cx, "forge-task-create");
    until(cx, &shell, "the task", |_, cx| forge.read(cx).is_settled() && forge.read(cx).said().is_some());
    assert_eq!(forge.update(cx, |forge, _| (forge.said(), forge.starting().is_none())), (Some((false, "已创建待办任务：到看板里点「开始」，智能体才会动手。".to_string())), true));
    let made = tasks(cx);
    assert_eq!(made.len(), 1);
    // It waits on the board, for the agent that was chosen, and what was added is part of what the agent is told.
    assert_eq!((made[0].title.as_str(), made[0].status, made[0].agent.as_deref(), made[0].folder), ("#32 · change 32", TaskStatus::Todo, Some(agent.as_wire().as_ref()), own_id));
    assert!(made[0].prompt.contains("只看错误处理"), "{}", made[0].prompt);
    assert_eq!(forge.update(cx, |forge, _| forge.task_of(true, 32).map(|(task, status)| (task, status.to_string()))), Some((made[0].id, "todo".to_string())));

    // Once more: one is already at work on it, which is said; nothing is made until that is asked for regardless.
    press(cx, "forge-start");
    press(cx, "forge-task-create");
    until(cx, &shell, "the one already there", |_, cx| forge.read(cx).is_settled() && forge.read(cx).starting().is_some_and(|start| start.found.is_some()));
    assert_eq!(forge.update(cx, |forge, _| forge.starting().and_then(|start| start.found.clone())), Some(("#32 · change 32".to_string(), "todo".to_string())));
    assert_eq!(tasks(cx).len(), 1);
    press(cx, "forge-task-anyway");
    until(cx, &shell, "the second task", |_, cx| forge.read(cx).is_settled() && forge.read(cx).starting().is_none() && forge.read(cx).said().is_some());
    assert_eq!(tasks(cx).len(), 2);
    // A merged pull request is not made a task of: there would be nowhere to deliver the work.
    click(cx, ("forge-row", 0));
    until(cx, &shell, "the merged one again", |_, cx| forge.read(cx).is_settled() && forge.read(cx).change().is_some_and(|change| change.number == 31));
    forge.update(cx, |forge, cx| {
        assert!(forge.starting().is_none(), "opening another item puts the form away");
        cx.notify();
    });
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("forge-start").is_none() && window.try_find("forge-item-close").is_some());
    })
    .unwrap();

    // A new issue: it needs a title; made, it is the one shown, among the open issues.
    press(cx, "forge-new");
    assert!(forge.update(cx, |forge, _| forge.is_drafting() && forge.opened().is_none()));
    press(cx, "forge-issue-create");
    cx.run_until_parked();
    assert_eq!(asked("POST /api/v1/repos/acme/app/issues "), 0, "without a title nothing is opened");
    type_into(cx, "forge-issue-title", "Empty state has no hint", false);
    type_into(cx, "forge-issue-body", "Say what to do first.", false);
    press(cx, "forge-issue-create");
    until(cx, &shell, "the new issue", |_, cx| forge.read(cx).is_settled() && forge.read(cx).opened().is_some_and(|opened| opened.title == "Empty state has no hint"));
    forge.update(cx, |forge, _| {
        assert_eq!((forge.is_drafting(), forge.tab(), forge.opened().unwrap().number, forge.counts().0), (false, ForgeTab::Issues, 34, Some(24)));
    });
    let made = kept.lock().unwrap().items.last().cloned().unwrap();
    assert_eq!((made.title.as_str(), made.body.as_str(), made.pull.is_none()), ("Empty state has no hint", "Say what to do first.", true));

    // ---- the panel's settings ------------------------------------------------------

    let stored = || runtime.block_on(codeg_lib::forge::settings::load(&core.state.db.conn)).unwrap();
    let shown = |cx: &mut TestAppContext| forge.update(cx, |forge, _| forge.panel().cloned());
    assert_eq!(stored(), Default::default());
    press(cx, "forge-settings");
    until(cx, &shell, "the settings", |_, cx| forge.read(cx).panel().is_some());
    assert_eq!(shown(cx), Some(Panel { for_folder: false, own: false, issue: "fix", change: "review_fix", writeback: true, prompt_of: "all", prompts: BTreeMap::new() }));
    // For every folder: an issue is planned first, nothing is written back, and there are words for every task and for every plan.
    click(cx, ("forge-default-issue", 1));
    press(cx, "forge-default-writeback");
    type_into(cx, "forge-standing", "用中文回复。", false);
    click(cx, ("forge-prompt-of", 2));
    type_into(cx, "forge-standing", "方案里列出要改的文件。", false);
    // Gone back to the first: what was typed for the other was kept.
    click(cx, ("forge-prompt-of", 0));
    assert_eq!(shown(cx).map(|panel| (panel.prompt_of, panel.prompts.get("plan_first").cloned())), Some(("all", Some("方案里列出要改的文件。".to_string()))));
    press(cx, "forge-settings-save");
    until(cx, &shell, "the settings to be stored", |_, cx| forge.read(cx).is_settled() && forge.read(cx).panel().is_none());
    assert_eq!(forge.update(cx, |forge, _| forge.said()), Some((false, "面板设置已保存。".to_string())));
    let everywhere = stored();
    assert_eq!((everywhere.global.default_issue_scenario.as_deref(), everywhere.global.default_pr_scenario.as_deref(), everywhere.global.writeback_default, everywhere.folders.len()), (Some("plan_first"), Some("review_fix"), false, 0));
    assert_eq!(everywhere.global.scenario_prompts, BTreeMap::from([("all".to_string(), "用中文回复。".to_string()), ("plan_first".to_string(), "方案里列出要改的文件。".to_string())]));

    // The folder's own, in place of those: they start from what it followed, and have an issue fixed.
    press(cx, "forge-settings");
    until(cx, &shell, "the settings again", |_, cx| forge.read(cx).panel().is_some());
    press(cx, "forge-scope-folder");
    assert_eq!(shown(cx).map(|panel| (panel.for_folder, panel.own)), Some((true, false)));
    press(cx, "forge-source-custom");
    assert_eq!(shown(cx).map(|panel| (panel.own, panel.issue, panel.writeback)), Some((true, "plan_first", false)));
    click(cx, ("forge-default-issue", 0));
    press(cx, "forge-settings-save");
    until(cx, &shell, "the folder's own to be stored", |_, cx| forge.read(cx).is_settled() && forge.read(cx).panel().is_none());
    let with_own = stored();
    assert_eq!(with_own.folders.get(&own_id).map(|own| (own.default_issue_scenario.as_deref(), own.writeback_default, own.scenario_prompts.len())), Some((Some("fix"), false, 2)));
    assert_eq!(with_own.global, everywhere.global, "those for every folder are as they were");

    // Words that are too long are refused in the core's words, and nothing is stored.
    press(cx, "forge-settings");
    until(cx, &shell, "the folder's own settings", |_, cx| forge.read(cx).panel().is_some_and(|panel| panel.for_folder && panel.own));
    // (Pasted: typed a letter at a time, four thousand of them take minutes.)
    cx.update_window(window, |_, window, cx| forge.update(cx, |forge, cx| forge.paste_standing("长".repeat(4001), window, cx))).unwrap();
    press(cx, "forge-settings-save");
    until(cx, &shell, "the refusal of words too long", |_, cx| forge.read(cx).is_settled() && forge.read(cx).said().is_some());
    let refused = forge.update(cx, |forge, _| forge.said()).unwrap();
    assert!(refused.0 && refused.1.contains("4000"), "{refused:?}");
    assert!(shown(cx).is_some() && stored() == with_own, "the form stays, and what is stored is as it was");
    // Back to following those for every folder: the folder has none of its own any more.
    press(cx, "forge-source-global");
    assert_eq!(shown(cx).map(|panel| (panel.own, panel.issue)), Some((false, "fix")));
    press(cx, "forge-settings-save");
    until(cx, &shell, "the folder to follow again", |_, cx| forge.read(cx).is_settled() && forge.read(cx).panel().is_none());
    assert_eq!(stored(), everywhere);

    // A task of the new issue, as the panel has it by itself now: planned first, nothing written back,
    // and the words for every task and for every plan are part of what the agent is told.
    type_into(cx, "forge-search", "Empty state", true);
    until(cx, &shell, "the new issue in the list", |_, cx| forge.read(cx).is_settled() && forge.read(cx).rows().len() == 1 && forge.read(cx).rows()[0].number == 34);
    click(cx, ("forge-row", 0));
    until(cx, &shell, "the new issue again", |_, cx| forge.read(cx).is_settled() && forge.read(cx).opened().is_some_and(|opened| opened.number == 34));
    press(cx, "forge-start");
    assert_eq!(forge.update(cx, |forge, _| forge.starting().map(|start| (start.way, start.writeback))), Some(("plan_first", false)));
    press(cx, "forge-task-create");
    until(cx, &shell, "the issue's task", |_, cx| forge.read(cx).is_settled() && forge.read(cx).task_of(false, 34).is_some());
    let made = tasks(cx);
    let of_the_issue: Vec<_> = made.iter().filter(|task| task.title.starts_with("#34")).collect();
    assert_eq!(of_the_issue.iter().map(|task| task.title.as_str()).collect::<Vec<_>>(), ["#34 · Empty state has no hint"]);
    assert!(of_the_issue[0].prompt.contains("用中文回复。") && of_the_issue[0].prompt.contains("方案里列出要改的文件。"), "{}", of_the_issue[0].prompt);
    // Its row says it has a task, and from the item the board is one press away.
    press(cx, "forge-view-task");
    until(cx, &shell, "the board", |shell, _| shell.page_name() == "tasks" && shell.forge_page().is_none());

    // Everything that was asked carried the account's token; the panel goes away when it is closed.
    assert_eq!(kept.lock().unwrap().refused, 0);
    press(cx, "forge-toggle");
    until(cx, &shell, "the panel once more", |shell, _| shell.forge_page().is_some());
    press(cx, "forge-close");
    until(cx, &shell, "the conversations again", |shell, _| shell.page_name() == "conversations" && shell.forge_page().is_none());
    runtime.block_on(core.shut_down());
}
