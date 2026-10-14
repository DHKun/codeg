//! `codeg://` links (docs/url-scheme.md): which of them ask for a
//! conversation. They are read by the core's own reading of these links, so
//! the forms are the ones the Tauri build takes; looking the conversation up
//! is `Core::conversation_of_link`.
//!
//! Also the `codeg://dev/…` links, which exist only in this build and only
//! work when it was started with `CODEG_NATIVE_DEV=1`. They press the
//! window's own buttons from a script, for the smoke tests: this machine has
//! no way to inject keystrokes into a Wayland session.

/// Whether a link asks for a conversation: by Codeg's number for it, by the
/// agent's own id for its session, or as a workspace query. Which one it is
/// only the database can say.
pub fn names_a_conversation(link: &str) -> bool {
    use codeg_lib::deep_link::{parse_deep_link, DeepLink};
    matches!(parse_deep_link(link), Some(DeepLink::Session { .. } | DeepLink::Workspace { .. }))
}

/// The first link among a launch's arguments that names a conversation.
pub fn conversation_in_args(args: &[String]) -> Option<String> {
    args.iter().find(|arg| names_a_conversation(arg)).cloned()
}

/// Something a smoke test asks the window to do, as if the user had.
#[derive(Clone, Debug, PartialEq)]
pub enum DevCommand {
    /// Start a new conversation in a folder, with an agent given in its
    /// stored form (`claude_code`, `custom:<id>`) or the folder's default.
    New { folder: i32, agent: Option<String> },
    /// Type this into the open conversation and send it.
    Send(String),
    /// Answer the pending permission request with the option of this id,
    /// or the first of this kind (`allow` matches `allow_once`).
    Permit(String),
    /// Press stop.
    Stop,
    /// Accept the offer to install the agent's adapter.
    Install,
    /// Open the conversation's session without sending anything.
    Connect,
    /// Set one of the agent's selectors (`id=mode` for its modes).
    Select { id: String, value: String },
    /// Attach the image file at this path, as dropping it on the composer does.
    Attach(std::path::PathBuf),
    /// Fill the open conversation with made-up messages and scroll through
    /// them for some seconds, logging how the frames came.
    Bench { messages: usize, seconds: f32 },
    /// Give a conversation a new title.
    Rename { id: i32, title: String },
    /// Pin a conversation, or unpin it.
    Pin { id: i32, on: bool },
    /// Delete a conversation, as confirming at its row does.
    Delete(i32),
    /// Type into the list's search box.
    Search(String),
    /// At the card of an agent's question: click the choice of this label,
    /// press the button under a question that allows several, or decline.
    Answer { option: Option<String>, confirm: bool, skip: bool },
    /// On the settings page: give agents a group of the companion's tools
    /// (`delegation`, `feedback`, `ask`, `sessions`), or stop giving it.
    Tools { group: String, on: bool },
    /// Put text in the composer as if typed, without sending it.
    Compose(String),
    /// Take the file at this place of those an `@` in the composer offers.
    Mention(usize),
    /// Show the settings page, or go back to the conversations; with a
    /// part of it named, show the page at that part.
    Settings(Option<String>),
    /// On the settings page: choose a font's family (an empty one is the
    /// toolkit's own) and, when given, its size.
    Font { slot: String, family: Option<String>, size: Option<f32> },
    /// Show or hide the panel of what changed in the front conversation's folder.
    Changes,
    /// Show or hide the panel of the files in the front conversation's folder.
    Files,
    /// Click the line of this path in the files panel: a directory opens
    /// or closes, a file is shown.
    File(String),
    /// Branch the front conversation's session at its end.
    Fork,
    /// Press the stop button of the background task at this place.
    StopTask(usize),
    /// Drag the mouse across the answer this many answers from the last,
    /// selecting its text.
    DragAcross(usize),
    /// Put what is selected in the transcript into the composer as a quote.
    Quote,
    /// Make the file shown in the files panel one that can be changed.
    FileEdit,
    /// Show the Markdown file in the files panel as what it says, or as its source again.
    FileRender,
    /// Bring the palette up (or put it away), with this typed into it.
    Palette(Option<String>),
    /// Drag the mouse along a row of the terminal in front, from one
    /// column to another.
    TerminalSelect { row: usize, from: usize, to: usize },
    /// Show or hide the commits of the front conversation's folder.
    Log,
    /// Show or hide what is known about the conversation in front.
    Details,
    /// In the changes panel: show the repository's remotes for managing.
    Remotes,
    /// In the changes panel: fetch from the repository's remotes.
    Fetch,
    /// Show changes the other way: side by side, or as one column.
    DiffLayout,
    /// Lay the open conversations side by side, or go back to one.
    Tile,
    /// In the sidebar: make a group of folders by this name and put the
    /// folder named by its path's last part into it, in this colour.
    Group { name: String, folder: Option<String>, colour: Option<String> },
    /// On the settings page's list of skills: choose the agent that goes by
    /// this name, and the skill at this place in its list.
    Skill { agent: Option<String>, pick: Option<usize> },
    /// On the settings page's packs of skills: show the pack of this name,
    /// choose the skill at this place in its list, and give the chosen
    /// skill to the agent that goes by this name (or take it away again).
    Pack { pack: Option<String>, pick: Option<usize>, give: Option<String> },
    /// Store an account on a git server, as the settings page would: the
    /// server is asked whose the token is.
    Account { kind: String, server: String, token: String },
    /// The repository panel: shown if it is not; else the folder of this
    /// name is looked at, this tab (`issues`, `prs`) and these items
    /// (`open`, `closed`, `all`) are listed, and the item of this number is
    /// opened; of the pull request that is open, the files are shown and
    /// the changes of the file at this place are unfolded; with `task`, the
    /// form a task is made of the open item in is shown; with `settings`,
    /// the panel's settings are.
    Forge { folder: Option<String>, tab: Option<String>, state: Option<String>, open: Option<i64>, files: Option<usize>, task: bool, settings: bool },
    /// On the settings page's config of the agents: show the config of the
    /// agent that goes by this name (or put it away again).
    AgentConfig { agent: String },
    /// On the settings page's model providers: bind the provider of this id
    /// to its agent (or take the agent off it), and open the form on the
    /// provider of this id.
    Provider { bind: Option<i32>, edit: Option<i32> },
    /// On the settings page's chat channels: this part of it is shown
    /// (`channels`, `commands`, `events`, `other`); with a name, an address
    /// and a token, a WeChat channel is made that is spoken to at that
    /// address (a stand-in's); the channel of this id is connected, the log
    /// of the channel of this id is opened, and this address is added to
    /// the webhooks; with `new`, the form for a new channel is opened.
    Channel { tab: Option<String>, make: Option<(String, String, String)>, connect: Option<i32>, log: Option<i32>, hook: Option<String>, new: bool },
    /// The board of tasks: shown or hidden; with a title and a description,
    /// a task is made first (for the first agent offered unless one is
    /// named, in this folder); with `start`, the first still to do is started.
    /// With `list`, the tasks are shown as a list, or on the board again;
    /// with `settings`, the settings of tasks are shown.
    Tasks { make: Option<(String, String)>, folder: Option<i32>, agent: Option<String>, start: bool, list: bool, settings: bool },
    /// The page of automations: shown or hidden; with a name and a prompt,
    /// one is made first (for the first agent offered, in this folder, by
    /// this cron line when one is given); with `run`, the one selected is
    /// started.
    Automations { make: Option<(String, String)>, folder: Option<i32>, agent: Option<String>, cron: Option<String>, run: bool },
    /// Say this in passing, over the corner of the window: as word of a
    /// failure when `failed`, of a thing done otherwise.
    Say { failed: bool, text: String },
    /// The commands of the folder in front: with a line, keep it as one
    /// (under the name, when one is given); with a place, run the one
    /// there (in the shell named, when one is); with neither, show or put
    /// away the boxes a command is added with.
    FolderCommand { name: Option<String>, line: Option<String>, run: Option<usize>, shell: Option<String> },
    /// The usage page: shown or hidden; or, with it up, the agents'
    /// records counted (`count`), or another range looked at (`all`, or a
    /// number of days).
    Usage(Option<String>),
    /// In that panel: click the commit at this place, or, with a file
    /// named by its place, that file of the commit that is open.
    Commit { index: usize, file: Option<usize> },
    /// Add the directory at this path to the folders.
    OpenFolder(std::path::PathBuf),
    /// Show the terminal panel (starting a shell if there is none), or hide
    /// it. With a shell named, start that one in a new terminal instead.
    Terminal(Option<String>),
    /// Press the close button of the terminal at this place.
    CloseTerminal(usize),
    /// Type into the terminal in front.
    Type(String),
    /// Bring the tab at this place to the front.
    Tab(usize),
    /// Press the close button of the tab at this place.
    CloseTab(usize),
}

/// `codeg://dev/new?folder=3&agent=custom:x`, `codeg://dev/send?text=hi%20there`,
/// `codeg://dev/permit?option=allow`, `codeg://dev/stop`, `codeg://dev/install`,
/// `codeg://dev/connect`, `codeg://dev/select?id=model&value=opus`,
/// `codeg://dev/attach?path=/tmp/shot.png`, `codeg://dev/bench?messages=5000&seconds=6`,
/// `codeg://dev/tab?index=1`, `codeg://dev/close-tab?index=0`.
pub fn dev_command(link: &str) -> Option<DevCommand> {
    let rest = link.strip_prefix("codeg://dev/")?;
    let (verb, query) = rest.split_once('?').unwrap_or((rest, ""));
    let value = |key: &str| {
        query.split('&').find_map(|pair| pair.split_once('=').filter(|(name, _)| *name == key).map(|(_, raw)| decode(raw)))
    };
    match verb.trim_end_matches('/') {
        "new" => Some(DevCommand::New { folder: value("folder")?.parse().ok()?, agent: value("agent") }),
        "send" => value("text").map(DevCommand::Send),
        "permit" => value("option").map(DevCommand::Permit),
        "stop" => Some(DevCommand::Stop),
        "install" => Some(DevCommand::Install),
        "connect" => Some(DevCommand::Connect),
        "select" => Some(DevCommand::Select { id: value("id")?, value: value("value")? }),
        "attach" => value("path").map(|path| DevCommand::Attach(path.into())),
        "rename" => Some(DevCommand::Rename { id: value("id")?.parse().ok()?, title: value("title")? }),
        "pin" => Some(DevCommand::Pin { id: value("id")?.parse().ok()?, on: value("on").as_deref() != Some("0") }),
        "delete" => value("id")?.parse().ok().map(DevCommand::Delete),
        "search" => Some(DevCommand::Search(value("text").unwrap_or_default())),
        "answer" => Some(DevCommand::Answer {
            option: value("option"),
            confirm: value("confirm").is_some(),
            skip: value("skip").is_some(),
        }),
        "tools" => Some(DevCommand::Tools { group: value("group")?, on: value("on").as_deref() != Some("0") }),
        "compose" => value("text").map(DevCommand::Compose),
        "mention" => value("index")?.parse().ok().map(DevCommand::Mention),
        "settings" => Some(DevCommand::Settings(value("section"))),
        "font" => Some(DevCommand::Font {
            slot: value("slot")?,
            family: value("family"),
            size: value("size").and_then(|size| size.parse().ok()),
        }),
        "changes" => Some(DevCommand::Changes),
        "files" => Some(DevCommand::Files),
        "file" => value("path").map(DevCommand::File),
        "fork" => Some(DevCommand::Fork),
        "stop-task" => value("index")?.parse().ok().map(DevCommand::StopTask),
        "drag-across" => Some(DevCommand::DragAcross(value("answer").and_then(|back| back.parse().ok()).unwrap_or(0))),
        "quote" => Some(DevCommand::Quote),
        "palette" => Some(DevCommand::Palette(value("query"))),
        "file-edit" => Some(DevCommand::FileEdit),
        "file-render" => Some(DevCommand::FileRender),
        "terminal-select" => Some(DevCommand::TerminalSelect {
            row: value("row")?.parse().ok()?,
            from: value("from").and_then(|from| from.parse().ok()).unwrap_or(0),
            to: value("to")?.parse().ok()?,
        }),
        "log" => Some(DevCommand::Log),
        "details" => Some(DevCommand::Details),
        "remotes" => Some(DevCommand::Remotes),
        "fetch" => Some(DevCommand::Fetch),
        "diff-layout" => Some(DevCommand::DiffLayout),
        "tile" => Some(DevCommand::Tile),
        "group" => value("name").map(|name| DevCommand::Group { name, folder: value("folder"), colour: value("colour") }),
        "skill" => Some(DevCommand::Skill { agent: value("agent"), pick: value("pick").and_then(|pick| pick.parse().ok()) }),
        "account" => Some(DevCommand::Account { kind: value("kind")?, server: value("server")?, token: value("token")? }),
        "forge" => Some(DevCommand::Forge {
            folder: value("folder"),
            tab: value("tab"),
            state: value("state"),
            open: value("open").and_then(|number| number.parse().ok()),
            files: value("files").and_then(|at| at.parse().ok()),
            task: value("task").is_some(),
            settings: value("settings").is_some(),
        }),
        "agent-config" => Some(DevCommand::AgentConfig { agent: value("agent")? }),
        "provider" => Some(DevCommand::Provider { bind: value("bind").and_then(|id| id.parse().ok()), edit: value("edit").and_then(|id| id.parse().ok()) }),
        "channel" => Some(DevCommand::Channel {
            tab: value("tab"),
            make: value("name").zip(value("address")).zip(value("token")).map(|((name, address), token)| (name, address, token)),
            connect: value("connect").and_then(|id| id.parse().ok()),
            log: value("log").and_then(|id| id.parse().ok()),
            hook: value("hook"),
            new: value("new").is_some(),
        }),
        "pack" => Some(DevCommand::Pack { pack: value("pack"), pick: value("pick").and_then(|pick| pick.parse().ok()), give: value("give") }),
        "tasks" => Some(DevCommand::Tasks {
            make: value("title").zip(value("prompt")),
            folder: value("folder").and_then(|folder| folder.parse().ok()),
            agent: value("agent"),
            start: value("start").is_some(),
            list: value("list").is_some(),
            settings: value("settings").is_some(),
        }),
        "automations" => Some(DevCommand::Automations {
            make: value("name").zip(value("prompt")),
            folder: value("folder").and_then(|folder| folder.parse().ok()),
            agent: value("agent"),
            cron: value("cron"),
            run: value("run").is_some(),
        }),
        "say" => Some(DevCommand::Say { failed: value("kind").as_deref() == Some("failed"), text: value("text")? }),
        "command" => Some(DevCommand::FolderCommand {
            name: value("name"),
            line: value("line"),
            run: value("run").and_then(|run| run.parse().ok()),
            shell: value("shell"),
        }),
        "usage" => Some(DevCommand::Usage(value("do"))),
        "commit" => Some(DevCommand::Commit {
            index: value("index").and_then(|index| index.parse().ok()).unwrap_or(0),
            file: value("file").and_then(|file| file.parse().ok()),
        }),
        "open-folder" => value("path").map(|path| DevCommand::OpenFolder(path.into())),
        "terminal" => Some(DevCommand::Terminal(value("shell"))),
        "close-terminal" => value("index")?.parse().ok().map(DevCommand::CloseTerminal),
        "type" => value("text").map(DevCommand::Type),
        "tab" => value("index")?.parse().ok().map(DevCommand::Tab),
        "close-tab" => value("index")?.parse().ok().map(DevCommand::CloseTab),
        "bench" => Some(DevCommand::Bench {
            messages: value("messages").and_then(|count| count.parse().ok()).unwrap_or(5000),
            seconds: value("seconds").and_then(|seconds| seconds.parse().ok()).unwrap_or(6.0),
        }),
        _ => None,
    }
}

pub fn dev_commands_in_args(args: &[String]) -> Vec<DevCommand> {
    args.iter().filter_map(|arg| dev_command(arg)).collect()
}

/// Percent-decoding, with `+` as a space. Bytes that do not decode are kept.
fn decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |index: usize| bytes.get(index).and_then(|byte| (*byte as char).to_digit(16));
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (b'+', ..) => {
                out.push(b' ');
                at += 1;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_links_carry_what_a_smoke_test_wants_done() {
        assert_eq!(
            dev_command("codeg://dev/new?folder=3&agent=custom:codeg-fake-agent"),
            Some(DevCommand::New { folder: 3, agent: Some("custom:codeg-fake-agent".into()) })
        );
        assert_eq!(dev_command("codeg://dev/new?folder=3"), Some(DevCommand::New { folder: 3, agent: None }));
        assert_eq!(
            dev_command("codeg://dev/send?text=%E5%86%99%E4%B8%AA%E6%96%87%E4%BB%B6+now%21"),
            Some(DevCommand::Send("写个文件 now!".into()))
        );
        assert_eq!(dev_command("codeg://dev/permit?option=allow"), Some(DevCommand::Permit("allow".into())));
        assert_eq!(dev_command("codeg://dev/stop"), Some(DevCommand::Stop));
        assert_eq!(dev_command("codeg://dev/install"), Some(DevCommand::Install));
        assert_eq!(dev_command("codeg://dev/connect"), Some(DevCommand::Connect));
        assert_eq!(
            dev_command("codeg://dev/select?id=model&value=smart"),
            Some(DevCommand::Select { id: "model".into(), value: "smart".into() })
        );
        assert_eq!(dev_command("codeg://dev/select?id=model"), None);
        assert_eq!(
            dev_command("codeg://dev/rename?id=3&title=%E6%96%B0%E5%90%8D"),
            Some(DevCommand::Rename { id: 3, title: "新名".into() })
        );
        assert_eq!(dev_command("codeg://dev/pin?id=3"), Some(DevCommand::Pin { id: 3, on: true }));
        assert_eq!(dev_command("codeg://dev/pin?id=3&on=0"), Some(DevCommand::Pin { id: 3, on: false }));
        assert_eq!(dev_command("codeg://dev/delete?id=3"), Some(DevCommand::Delete(3)));
        assert_eq!(dev_command("codeg://dev/search?text=abc"), Some(DevCommand::Search("abc".into())));
        assert_eq!(dev_command("codeg://dev/changes"), Some(DevCommand::Changes));
        assert_eq!(dev_command("codeg://dev/settings"), Some(DevCommand::Settings(None)));
        assert_eq!(dev_command("codeg://dev/settings?section=agents"), Some(DevCommand::Settings(Some("agents".into()))));
        assert_eq!(dev_command("codeg://dev/compose?text=%E7%9C%8B%20%40ma"), Some(DevCommand::Compose("看 @ma".into())));
        assert_eq!(dev_command("codeg://dev/mention?index=1"), Some(DevCommand::Mention(1)));
        assert_eq!(dev_command("codeg://dev/tools?group=feedback"), Some(DevCommand::Tools { group: "feedback".into(), on: true }));
        assert_eq!(dev_command("codeg://dev/tools?group=ask&on=0"), Some(DevCommand::Tools { group: "ask".into(), on: false }));
        assert_eq!(
            dev_command("codeg://dev/answer?option=%E9%87%8D%E5%86%99"),
            Some(DevCommand::Answer { option: Some("重写".into()), confirm: false, skip: false })
        );
        assert_eq!(dev_command("codeg://dev/answer?confirm=1"), Some(DevCommand::Answer { option: None, confirm: true, skip: false }));
        assert_eq!(dev_command("codeg://dev/answer?skip=1"), Some(DevCommand::Answer { option: None, confirm: false, skip: true }));
        assert_eq!(
            dev_command("codeg://dev/font?slot=editor&family=Noto%20Sans%20Mono&size=15"),
            Some(DevCommand::Font { slot: "editor".into(), family: Some("Noto Sans Mono".into()), size: Some(15.) })
        );
        assert_eq!(
            dev_command("codeg://dev/font?slot=terminal&size=16"),
            Some(DevCommand::Font { slot: "terminal".into(), family: None, size: Some(16.) })
        );
        assert_eq!(dev_command("codeg://dev/files"), Some(DevCommand::Files));
        assert_eq!(dev_command("codeg://dev/log"), Some(DevCommand::Log));
        assert_eq!(dev_command("codeg://dev/fork"), Some(DevCommand::Fork));
        assert_eq!(dev_command("codeg://dev/stop-task?index=1"), Some(DevCommand::StopTask(1)));
        assert_eq!(dev_command("codeg://dev/drag-across?answer=2"), Some(DevCommand::DragAcross(2)));
        assert_eq!(dev_command("codeg://dev/drag-across"), Some(DevCommand::DragAcross(0)));
        assert_eq!(dev_command("codeg://dev/quote"), Some(DevCommand::Quote));
        assert_eq!(dev_command("codeg://dev/palette?query=main"), Some(DevCommand::Palette(Some("main".into()))));
        assert_eq!(dev_command("codeg://dev/terminal-select?row=2&to=9"), Some(DevCommand::TerminalSelect { row: 2, from: 0, to: 9 }));
        assert_eq!(dev_command("codeg://dev/commit?index=2"), Some(DevCommand::Commit { index: 2, file: None }));
        assert_eq!(dev_command("codeg://dev/commit?file=1"), Some(DevCommand::Commit { index: 0, file: Some(1) }));
        assert_eq!(dev_command("codeg://dev/file?path=src%2F%E5%86%85%E9%83%A8"), Some(DevCommand::File("src/内部".into())));
        assert_eq!(dev_command("codeg://dev/file"), None);
        assert_eq!(dev_command("codeg://dev/command"), Some(DevCommand::FolderCommand { name: None, line: None, run: None, shell: None }));
        assert_eq!(
            dev_command("codeg://dev/command?name=%E6%9E%84%E5%BB%BA&line=make%20all"),
            Some(DevCommand::FolderCommand { name: Some("构建".into()), line: Some("make all".into()), run: None, shell: None })
        );
        assert_eq!(
            dev_command("codeg://dev/command?run=1&shell=%2Fbin%2Fsh"),
            Some(DevCommand::FolderCommand { name: None, line: None, run: Some(1), shell: Some("/bin/sh".into()) })
        );
        assert_eq!(dev_command("codeg://dev/say?text=%E5%A5%BD"), Some(DevCommand::Say { failed: false, text: "好".into() }));
        assert_eq!(dev_command("codeg://dev/say?kind=failed&text=no"), Some(DevCommand::Say { failed: true, text: "no".into() }));
        assert_eq!(dev_command("codeg://dev/say"), None);
        assert_eq!(dev_command("codeg://dev/remotes"), Some(DevCommand::Remotes));
        assert_eq!(dev_command("codeg://dev/fetch"), Some(DevCommand::Fetch));
        assert_eq!(dev_command("codeg://dev/diff-layout"), Some(DevCommand::DiffLayout));
        assert_eq!(dev_command("codeg://dev/tile"), Some(DevCommand::Tile));
        assert_eq!(
            dev_command("codeg://dev/group?name=%E5%B7%A5%E4%BD%9C&folder=api&colour=blue"),
            Some(DevCommand::Group { name: "工作".into(), folder: Some("api".into()), colour: Some("blue".into()) })
        );
        assert_eq!(dev_command("codeg://dev/skill?agent=claude_code&pick=1"), Some(DevCommand::Skill { agent: Some("claude_code".into()), pick: Some(1) }));
        assert_eq!(dev_command("codeg://dev/pack?pack=science&pick=2"), Some(DevCommand::Pack { pack: Some("science".into()), pick: Some(2), give: None }));
        assert_eq!(dev_command("codeg://dev/forge?folder=app&tab=prs&open=7"), Some(DevCommand::Forge { folder: Some("app".into()), tab: Some("prs".into()), state: None, open: Some(7), files: None, task: false, settings: false }));
        assert_eq!(dev_command("codeg://dev/account?kind=gitea&server=http%3A%2F%2F127.0.0.1%3A9&token=t"), Some(DevCommand::Account { kind: "gitea".into(), server: "http://127.0.0.1:9".into(), token: "t".into() }));
        assert_eq!(dev_command("codeg://dev/account?kind=gitea"), None);
        assert_eq!(dev_command("codeg://dev/agent-config?agent=codex"), Some(DevCommand::AgentConfig { agent: "codex".into() }));
        assert_eq!(dev_command("codeg://dev/agent-config"), None);
        assert_eq!(dev_command("codeg://dev/provider?bind=2"), Some(DevCommand::Provider { bind: Some(2), edit: None }));
        assert_eq!(
            dev_command("codeg://dev/channel?tab=events&connect=3&new=1"),
            Some(DevCommand::Channel { tab: Some("events".into()), make: None, connect: Some(3), log: None, hook: None, new: true })
        );
        assert_eq!(
            dev_command("codeg://dev/channel?name=bot&address=http%3A%2F%2F127.0.0.1%3A9&token=t"),
            Some(DevCommand::Channel { tab: None, make: Some(("bot".into(), "http://127.0.0.1:9".into(), "t".into())), connect: None, log: None, hook: None, new: false })
        );
        assert_eq!(dev_command("codeg://dev/pack?give=claude_code"), Some(DevCommand::Pack { pack: None, pick: None, give: Some("claude_code".into()) }));
        assert_eq!(dev_command("codeg://dev/tasks"), Some(DevCommand::Tasks { make: None, folder: None, agent: None, start: false, list: false, settings: false }));
        assert_eq!(
            dev_command("codeg://dev/tasks?title=t&prompt=do%20it&folder=2"),
            Some(DevCommand::Tasks { make: Some(("t".into(), "do it".into())), folder: Some(2), agent: None, start: false, list: false, settings: false })
        );
        assert_eq!(dev_command("codeg://dev/tasks?start=1"), Some(DevCommand::Tasks { make: None, folder: None, agent: None, start: true, list: false, settings: false }));
        assert_eq!(dev_command("codeg://dev/automations"), Some(DevCommand::Automations { make: None, folder: None, agent: None, cron: None, run: false }));
        assert_eq!(
            dev_command("codeg://dev/automations?name=n&prompt=do%20it&folder=1&agent=custom:x&cron=0%209%20*%20*%20*"),
            Some(DevCommand::Automations { make: Some(("n".into(), "do it".into())), folder: Some(1), agent: Some("custom:x".into()), cron: Some("0 9 * * *".into()), run: false })
        );
        assert_eq!(dev_command("codeg://dev/automations?run=1"), Some(DevCommand::Automations { make: None, folder: None, agent: None, cron: None, run: true }));
        assert_eq!(dev_command("codeg://dev/terminal"), Some(DevCommand::Terminal(None)));
        assert_eq!(dev_command("codeg://dev/terminal?shell=%2Fbin%2Fsh"), Some(DevCommand::Terminal(Some("/bin/sh".into()))));
        // A carriage return is how Enter is typed.
        assert_eq!(dev_command("codeg://dev/type?text=ls%0D"), Some(DevCommand::Type("ls\r".into())));
        assert_eq!(dev_command("codeg://dev/tab?index=2"), Some(DevCommand::Tab(2)));
        assert_eq!(dev_command("codeg://dev/close-tab?index=0"), Some(DevCommand::CloseTab(0)));
        assert_eq!(dev_command("codeg://dev/tab?index=x"), None);
        assert_eq!(
            dev_command("codeg://dev/bench?messages=200"),
            Some(DevCommand::Bench { messages: 200, seconds: 6.0 })
        );
        assert_eq!(
            dev_command("codeg://dev/attach?path=%2Ftmp%2Fa%20shot.png"),
            Some(DevCommand::Attach("/tmp/a shot.png".into()))
        );
        // Not a dev link, an unknown verb, a missing argument.
        assert_eq!(dev_command("codeg://session/3"), None);
        assert_eq!(dev_command("codeg://dev/quit"), None);
        assert_eq!(dev_command("codeg://dev/new"), None);
        // A stray percent sign is text, not an error.
        assert_eq!(dev_command("codeg://dev/send?text=100%"), Some(DevCommand::Send("100%".into())));
    }

    #[test]
    fn the_documented_forms_are_told_apart() {
        for names_one in [
            "codeg://session/214",
            "codeg://session/214/",
            "codeg://workspace?conversationId=214",
            "codeg://workspace?folderId=3&conversationId=214&agent=grok",
            // An agent's own id for the session.
            "codeg://session/0193c0de-aaaa-7bbb-8ccc-ddddeeeeffff",
        ] {
            assert!(names_a_conversation(names_one), "{names_one}");
        }
        for names_none in [
            // Shows the workspace without changing the tab.
            "codeg://open",
            "codeg://",
            // This build's own, for the smoke tests.
            "codeg://dev/new",
            "https://example.com/session/214",
            "--data-dir",
        ] {
            assert!(!names_a_conversation(names_none), "{names_none}");
        }
    }

    #[test]
    fn a_launch_is_searched_for_its_link() {
        let args = ["codeg-native".to_string(), "--data-dir".into(), "/x".into(), "codeg://session/7".into()];
        assert_eq!(conversation_in_args(&args).as_deref(), Some("codeg://session/7"));
        assert_eq!(conversation_in_args(&args[..3]), None);
    }
}
