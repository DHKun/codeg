//! One conversation: the turns the agent's own session file holds, and
//! after them whatever this view's own session with the agent adds — the
//! prompt box, the answer as it streams, tool calls, permission requests.
//!
//! Opening a stored conversation starts no agent process: its session is
//! opened by the first prompt, or by asking for it. A new conversation
//! opens its session at once, so that the agent's selectors (model, mode)
//! are there to be set before the first prompt.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use codeg_lib::acp::types::{ConnectionStatus, PermissionOptionInfo, PromptInputBlock, SessionConfigKindInfo};
use codeg_lib::acp::EventEnvelope;
use codeg_lib::models::message::{ContentBlock, MessageTurn, TurnRole};
use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, IndentInline, InputEvent, MoveDown, MoveUp, Textarea, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, Theme};
use gpui_kit::base::TextSelection;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::asking::Asking;
use crate::attach::{self, FileRef};
use crate::compaction::Compaction;
use crate::core::{Attached, ConnectError, Core, Selector};
use crate::i18n::Catalog;
use crate::live::{selected_name, Delegation, DelegationOutcome, Live};
use crate::picture;
use crate::tool::{self, DiffLine, ToolInput};

/// Lines of a tool's input and output shown before the rest is cut, and
/// how many of the output are shown once its card is opened.
pub const INPUT_LINES: usize = 6;
pub const OUTPUT_LINES: usize = 14;
pub const OPENED_LINES: usize = 400;
/// Unchanged lines shown on each side of a change.
const DIFF_CONTEXT: usize = 2;
/// Lines of thinking shown while it is still coming in: the latest ones.
const THINKING_LINES: usize = 6;

/// One thing to draw in the transcript.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    User { text: SharedString, images: Vec<Arc<Image>> },
    Assistant { markdown: SharedString },
    Thinking { text: SharedString },
    /// `output` is everything the tool returned; how much of it is shown is
    /// the card's business.
    Tool {
        name: SharedString,
        input: Option<ToolInput>,
        output: Option<SharedString>,
        failed: bool,
        done: bool,
        /// Pictures the tool gave back: a picture file it read, one it made.
        images: Vec<Arc<Image>>,
    },
    System { text: SharedString },
    /// Where the agent let go of the early part of the conversation to make
    /// room, keeping a summary: a line across the conversation, not a tool
    /// call. `summary` is what it kept, where it says its output is that.
    Compaction { read: Compaction, summary: Option<SharedString>, failed: bool, done: bool },
    /// Under a reply read from the store: what it cost.
    Stats(Stats),
}

/// The words an exported conversation is headed and divided with.
pub struct ExportLabels {
    pub agent: String,
    pub model: String,
    pub tokens: String,
    /// The names of the four counts: read, written, read from the cache, written to it.
    pub counts: [String; 4],
    pub user: String,
    pub assistant: String,
    pub system: String,
    pub result: String,
    pub error: String,
    /// What is written where the agent compacted the conversation.
    pub compacted: String,
}

/// How much of what a tool returned goes into an export.
const EXPORTED_OUTPUT_LINES: usize = 40;

/// What a conversation is exported as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exported {
    Markdown,
    /// A page a browser opens, with nothing beside it: its style is in it.
    Html,
}

impl Exported {
    /// The kind a file of this name is: a page when it is named as one.
    pub fn of(path: &std::path::Path) -> Exported {
        match path.extension().and_then(|extension| extension.to_str()).map(str::to_lowercase).as_deref() {
            Some("html" | "htm") => Exported::Html,
            _ => Exported::Markdown,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Exported::Markdown => "md",
            Exported::Html => "html",
        }
    }
}

/// The few rules an exported page is drawn by: readable in a browser's
/// light or dark, code and tables as such, nothing fetched from anywhere.
const PAGE_STYLE: &str = "\
:root{color-scheme:light dark}\
body{font:16px/1.6 system-ui,sans-serif;max-width:52rem;margin:2rem auto;padding:0 1rem}\
h1{font-size:1.6rem}h2{font-size:1.15rem;margin-top:2rem;border-bottom:1px solid #8884;padding-bottom:.2rem}\
pre{background:#8881;padding:.8rem;border-radius:6px;overflow:auto}\
code{font:.9em ui-monospace,monospace}:not(pre)>code{background:#8882;padding:.1em .3em;border-radius:4px}\
blockquote{margin:1rem 0;padding:.1rem 1rem;border-left:3px solid #8886;color:#888}\
table{border-collapse:collapse}td,th{border:1px solid #8886;padding:.3rem .6rem}\
hr{border:0;border-top:1px solid #8886;margin:2rem 0}img{max-width:100%}";

/// A conversation's Markdown as a page: the same text, read as the
/// Markdown the toolkit shows (tables, task lists, strike-through), in a
/// document of its own. Markup inside the conversation stays text: what an
/// agent wrote is shown, never run.
pub fn html_of(title: &str, markdown: &str) -> String {
    let escaped = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body = markdown::to_html_with_options(markdown, &markdown::Options::gfm()).unwrap_or_else(|_| format!("<pre>{}</pre>", escaped(markdown)));
    format!("<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>{PAGE_STYLE}</style>\n</head>\n<body>\n{body}</body>\n</html>\n", escaped(title))
}

/// A fence long enough to hold `text`, which may have fences of its own.
fn fence_for(text: &str) -> String {
    let longest = text.lines().map(|line| line.trim_start().chars().take_while(|letter| *letter == '`').count()).max().unwrap_or(0);
    "`".repeat(longest.max(2) + 1)
}

/// A conversation as a Markdown document: its title, who answered and
/// what it cost, then what was said and done, in order. What the agent
/// thought to itself is left out, and so are pictures; what a tool
/// returned is cut to its first lines.
pub fn markdown_of(title: &str, agent: &str, items: &[Item], labels: &ExportLabels) -> String {
    let mut out = format!("# {title}\n\n- {}: {agent}\n", labels.agent);
    let stats: Vec<&Stats> = items.iter().filter_map(|item| if let Item::Stats(stats) = item { Some(stats) } else { None }).collect();
    if let Some(model) = stats.iter().rev().find_map(|stats| stats.model.clone()) {
        out.push_str(&format!("- {}: {model}\n", labels.model));
    }
    let mut total = [0u64; 4];
    for tokens in stats.iter().filter_map(|stats| stats.tokens) {
        for (sum, count) in total.iter_mut().zip(tokens) {
            *sum += count;
        }
    }
    if total.iter().any(|count| *count > 0) {
        let counts: Vec<String> = labels.counts.iter().zip(total).map(|(name, count)| format!("{name} {count}")).collect();
        out.push_str(&format!("- {}: {}\n", labels.tokens, counts.join(" · ")));
    }
    for item in items {
        match item {
            Item::User { text, .. } => out.push_str(&format!("\n## {}\n\n{}\n", labels.user, text.trim_end())),
            Item::Assistant { markdown } => out.push_str(&format!("\n## {}\n\n{}\n", labels.assistant, markdown.trim_end())),
            Item::System { text } => out.push_str(&format!("\n> {}: {}\n", labels.system, text.trim().replace('\n', "\n> "))),
            Item::Compaction { read, summary, .. } => {
                out.push_str(&format!("\n---\n\n> {}", labels.compacted));
                if let Some((before, after)) = read.shrank() {
                    out.push_str(&format!(": {} → {}", crate::compaction::grouped(before), crate::compaction::grouped(after)));
                }
                out.push('\n');
                if let Some(summary) = summary.as_ref().filter(|summary| !summary.trim().is_empty()) {
                    out.push_str(&format!("\n{}\n", summary.trim_end()));
                }
            }
            Item::Tool { name, input, output, failed, .. } => {
                let about = match input {
                    Some(ToolInput::Command(command)) => command.to_string(),
                    Some(ToolInput::Read { path }) | Some(ToolInput::Edit { path, .. }) => path.to_string(),
                    Some(ToolInput::Search { query, .. }) => query.to_string(),
                    Some(ToolInput::Fetch(address)) => address.to_string(),
                    Some(ToolInput::Companion { about, .. }) => about.to_string(),
                    Some(ToolInput::Other(_)) | None => String::new(),
                };
                let about = about.lines().next().unwrap_or_default();
                out.push_str(&format!("\n**{name}**"));
                if !about.is_empty() {
                    let fence = "`".repeat(about.matches('`').count().min(1) + 1);
                    out.push_str(&format!(" {fence}{about}{fence}"));
                }
                out.push('\n');
                if let Some(output) = output.as_ref().filter(|output| !output.trim().is_empty()) {
                    let lines: Vec<&str> = output.trim_end().lines().collect();
                    let shown = lines.iter().take(EXPORTED_OUTPUT_LINES).copied().collect::<Vec<_>>().join("\n");
                    let fence = fence_for(&shown);
                    out.push_str(&format!("\n{}:\n\n{fence}\n{shown}\n", if *failed { &labels.error } else { &labels.result }));
                    if lines.len() > EXPORTED_OUTPUT_LINES {
                        out.push_str(&format!("… (+{})\n", lines.len() - EXPORTED_OUTPUT_LINES));
                    }
                    out.push_str(&format!("{fence}\n"));
                }
            }
            Item::Thinking { .. } | Item::Stats(_) => {}
        }
    }
    out
}

/// What a reply cost, as the agent's own record of it says: every part an
/// agent may or may not keep.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub model: Option<SharedString>,
    pub took_ms: Option<u64>,
    /// Tokens: read, written, read from the cache, written to it.
    pub tokens: Option<[u64; 4]>,
    pub ended: Option<chrono::DateTime<chrono::Utc>>,
}

impl Stats {
    /// Add what one more stored turn of the reply says.
    fn add(&mut self, turn: &MessageTurn) {
        if let Some(model) = turn.model.as_deref().filter(|model| !model.trim().is_empty()) {
            self.model = Some(model.to_string().into());
        }
        if let Some(took) = turn.duration_ms.filter(|took| *took > 0) {
            self.took_ms = Some(self.took_ms.unwrap_or(0) + took);
        }
        if let Some(usage) = &turn.usage {
            let said = [usage.input_tokens, usage.output_tokens, usage.cache_read_input_tokens, usage.cache_creation_input_tokens];
            // All zeroes is an agent that does not say, not a reply that cost nothing.
            if said.iter().any(|count| *count > 0) {
                let sum = self.tokens.get_or_insert([0; 4]);
                for (total, count) in sum.iter_mut().zip(said) {
                    *total += count;
                }
            }
        }
        self.ended = turn.completed_at.or(self.ended);
    }

    fn is_empty(&self) -> bool {
        self.model.is_none() && self.took_ms.is_none() && self.tokens.is_none()
    }
}

/// A count of tokens, short: `950`, `1.2k`, `34k`, `1.2M`.
pub fn short_count(count: u64) -> String {
    let scaled = |value: f64, unit: &str| match value < 10.0 {
        // One decimal while it says something; `1.0k` is `1k`.
        true => format!("{}{unit}", (value * 10.0).round() / 10.0),
        false => format!("{}{unit}", value.round()),
    };
    match count {
        0..=999 => count.to_string(),
        1_000..=999_999 => scaled(count as f64 / 1e3, "k"),
        _ => scaled(count as f64 / 1e6, "M"),
    }
}

/// A length of time in the catalog's words, with no more than two units:
/// `5 秒`, `1 分钟 5 秒`, `2 小时 3 分钟`.
pub fn how_long(catalog: &Catalog, seconds: u64) -> String {
    let unit = |key: &str, value: u64| catalog.tf(&format!("Folder.chat.liveTurnStats.{key}"), &[("value", crate::i18n::Arg::Number(value as f64))]);
    let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => unit("elapsedSeconds", rest),
        (0, _) if rest == 0 => unit("elapsedMinutes", minutes),
        (0, _) => format!("{} {}", unit("elapsedMinutes", minutes), unit("elapsedSeconds", rest)),
        (_, 0) => unit("elapsedHours", hours),
        _ => format!("{} {}", unit("elapsedHours", hours), unit("elapsedMinutes", minutes)),
    }
}

/// The stored turn that the `nth` answer reading `markdown` belongs to,
/// counting from one: how an answer on screen is named to the core, which
/// knows turns and not what the screen made of them.
pub fn turn_of_answer(turns: &[MessageTurn], markdown: &str, nth: usize) -> Option<String> {
    turns
        .iter()
        .filter(|turn| matches!(turn.role, TurnRole::Assistant))
        .flat_map(|turn| turn.blocks.iter().map(move |block| (turn, block)))
        .filter(|(_, block)| matches!(block, ContentBlock::Text { text } if text == markdown))
        .nth(nth.checked_sub(1)?)
        .map(|(turn, _)| turn.id.clone())
}

/// Turn the stored turns into transcript items: one per text, thinking or
/// tool block, with each tool's result folded into the call it answers.
pub fn items_from_turns(turns: &[MessageTurn]) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    // A reply is every assistant turn up to the user's next words: what it
    // cost is added up over them and shown once, under the last of it.
    let mut reply = Stats::default();
    let close = |reply: &mut Stats, items: &mut Vec<Item>| {
        let stats = std::mem::take(reply);
        if !stats.is_empty() {
            items.push(Item::Stats(stats));
        }
    };
    for turn in turns {
        let speaks = turn.blocks.iter().any(|block| match block {
            ContentBlock::Text { text } => !text.trim().is_empty(),
            ContentBlock::Image { .. } => true,
            _ => false,
        });
        match turn.role {
            TurnRole::Assistant => reply.add(turn),
            // A user turn that only carries tool results is part of the reply.
            TurnRole::User if speaks => close(&mut reply, &mut items),
            _ => {}
        }
        let mut images: Vec<Arc<Image>> = Vec::new();
        let mut texts: Vec<&str> = Vec::new();
        for block in &turn.blocks {
            match block {
                ContentBlock::Text { text } if matches!(turn.role, TurnRole::Assistant) => {
                    if !text.trim().is_empty() {
                        items.push(Item::Assistant { markdown: text.clone().into() });
                    }
                }
                ContentBlock::Text { text } => texts.push(text),
                ContentBlock::Image { data, mime_type, .. } => images.extend(picture::from_base64(data, mime_type)),
                // A picture the agent made: a tool call of its own, with what
                // it was asked to draw (as the agent reworded it) as its output.
                ContentBlock::ImageGeneration { revised_prompt, image } => items.push(Item::Tool {
                    name: "Image generation".into(),
                    input: None,
                    output: revised_prompt.clone().filter(|prompt| !prompt.trim().is_empty()).map(Into::into),
                    failed: false,
                    done: image.is_some(),
                    images: image.iter().filter_map(|image| picture::from_base64(&image.data, &image.mime_type)).collect(),
                }),
                ContentBlock::Thinking { text } => {
                    if !text.trim().is_empty() {
                        items.push(Item::Thinking { text: text.clone().into() });
                    }
                }
                ContentBlock::ToolUse { tool_use_id, tool_name, input_preview, status, meta } => {
                    if let Some(id) = tool_use_id {
                        calls.insert(id.clone(), items.len());
                    }
                    // Not a tool at all, but the mark of a compaction. In what
                    // is read back it is over unless it says it is not.
                    if let Some(read) = Compaction::read(meta.as_ref()) {
                        items.push(Item::Compaction {
                            failed: read.error.is_some() || status.as_deref() == Some("failed"),
                            done: !matches!(status.as_deref(), Some("pending" | "in_progress")),
                            read,
                            summary: None,
                        });
                        continue;
                    }
                    items.push(Item::Tool {
                        name: tool_name.clone().into(),
                        input: input_preview.as_deref().map(|raw| tool::parse_input(tool::classify(tool_name), raw)),
                        output: None,
                        failed: status.as_deref() == Some("failed"),
                        done: false,
                        images: vec![],
                    });
                }
                ContentBlock::ToolResult { tool_use_id, output_preview, is_error, images: pictures, .. } => {
                    let shown: Option<SharedString> = output_preview.clone().map(Into::into);
                    let pictures: Vec<Arc<Image>> =
                        pictures.iter().filter_map(|image| picture::from_base64(&image.data, &image.mime_type)).collect();
                    let call = tool_use_id.as_ref().and_then(|id| calls.get(id)).copied();
                    match call.and_then(|index| items.get_mut(index)) {
                        Some(Item::Tool { output, failed, done, images, .. }) => {
                            *output = shown;
                            *failed = *failed || *is_error;
                            *done = true;
                            *images = pictures;
                        }
                        Some(Item::Compaction { read, summary, failed, done }) => {
                            if read.has_summary {
                                *summary = shown.filter(|kept| !kept.trim().is_empty());
                            }
                            *failed = *failed || *is_error;
                            *done = true;
                        }
                        // A result whose call is not on this page.
                        _ => items.push(Item::Tool {
                            name: "".into(),
                            input: None,
                            output: shown,
                            failed: *is_error,
                            done: true,
                            images: pictures,
                        }),
                    }
                }
            }
        }
        let text = texts.join("\n").trim().to_string();
        if !text.is_empty() || !images.is_empty() {
            match turn.role {
                TurnRole::User => items.push(Item::User { text: text.into(), images }),
                TurnRole::System => items.push(Item::System { text: text.into() }),
                TurnRole::Assistant => {}
            }
        }
    }
    close(&mut reply, &mut items);
    items
}

/// A user message longer than this is shown cut, with the way to see all of it.
const LONG_MESSAGE_LINES: usize = 12;
const LONG_MESSAGE_CHARS: usize = 1500;

/// `text` cut to what a long message shows before it is opened, or `None`
/// when it is short enough to show whole.
pub fn cut_long_message(text: &str) -> Option<String> {
    let lines = text.lines().count();
    if lines <= LONG_MESSAGE_LINES && text.chars().count() <= LONG_MESSAGE_CHARS {
        return None;
    }
    let kept: String = text.lines().take(LONG_MESSAGE_LINES).collect::<Vec<_>>().join("\n");
    Some(kept.chars().take(LONG_MESSAGE_CHARS).collect::<String>() + "…")
}

/// The first `lines` lines of `text`, with a mark where the rest was cut.
pub fn clip(text: &str, lines: usize) -> SharedString {
    let mut kept: Vec<&str> = text.lines().take(lines + 1).collect();
    if kept.len() > lines {
        kept.truncate(lines);
        kept.push("…");
    }
    kept.join("\n").into()
}

enum Load {
    Loading,
    Ready,
    Failed(String),
}

/// What a view is about: a stored conversation, or one that will exist once
/// its first prompt is sent (`conversation_id` is `None` until then).
#[derive(Clone, Debug)]
pub struct Subject {
    pub conversation_id: Option<i32>,
    pub folder_id: i32,
    pub working_dir: Option<String>,
    pub agent: AgentType,
    /// The agent's own id for the session, when there is one to pick up.
    pub external_id: Option<String>,
    pub title: Option<String>,
    pub branch: Option<String>,
}

/// What the window around a view needs to hear about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationEvent {
    /// A new conversation got its row in the database.
    Linked(i32),
    /// The turn that was running is over.
    Settled,
    /// What a tab shows of the conversation changed: whether a turn is
    /// running, whether it waits for the user, its title.
    Changed,
    /// The user asked to see another conversation: the one an agent that
    /// was handed work is doing it in.
    Open(i32),
    /// The session was branched: this conversation is the branch now, and
    /// the row named keeps the session as it was.
    Forked(i32),
    /// The user asked for a task to be made out of the answer at this
    /// place of what is shown.
    MakeTask(usize),
}

/// Where the view's own session stands, as far as the view drives it. Once
/// a connection exists its status comes from the session itself.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Connecting,
    /// The agent's adapter is missing; the user is offered the install.
    NotInstalled(SharedString),
    Installing,
}

/// The session a view is on. One the view opened is its own: dropping it
/// closes the session, so a view that goes away never leaves an agent
/// process behind. One it found running and joined (a task's, an
/// automation's, one a window that has gone left at work) is not: it was
/// running before the view came and goes on after it has gone.
struct Connection {
    id: String,
    core: Arc<Core>,
    own: bool,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.own {
            return;
        }
        let (core, id) = (self.core.clone(), std::mem::take(&mut self.id));
        self.core.spawn(async move { core.disconnect(&id).await });
    }
}

/// The stored turns that are not the running turn's.
///
/// A conversation that is at work has the turn it is in the middle of
/// half-written in its record, and the same turn comes whole from the
/// session itself: shown from both it would be there twice. `prompt` is
/// what the running turn was asked, as the session holds it; `marked` is
/// the id of the stored turn the core found that prompt in.
///
/// - Marked: everything from that turn on is the running turn's.
/// - Not marked, but the last thing asked in the record is the same
///   prompt: the same, from there.
/// - No prompt held at all (a turn something other than a prompt began):
///   what was last asked stays, and what follows it is the running turn's.
/// - Otherwise the record has not got to the running turn yet: all of it stays.
pub fn before_the_running_turn(mut turns: Vec<MessageTurn>, marked: Option<&str>, prompt: Option<&str>) -> Vec<MessageTurn> {
    let asked = |turn: &MessageTurn| -> String {
        let texts: Vec<&str> = turn.blocks.iter().filter_map(|block| match block { ContentBlock::Text { text } => Some(text.as_str()), _ => None }).collect();
        texts.join("\n").trim().to_string()
    };
    // A user turn that only carries tool results asks nothing.
    let last_asked = turns.iter().rposition(|turn| matches!(turn.role, TurnRole::User) && !asked(turn).is_empty());
    let from = match (marked.and_then(|id| turns.iter().position(|turn| turn.id == id)), prompt, last_asked) {
        (Some(at), _, _) => Some(at),
        (None, Some(prompt), Some(at)) if asked(&turns[at]) == prompt.trim() => Some(at),
        (None, None, Some(at)) => Some(at + 1),
        _ => None,
    };
    if let Some(from) = from {
        turns.truncate(from);
    }
    turns
}

enum Incoming {
    Event(Arc<EventEnvelope>),
    /// The view fell so far behind that the core dropped events.
    Lagged,
    Closed,
}

/// A prompt on its way out: what was typed, and the images and files
/// attached to it.
#[derive(Clone, Debug, Default)]
struct Outgoing {
    text: String,
    images: Vec<Arc<Image>>,
    files: Vec<FileRef>,
}

/// How many files an `@` offers at once.
const MENTION_CHOICES: usize = 8;

/// What is offered for the `@name` or `/name` being typed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mention {
    /// Where the `@` or `/` is in the composer's text, and where the cursor is.
    at: usize,
    cursor: usize,
    /// Files: paths from the conversation's folder, best first. Commands:
    /// their names, as the agent offers them.
    choices: Vec<String>,
    /// For commands, what each does. Empty for files.
    about: Vec<String>,
    /// Whether these are the agent's commands rather than files.
    commands: bool,
    /// The one Enter takes.
    chosen: usize,
}

/// A file that goes, or went, with a prompt: its name in a small frame.
fn file_chip(file: &FileRef, theme: &Theme) -> impl IntoElement {
    h_flex()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .text_xs()
        .child(div().text_color(theme.muted_foreground).child("@"))
        .child(file.name.clone())
}

/// The assistant text being streamed, parsed as it grows instead of from
/// the start on every chunk.
struct Streaming {
    /// Index into the live items.
    at: usize,
    view: Entity<TextViewState>,
    pushed: usize,
}

/// A scroll through the transcript at a steady pace, timing every frame,
/// to see whether a long conversation keeps up with the display.
struct Bench {
    until: Instant,
    last_frame: Option<Instant>,
    /// Milliseconds between one frame and the next.
    frames: Vec<f32>,
    /// Pixels moved per second; the direction turns at either end.
    speed: f32,
}

/// A made-up transcript of `count` items of every kind, the same every
/// time: what [`ConversationView::bench`] scrolls through.
pub fn sample_items(count: usize) -> Vec<Item> {
    let code = "```rust\nfn total(values: &[u32]) -> u32 {\n    values.iter().sum() // 求和\n}\n```";
    let table = "| 文件 | 行数 |\n|---|---|\n| main.rs | 120 |\n| lib.rs | 48 |";
    (0..count)
        .map(|n| match n % 8 {
            0 => Item::User { text: format!("第 {n} 问：这个模块 handles retries 吗？\n顺便看一下日志。").into(), images: vec![] },
            1 => Item::Thinking { text: format!("先看调用链，再看第 {n} 处的重试逻辑。\n可能和超时有关。").into() },
            2 | 6 => Item::Assistant {
                markdown: format!(
                    "## 第 {n} 段\n\n这里是一段**中英混排**的说明，mentioning `retry_with_backoff` 和 🎉。\n\n- 第一点：超时是 30 秒\n- 第二点：最多重试 3 次\n\n{}",
                    if n % 16 == 2 { code } else { table }
                )
                .into(),
            },
            3 => Item::Tool {
                name: "Bash".into(),
                input: Some(ToolInput::Command(format!("cargo test --lib case_{n}").into())),
                output: Some((0..30).map(|line| format!("test case_{n}_{line} ... ok\n")).collect::<String>().into()),
                failed: false,
                done: true,
                images: vec![],
            },
            4 => Item::Tool {
                name: "Edit".into(),
                input: Some(ToolInput::Edit {
                    path: format!("/w/src/module_{n}.rs").into(),
                    removed: "fn retry() {\n    attempt();\n}".into(),
                    added: "fn retry() {\n    for _ in 0..3 {\n        attempt();\n    }\n}".into(),
                }),
                output: None,
                failed: n % 40 == 4,
                done: true,
                images: vec![],
            },
            5 => Item::Tool {
                name: "Read".into(),
                input: Some(ToolInput::Read { path: format!("/w/src/module_{n}.rs").into() }),
                output: Some("fn retry() {}\n".into()),
                failed: false,
                done: true,
                images: vec![],
            },
            _ => Item::Assistant { markdown: format!("第 {n} 段的结论：改好了，测试通过。").into() },
        })
        .collect()
}

/// How often an open session tells the core it is still wanted. The core
/// closes a connection nobody has touched for a minute.
const HEARTBEAT: Duration = Duration::from_secs(20);
/// Events arrive far faster than frames; they are applied in batches this
/// far apart so a burst costs one layout.
const BATCH: Duration = Duration::from_millis(30);

pub struct ConversationView {
    core: Arc<Core>,
    subject: Subject,
    catalog: Rc<Catalog>,
    /// Agents a conversation that has not started yet can still switch to.
    choices: Vec<AgentType>,
    /// The turns the agent's session file holds.
    history: Vec<Item>,
    /// What this view's own sessions have added since.
    live: Live,
    stream: Option<Streaming>,
    list: ListState,
    load: Load,
    composer: Entity<TextareaState>,
    phase: Phase,
    connection: Option<Connection>,
    /// Images waiting to go out with the next prompt.
    attachments: Vec<Arc<Image>>,
    /// Files that go with the next prompt, as links to them.
    files: Vec<FileRef>,
    /// What an `@` being typed offers. `None` when none is being typed.
    mention: Option<Mention>,
    /// The folder's files, read the first time an `@` is typed and again
    /// after each turn (an agent may have added some).
    folder_files: Option<Rc<Vec<String>>>,
    folder_files_asked: bool,
    /// Sent before the session was up; goes out as soon as it is.
    queued: Option<Outgoing>,
    /// Sent while a turn was running: lined up behind it, and sent one at
    /// a time as each turn ends.
    later: std::collections::VecDeque<Outgoing>,
    /// A prompt has gone to the core and its turn has not been seen to
    /// start yet: nothing else is to go out in between.
    handed_over: bool,
    /// A prompt that could not be sent after all, on its way back into the
    /// composer rather than lost.
    returned: Option<Outgoing>,
    /// Something the view itself could not do (connect, send, answer).
    failure: Option<SharedString>,
    /// How far the user is through the questions the agent asked.
    asking: Option<Asking>,
    /// The connection it has been asked of whether its agent takes notes.
    notes_asked_of: Option<String>,
    /// The plan's steps are shown, not only how far it is.
    plan_opened: bool,
    /// The session is being branched: one branch at a time.
    forking: bool,
    /// A branch asked for when no session was open: made once one is, at
    /// the place named.
    fork_wanted: Option<Option<usize>>,
    /// The background tasks the agent has been asked to stop and has not
    /// answered about yet.
    stopping: HashSet<String>,
    /// What is selected in the transcript, as last seen: kept after the
    /// selection itself goes, so that pressing a button to use it (which
    /// takes the selection away) still finds it.
    selected: Option<SharedString>,
    /// When the turn that is running began, and how long the last one took.
    turn_began: Option<Instant>,
    last_took: Option<Duration>,
    /// Redraws once a second while a turn runs, for the time it has taken.
    _clock: Option<Task<()>>,
    /// How much handed-on work was last logged: all of it, and what has ended.
    logged_handed_on: (usize, usize),
    /// The tool cards the user opened to see all of, by place in the list.
    opened: HashSet<usize>,
    bench: Option<Bench>,
    /// Whether this is the conversation in front. One that is not keeps its
    /// session only while a turn runs; an idle one is left for the core to
    /// close, and reopened by the next prompt.
    visible: bool,
    /// What the tab last showed, to tell when it has to be drawn again.
    shown_to_tab: (bool, bool),
    /// The selectors last written to the log, so that they are only when they change.
    logged_selectors: Vec<String>,
    _load: Task<()>,
    _pump: Option<Task<()>>,
    _heartbeat: Option<Task<()>>,
    _composer: Subscription,
}

impl EventEmitter<ConversationEvent> for ConversationView {}

impl ConversationView {
    pub fn new(
        core: Arc<Core>,
        subject: Subject,
        catalog: Rc<Catalog>,
        choices: Vec<AgentType>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let load = match subject.conversation_id {
            Some(id) => Self::load_history(core.clone(), id, cx),
            None => Task::ready(()),
        };
        let placeholder = catalog.t("Folder.chat.messageInput.askAnything");
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(placeholder).auto_grow(2, 10).submit_on_enter(true)
        });
        // Enter sends; Shift+Enter is a new line, which the input handles.
        let on_enter = cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| match event {
            // With files offered for an `@`, Enter takes the chosen one.
            InputEvent::PressEnter { shift: false, .. } => match this.mention.as_ref().filter(|mention| !mention.choices.is_empty()) {
                Some(mention) => {
                    let chosen = mention.chosen;
                    this.pick_mention(chosen, window, cx);
                }
                None => this.send(window, cx),
            },
            InputEvent::Change => this.sync_mention(cx),
            _ => {}
        });
        composer.update(cx, |state, cx| state.focus(window, cx));
        let starts_new = subject.conversation_id.is_none();
        let mut view = Self {
            core,
            load: if subject.conversation_id.is_some() { Load::Loading } else { Load::Ready },
            subject,
            catalog,
            choices,
            history: Vec::new(),
            live: Live::default(),
            stream: None,
            // Opens on the latest turn, as a chat does.
            list: ListState::new(0, ListAlignment::Bottom, px(1000.)),
            composer,
            phase: Phase::Idle,
            connection: None,
            attachments: Vec::new(),
            files: Vec::new(),
            mention: None,
            folder_files: None,
            folder_files_asked: false,
            queued: None,
            later: Default::default(),
            handed_over: false,
            returned: None,
            failure: None,
            asking: None,
            notes_asked_of: None,
            plan_opened: false,
            forking: false,
            fork_wanted: None,
            stopping: HashSet::new(),
            selected: None,
            turn_began: None,
            last_took: None,
            _clock: None,
            logged_handed_on: (0, 0),
            opened: HashSet::new(),
            bench: None,
            visible: true,
            shown_to_tab: (false, false),
            logged_selectors: Vec::new(),
            _load: load,
            _pump: None,
            _heartbeat: None,
            _composer: on_enter,
        };
        if starts_new {
            view.connect(cx);
        }
        view
    }

    /// Read a stored conversation; and where its session is running now
    /// (at work for a task, or left so by a window that has gone), join it,
    /// so that what it does is seen as it does it.
    fn load_history(core: Arc<Core>, id: i32, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let loaded = core.spawn({
                let core = core.clone();
                async move {
                    // The session first, its record after: what the session
                    // says of the running turn is what decides how much of
                    // the record is shown.
                    let running = match core.running_connection(id).await {
                        Some(connection) => core.attach(&connection).await.map(|attached| (connection, attached)),
                        None => None,
                    };
                    (core.conversation_now(id).await, running)
                }
            });
            let (result, running) = match loaded.await {
                Ok(loaded) => loaded,
                Err(error) => (Err(error.to_string()), None),
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((turns, marked)) => {
                        let stored = turns.len();
                        // A view that has opened a session of its own in the
                        // meantime keeps that one.
                        let running = running.filter(|_| this.connection.is_none());
                        let turns = match &running {
                            Some((_, attached)) => {
                                let now = Live::from_snapshot(&attached.snapshot);
                                let prompt = match now.items.first() {
                                    Some(Item::User { text, .. }) => Some(text.to_string()),
                                    _ => None,
                                };
                                match now.turn_active {
                                    true => before_the_running_turn(turns, marked.as_deref(), prompt.as_deref()),
                                    false => turns,
                                }
                            }
                            None => turns,
                        };
                        this.history = items_from_turns(&turns);
                        this.list.reset(this.history.len() + this.live.items.len());
                        this.load = Load::Ready;
                        tracing::info!("[native] conversation {id} turns={stored} items={} joined={}", this.history.len(), running.is_some());
                        if let Some((connection, attached)) = running {
                            this.attached(connection, attached, false, cx);
                        }
                    }
                    Err(error) => {
                        tracing::error!("[native] conversation {id} did not load: {error}");
                        this.load = Load::Failed(error);
                    }
                }
                cx.notify();
            });
        })
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = catalog.t("Folder.chat.messageInput.askAnything");
        self.composer.update(cx, |state, cx| state.set_placeholder(placeholder, window, cx));
        self.catalog = catalog;
        cx.notify();
    }

    pub fn conversation_id(&self) -> Option<i32> {
        self.subject.conversation_id
    }

    /// The row's title, once the sidebar knows it.
    pub fn set_title(&mut self, title: Option<String>, cx: &mut Context<Self>) {
        if self.subject.title != title {
            self.subject.title = title;
            cx.emit(ConversationEvent::Changed);
            cx.notify();
        }
    }

    /// Whether this conversation is the one in front.
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    /// Whether the conversation waits for the user: a permission to give,
    /// an install to accept.
    pub fn needs_attention(&self) -> bool {
        self.live.permission.is_some() || self.live.question.is_some() || matches!(self.phase, Phase::NotInstalled(_))
    }

    /// The conversation as a Markdown document, in the reader's language.
    pub fn export_markdown(&self) -> String {
        let label = |key: &str| self.catalog.t(&format!("Folder.conversation.exportLabels.{key}"));
        let labels = ExportLabels {
            agent: label("agent"),
            model: label("model"),
            tokens: label("tokens"),
            counts: ["inputTokens", "outputTokens", "cacheRead", "cacheWrite"].map(label),
            user: label("user"),
            assistant: label("assistant"),
            system: label("system"),
            result: label("toolResult"),
            error: label("toolError"),
            compacted: self.t("Folder.chat.contextCompaction.compacted").to_string(),
        };
        markdown_of(self.title().as_ref(), &self.subject.agent.to_string(), &self.transcript(), &labels)
    }

    /// Write the conversation to `path`, and say how that went: as a page
    /// when the file is named as one (`.html`), as Markdown otherwise.
    pub fn export_to(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let document = match Exported::of(&path) {
            Exported::Markdown => self.export_markdown(),
            Exported::Html => html_of(self.title().as_ref(), &self.export_markdown()),
        };
        let written = std::fs::write(&path, document);
        tracing::info!("[native] conversation exported: {}", written.is_ok());
        let (text, grave) = match written {
            Ok(()) => (self.t("Folder.conversation.exportSuccess").to_string(), false),
            Err(error) => (format!("{}: {error}", self.t("Folder.conversation.exportFailed")), true),
        };
        self.live.notice = Some(crate::live::Notice { text: text.into(), grave });
        cx.notify();
    }

    /// Ask where the conversation is to be written, and write it there.
    pub fn export(&mut self, kind: Exported, cx: &mut Context<Self>) {
        // Offered next to the folder's files, under the conversation's title.
        let name: String = self.title().chars().map(|letter| if matches!(letter, '/' | '\\' | ':' | '\n') { '-' } else { letter }).take(80).collect();
        let home = || std::env::var("HOME").unwrap_or_else(|_| "/".to_string());
        let directory = std::path::PathBuf::from(self.subject.working_dir.clone().unwrap_or_else(home));
        let picked = cx.prompt_for_new_path(&directory, Some(&format!("{name}.{}", kind.extension())));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let _ = this.update(cx, |this, cx| this.export_to(path, cx));
        })
        .detach();
    }

    /// Ask for a task to be made out of the answer at `index` of what is
    /// shown: the board comes up with it as the task's description.
    pub fn make_task_from(&mut self, index: usize, cx: &mut Context<Self>) {
        if matches!(self.transcript().get(index), Some(Item::Assistant { .. })) {
            cx.emit(ConversationEvent::MakeTask(index));
        }
    }

    /// Everything on screen, oldest first.
    pub fn transcript(&self) -> Vec<Item> {
        self.history.iter().chain(&self.live.items).cloned().collect()
    }

    /// The option ids of the permission request waiting for an answer.
    pub fn permission_options(&self) -> Vec<String> {
        let options = self.live.permission.iter().flat_map(|permission| &permission.options);
        options.map(|option| option.option_id.clone()).collect()
    }

    /// The agent's selectors, as `(id, value in force)`. The modes, when
    /// the agent has them apart from its other selectors, come as `mode`.
    pub fn selectors(&self) -> Vec<(String, String)> {
        // An agent that lists its mode among its selectors reports its
        // modes the old way as well: one of the two is enough.
        let mode_is_a_selector = self.live.config_options.iter().any(|option| option.category.as_deref() == Some("mode"));
        let modes = self.live.modes.iter().filter(|_| !mode_is_a_selector);
        let mode = modes.map(|modes| ("mode".to_string(), modes.current_mode_id.clone()));
        let options = self.live.config_options.iter().map(|option| {
            let value = match &option.kind {
                SessionConfigKindInfo::Select(select) => select.current_value.clone(),
                SessionConfigKindInfo::Boolean(flag) => flag.current_value.to_string(),
            };
            (option.id.clone(), value)
        });
        mode.chain(options).collect()
    }

    /// Whether the view has a session open with its agent.
    pub fn is_connected(&self) -> bool {
        self.connection.is_some() && self.live.status == Some(ConnectionStatus::Connected)
    }

    /// What the user said, each with its place in the transcript: the
    /// places the transcript can be jumped to.
    pub fn prompts(&self) -> Vec<(usize, SharedString)> {
        self.history
            .iter()
            .chain(&self.live.items)
            .enumerate()
            .filter_map(|(index, item)| match item {
                Item::User { text, images } => {
                    let (typed, files) = attach::split_references(text);
                    let line = typed.lines().find(|line| !line.trim().is_empty()).map(|line| line.trim().chars().take(60).collect::<String>());
                    // A message of nothing but pictures or files is named by them.
                    let line = line.or_else(|| files.first().map(|file| file.name.clone())).unwrap_or_else(|| "🖼".repeat(images.len().clamp(1, 3)));
                    Some((index, line.into()))
                }
                _ => None,
            })
            .collect()
    }

    /// How long the last turn took, once one has ended in this view.
    pub fn last_turn_took(&self) -> Option<Duration> {
        self.last_took
    }

    /// The item at the top of what is on screen.
    pub fn top_item(&self) -> usize {
        self.list.logical_scroll_top().item_ix
    }

    /// Bring the item at `index` to the top of the transcript.
    pub fn jump_to(&mut self, index: usize, cx: &mut Context<Self>) {
        self.list.scroll_to(ListOffset { item_ix: index, offset_in_item: px(0.) });
        cx.notify();
    }

    /// To the user's message before what is on screen (`by` below zero) or
    /// the one after it. Returns where it went, if there was one to go to.
    pub fn jump(&mut self, by: isize, cx: &mut Context<Self>) -> Option<usize> {
        let top = self.list.logical_scroll_top();
        let places = self.prompts();
        let to = match by < 0 {
            // Part-way into a message, its own start comes first.
            true => places.iter().rev().map(|(index, _)| *index).find(|index| *index < top.item_ix || (*index == top.item_ix && top.offset_in_item > px(0.))),
            false => places.iter().map(|(index, _)| *index).find(|index| *index > top.item_ix),
        }?;
        self.jump_to(to, cx);
        Some(to)
    }

    /// What the agent has running behind its turns: `(its id, its name)`.
    pub fn background_tasks(&self) -> Vec<(String, String)> {
        self.live.running_tasks().into_iter().map(|task| (task.task_id.clone(), task.name.clone())).collect()
    }

    /// Ask the agent to stop one of them. It goes from the list when the
    /// agent says it has stopped; a refusal is said, or nothing would show
    /// that the button was pressed at all.
    pub fn stop_task(&mut self, task: String, cx: &mut Context<Self>) {
        let Some(connection) = self.connection.as_ref().map(|connection| connection.id.clone()) else { return };
        if !self.stopping.insert(task.clone()) {
            return;
        }
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let asked = core.spawn({
                let (core, task) = (core.clone(), task.clone());
                async move { core.stop_task(&connection, &task).await }
            });
            let result = asked.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.stopping.remove(&task);
                tracing::info!("[native] background task stop asked: {}", match &result {
                    Ok(true) => "stopped",
                    Ok(false) => "declined",
                    Err(_) => "failed",
                });
                let said = match result {
                    Ok(true) => None,
                    Ok(false) => Some((this.t("Folder.chat.asyncTasks.stopDeclined"), false)),
                    Err(error) => Some((this.catalog.tf("Folder.chat.asyncTasks.stopFailed", &[("error", error.as_str().into())]).into(), true)),
                };
                if let Some((text, grave)) = said {
                    this.live.notice = Some(crate::live::Notice { text, grave });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether the agent can branch this session, as far as is known: with
    /// no session open it has not said yet, and asking opens one.
    pub fn forks(&self) -> bool {
        self.subject.conversation_id.is_some() && (self.live.can_fork || (self.connection.is_none() && self.phase == Phase::Idle))
    }

    /// Whether it can be branched now: sessions are branched between turns.
    pub fn can_fork(&self) -> bool {
        self.forks() && (self.is_connected() || self.connection.is_none()) && !self.is_busy() && !self.forking && self.fork_wanted.is_none()
    }

    /// The agent's own id for the session, once it has one.
    pub fn session_id(&self) -> Option<String> {
        self.live.session_id.clone().or_else(|| self.subject.external_id.clone())
    }

    /// Branch the session: after the answer shown as item `at`, or at its
    /// end. This conversation becomes the branch, which then has no more
    /// than what was said up to there; a new row keeps the whole of it.
    pub fn fork(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let say = |this: &mut Self, key: &str, grave: bool, cx: &mut Context<Self>| {
            this.live.notice = Some(crate::live::Notice { text: this.t(key), grave });
            cx.notify();
        };
        if !self.can_fork() {
            if self.forks() && self.is_busy() {
                say(self, "Folder.chat.messageList.forkBusy", false, cx);
            }
            return;
        }
        let Some(conversation) = self.subject.conversation_id else { return };
        // A conversation read from its history has no session: open it
        // first, and branch once the agent has said that it can.
        let Some(connection) = self.connection.as_ref().map(|connection| connection.id.clone()) else {
            self.fork_wanted = Some(at);
            self.connect_now(cx);
            cx.notify();
            return;
        };
        // Which answer, as the store would know it: by what it says, and
        // which of those saying it. Nothing said after it: its end is the
        // session's end, and no turn needs naming.
        let transcript = self.transcript();
        let point = match at.map(|at| (at, transcript.get(at))) {
            None => None,
            Some((at, Some(Item::Assistant { markdown }))) => {
                let said = |item: &Item| matches!(item, Item::User { .. } | Item::Assistant { .. });
                let nth = transcript[..=at].iter().filter(|item| matches!(item, Item::Assistant { markdown: other } if other == markdown)).count();
                (transcript[at + 1..].iter().any(said)).then(|| (at, markdown.to_string(), nth))
            }
            Some(_) => return,
        };
        self.forking = true;
        let (core, folder, agent) = (self.core.clone(), self.subject.folder_id, self.subject.agent);
        let cut_at = point.as_ref().map(|(at, ..)| *at);
        cx.spawn(async move |this, cx| {
            let work = core.spawn({
                let core = core.clone();
                async move {
                    let turn = match &point {
                        Some((_, markdown, nth)) => {
                            let turns = core.conversation_turns(conversation).await.unwrap_or_default();
                            // Not in the store (yet), or not something this agent can be
                            // pointed at: the core would branch at the end instead, and
                            // the screen would show a branch that is not the one made.
                            let turn = turn_of_answer(&turns, markdown, *nth).ok_or(None)?;
                            codeg_lib::acp::fork::resolve_fork_point(&turns, &turn, agent).ok_or(None)?;
                            Some(turn)
                        }
                        None => None,
                    };
                    let (session, sibling) = core.fork(&connection, Some(conversation), folder, turn).await.map_err(Some)?;
                    // What the branch has, for the screen to show in place of the whole.
                    let turns = match &point {
                        Some(_) => core.conversation_turns(conversation).await.unwrap_or_default(),
                        None => Vec::new(),
                    };
                    Ok((session, sibling, turns))
                }
            });
            let result = match work.await {
                Ok(result) => result,
                Err(error) => Err(Some(crate::core::ForkError::Other(error.to_string()))),
            };
            let _ = this.update(cx, |this, cx| {
                this.forking = false;
                match result {
                    Ok((session, sibling, turns)) => {
                        tracing::info!("[native] conversation {conversation} branched; {sibling} keeps the whole");
                        this.live.session_id = Some(session.clone());
                        this.subject.external_id = Some(session);
                        if let Some(at) = cut_at {
                            // As stored; or, where the store has nothing to say, cut where it was asked.
                            if turns.is_empty() {
                                this.history.append(&mut this.live.items);
                                this.history.truncate(at + 1);
                            } else {
                                this.history = items_from_turns(&turns);
                            }
                            this.live.forget_items();
                            this.stream = None;
                            this.opened.clear();
                            this.list.reset(this.history.len());
                        }
                        say(this, "Folder.conversation.forkSessionSuccess", false, cx);
                        cx.emit(ConversationEvent::Forked(sibling));
                    }
                    Err(None) => say(this, "Folder.chat.messageList.forkNotReady", false, cx),
                    Err(Some(crate::core::ForkError::Busy)) => say(this, "Folder.conversation.forkSessionBusy", false, cx),
                    Err(Some(crate::core::ForkError::Other(error))) => {
                        tracing::warn!("[native] conversation {conversation} was not branched");
                        let text = this.catalog.tf("Folder.conversation.forkSessionFailed", &[("error", error.as_str().into())]);
                        this.live.notice = Some(crate::live::Notice { text: text.into(), grave: true });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// A turn is running, or about to: closing the view now would cut it off.
    /// Whether the session the view is on is one it joined, not one it opened.
    pub fn has_joined(&self) -> bool {
        self.connection.as_ref().is_some_and(|connection| !connection.own)
    }

    /// Whether a turn is running that would end with this view: one in a
    /// session of the view's own. A session it joined goes on without it.
    pub fn ends_a_turn_with_it(&self) -> bool {
        self.is_busy() && !self.has_joined()
    }

    /// Let go of the session without closing it: the turn it is in the
    /// middle of goes on with nobody watching, and whoever opens the
    /// conversation next joins it. For a window that closes while the
    /// application stays.
    pub fn leave_running(&mut self) {
        if let Some(connection) = self.connection.as_mut().filter(|_| self.live.turn_active) {
            connection.own = false;
        }
    }

    pub fn is_busy(&self) -> bool {
        self.live.turn_active || self.queued.is_some() || self.handed_over || !self.later.is_empty() || self.phase == Phase::Installing
    }

    /// What was sent while a turn was running and waits for its end.
    pub fn waiting_prompts(&self) -> Vec<String> {
        self.later.iter().map(|outgoing| outgoing.text.clone()).collect()
    }

    /// Take one of them out of the line.
    pub fn drop_waiting(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.later.remove(index).is_some() {
            self.tell_tab(cx);
            cx.notify();
        }
    }

    fn t(&self, key: &str) -> SharedString {
        self.catalog.t(key).into()
    }

    pub fn title(&self) -> SharedString {
        match self.subject.title.as_deref().map(str::trim).filter(|title| !title.is_empty()) {
            Some(title) => title.to_string().into(),
            None if self.subject.conversation_id.is_none() => self.t("Folder.sidebar.newConversation"),
            None => self.t("ImportSessions.untitled"),
        }
    }

    /// A new conversation in which nothing has been said yet: the agent
    /// can still be changed.
    fn untouched(&self) -> bool {
        self.subject.conversation_id.is_none()
            && self.history.is_empty()
            && self.live.items.is_empty()
            && self.queued.is_none()
            && !self.live.turn_active
    }

    // ---- the session ------------------------------------------------------

    /// Send what is in the composer.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        if self.submit(text, cx) {
            self.composer.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }

    /// Send `text`, with the images attached, as the next prompt, opening
    /// the session first if there is none. Returns whether it was taken: not
    /// while a turn is running, and not with images the agent cannot take.
    pub fn submit(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let text = text.trim().to_string();
        // While the agent waits on a question, what is typed is the answer
        // to it in the user's own words, not a new prompt.
        if self.asking().is_some() {
            return self.say_answer(&text, cx);
        }
        // While the agent works, and if it was given the tool to look for
        // notes: what is typed is a note for it, picked up at its next look
        // without stopping what it is doing.
        let bare = self.attachments.is_empty() && self.files.is_empty();
        if self.live.turn_active && self.live.takes_notes && !text.is_empty() && bare {
            return self.leave_note(text, cx);
        }
        if (text.is_empty() && bare) || self.phase == Phase::Installing {
            return false;
        }
        if !self.attachments.is_empty() && self.live.accepts_images == Some(false) {
            let agent = self.subject.agent.to_string();
            let refused = self.catalog.tf(
                "Folder.chat.acpConnections.backendErrors.imageDropped",
                &[("agent", agent.as_str().into())],
            );
            self.failure = Some(refused.into());
            cx.notify();
            return false;
        }
        let outgoing = Outgoing { text, images: std::mem::take(&mut self.attachments), files: std::mem::take(&mut self.files) };
        self.mention = None;
        self.failure = None;
        // Something is running, or about to: this one waits its turn.
        if self.is_busy() {
            self.later.push_back(outgoing);
            self.tell_tab(cx);
            cx.notify();
            return true;
        }
        self.list.set_follow_mode(FollowMode::Tail);
        self.list.scroll_to_end();
        if self.is_connected() {
            self.prompt(outgoing, cx);
        } else {
            // Goes out when the session is up. One may be on its way already.
            self.queued = Some(outgoing);
            let open = self.connection.is_some() && self.live.status != Some(ConnectionStatus::Disconnected);
            if !open && self.phase != Phase::Connecting {
                self.connect(cx);
            }
        }
        self.tell_tab(cx);
        cx.notify();
        true
    }

    /// Replace the transcript with `messages` made-up items and scroll
    /// through them for `seconds`, then log how the frames came. For
    /// measuring; nothing of a real conversation is involved.
    pub fn bench(&mut self, messages: usize, seconds: f32, cx: &mut Context<Self>) {
        self.history = sample_items(messages);
        self.live = Live::default();
        self.stream = None;
        self.opened.clear();
        self.load = Load::Ready;
        self.list.reset(self.history.len());
        self.bench = Some(Bench {
            until: Instant::now() + Duration::from_secs_f32(seconds),
            last_frame: None,
            frames: Vec::new(),
            speed: -6000.0,
        });
        cx.notify();
    }

    /// One frame of the scroll: time it, move on, ask for the next.
    fn bench_frame(&mut self, window: &mut Window) {
        let Some(bench) = self.bench.as_mut() else { return };
        let now = Instant::now();
        if let Some(last) = bench.last_frame.replace(now) {
            let elapsed = now.duration_since(last).as_secs_f32();
            bench.frames.push(elapsed * 1000.0);
            // Up from the latest message, and back down on reaching the top.
            let top = self.list.logical_scroll_top();
            if top.item_ix == 0 && bench.speed < 0.0 {
                bench.speed = -bench.speed;
            }
            self.list.scroll_by(px(bench.speed * elapsed));
        }
        if now < bench.until {
            window.request_animation_frame();
            return;
        }
        let mut frames = std::mem::take(&mut bench.frames);
        self.bench = None;
        frames.sort_by(f32::total_cmp);
        let at = |share: f32| frames.get(((frames.len() as f32 * share) as usize).min(frames.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let total: f32 = frames.iter().sum();
        tracing::info!(
            "[native] bench items={} frames={} fps={:.0} p50_ms={:.1} p95_ms={:.1} p99_ms={:.1} max_ms={:.1}",
            self.history.len(),
            frames.len(),
            frames.len() as f32 * 1000.0 / total.max(1.0),
            at(0.5),
            at(0.95),
            at(0.99),
            frames.last().copied().unwrap_or(0.0),
        );
    }

    /// Attach an image to the next prompt.
    pub fn attach(&mut self, image: Arc<Image>, cx: &mut Context<Self>) {
        self.attachments.push(image);
        cx.notify();
    }

    /// How many images are attached to the next prompt.
    pub fn attachment_count(&self) -> usize {
        self.attachments.len()
    }

    /// Take the images on the clipboard, as pasting into the composer does.
    /// Returns whether there were any: text is left to the composer.
    fn take_clipboard_images(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let before = self.attachments.len();
        self.attachments.extend(item.entries().iter().filter_map(|entry| match entry {
            ClipboardEntry::Image(image) => Some(Arc::new(image.clone())),
            _ => None,
        }));
        cx.notify();
        self.attachments.len() > before
    }

    /// Attach the image files among `paths`. Other files are left out: they
    /// are attached by reference, which this build does not do yet.
    pub fn attach_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // A picture goes along as the picture; anything else that is
            // there, as a link to it for the agent to read with its own tools.
            let read = cx.background_executor().spawn(async move {
                let mut images = Vec::new();
                let mut files = Vec::new();
                for path in &paths {
                    match picture::from_file(path) {
                        Some(image) => images.push(image),
                        None if path.exists() => files.push(FileRef::of(path)),
                        None => {}
                    }
                }
                (images, files)
            });
            let (images, files) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.attachments.extend(images);
                for file in files {
                    this.attach_file(file);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A file goes with the next prompt, once however often it is added.
    fn attach_file(&mut self, file: FileRef) {
        if !self.files.iter().any(|attached| attached.uri == file.uri) {
            self.files.push(file);
        }
    }

    /// The names of the files that go with the next prompt.
    pub fn attached_files(&self) -> Vec<String> {
        self.files.iter().map(|file| file.name.clone()).collect()
    }

    // ---- `@`: a file of the folder, by name --------------------------------

    /// The files an `@` being typed offers, and which of them Enter takes.
    pub fn mention_choices(&self) -> Option<(Vec<String>, usize)> {
        self.mention.as_ref().map(|mention| (mention.choices.clone(), mention.chosen))
    }

    /// Whether the folder's files have been read for `@`.
    pub fn knows_folder_files(&self) -> bool {
        self.folder_files.is_some()
    }

    /// After the composer's text or cursor changed: is an `@name` being typed?
    fn sync_mention(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let composer = self.composer.read(cx);
            (composer.value().to_string(), composer.cursor())
        };
        // A command of the agent's, when the text so far is `/` and a word.
        if let Some(typed) = attach::command_at(&text, cursor).filter(|_| !self.live.commands.is_empty()) {
            let found = crate::live::commands_matching(&self.live.commands, typed, MENTION_CHOICES);
            let chosen = self.mention.as_ref().map_or(0, |mention| mention.chosen).min(found.len().saturating_sub(1));
            self.mention = Some(Mention {
                at: 0,
                cursor,
                choices: found.iter().map(|command| command.name.clone()).collect(),
                about: found.iter().map(|command| command.description.clone()).collect(),
                commands: true,
                chosen,
            });
            cx.notify();
            return;
        }
        let Some((at, query)) = attach::mention_at(&text, cursor) else {
            if self.mention.take().is_some() {
                cx.notify();
            }
            return;
        };
        self.read_folder_files(cx);
        let choices: Vec<String> = match &self.folder_files {
            Some(files) => attach::matching(files, query, MENTION_CHOICES).into_iter().map(str::to_string).collect(),
            None => Vec::new(),
        };
        let chosen = self.mention.as_ref().map_or(0, |mention| mention.chosen).min(choices.len().saturating_sub(1));
        self.mention = Some(Mention { at, cursor, choices, about: Vec::new(), commands: false, chosen });
        cx.notify();
    }

    /// Read the folder's files for `@`, once.
    fn read_folder_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.subject.working_dir.clone().filter(|_| !self.folder_files_asked) else { return };
        self.folder_files_asked = true;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.workspace_files(root).await }
            });
            let files = match read.await {
                Ok(Ok(files)) => files,
                _ => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                tracing::info!("[native] folder files for @: {}", files.len());
                this.folder_files = Some(Rc::new(files));
                // Whatever was typed meanwhile is met with them now.
                this.sync_mention(cx);
            });
        })
        .detach();
    }

    fn offers_files(&self) -> bool {
        self.mention.as_ref().is_some_and(|mention| !mention.choices.is_empty())
    }

    /// The agent this conversation is with.
    pub fn agent(&self) -> AgentType {
        self.subject.agent
    }

    /// Put the keyboard in the composer.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| composer.focus(window, cx));
    }

    /// Put the quick message at this place into the composer, after what
    /// is there, with the cursor after it.
    pub fn use_quick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(quick) = crate::quick::Kept::current(cx).get(index).cloned() else { return };
        let draft = self.composer.read(cx).value().to_string();
        let both = match draft.trim_end().is_empty() {
            true => quick.content,
            false => format!("{}\n{}", draft.trim_end(), quick.content),
        };
        self.compose(both, window, cx);
        self.focus(window, cx);
    }

    /// What is in the composer.
    pub fn draft(&self, cx: &App) -> String {
        self.composer.read(cx).value().to_string()
    }

    /// What is selected in the transcript, as far as the view has seen.
    pub fn selected_text(&self) -> Option<SharedString> {
        self.selected.clone()
    }

    /// Take note of what the window has selected. Drawing does this; it is
    /// its own step so that it can be said without a mouse, where none can
    /// select (the headless test window has no fonts to hit).
    pub fn note_selection(&mut self, text: String, cx: &mut Context<Self>) {
        let selected = (!text.trim().is_empty()).then(|| SharedString::from(text));
        if self.selected != selected {
            // Whether there is one, when that changes: not what it says.
            if self.selected.is_some() != selected.is_some() {
                tracing::info!("[native] selection noted: {}", if selected.is_some() { "some" } else { "none" });
            }
            self.selected = selected;
            cx.notify();
        }
    }

    /// Drag the mouse across the answer that is `back` answers from the
    /// last, the way a user selecting its text does: the same events, sent
    /// to the window. (For the smoke test, which has no mouse.)
    ///
    /// The answer has to have enough under it to be scrolled to: a list
    /// resting at its end does not say where its items are.
    pub fn drag_across_answer(&mut self, back: usize, window: &mut Window, cx: &mut Context<Self>) {
        let answers: Vec<usize> =
            self.transcript().iter().enumerate().filter(|(_, item)| matches!(item, Item::Assistant { .. })).map(|(index, _)| index).collect();
        let Some(index) = answers.iter().rev().nth(back).copied() else { return };
        // The item before it at the top: the answer is then clear of the
        // edge, where a drag would scroll the list instead.
        self.jump_to(index.saturating_sub(1), cx);
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let pause = |cx: &mut AsyncApp| cx.background_executor().timer(Duration::from_millis(40));
            // Until it has been drawn there.
            pause(cx).await;
            pause(cx).await;
            let Ok(Some(bounds)) = this.update(cx, |this, _| this.list.bounds_for_item(index)) else {
                tracing::warn!("[native] no answer on screen to drag across");
                return;
            };
            // Inside the item's padding, from its first line to its last.
            let from = bounds.origin + point(px(26.), px(14.));
            let to = bounds.origin + point(bounds.size.width - px(26.), bounds.size.height - px(14.));
            if !crate::pointer::drag(handle, from, to, cx).await {
                return;
            }
            let _ = handle.update(cx, |_, window, cx| {
                tracing::info!(
                    "[native] dragged {:.0}×{:.0}; selected: {}",
                    f32::from(to.x - from.x),
                    f32::from(to.y - from.y),
                    TextSelection::has_selection(window, cx)
                );
                window.refresh();
            });
        })
        .detach();
    }

    /// Put what is selected in the transcript into the composer as a
    /// quote, after whatever is there, with the cursor under it.
    pub fn quote_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = TextSelection::selected_text(window, cx);
        let text = if live.trim().is_empty() { self.selected.clone().unwrap_or_default().to_string() } else { live };
        let quoted = attach::quote(&text);
        self.selected = None;
        if quoted.is_empty() {
            cx.notify();
            return;
        }
        TextSelection::clear(window, cx);
        let draft = self.composer.read(cx).value().to_string();
        let draft = draft.trim_end();
        // A blank line after it, or what is typed next would be part of the quote.
        let both = if draft.is_empty() { format!("{quoted}\n\n") } else { format!("{draft}\n\n{quoted}\n\n") };
        self.compose(both, window, cx);
        self.focus(window, cx);
        cx.notify();
    }

    /// Copy what is selected in the transcript.
    pub fn copy_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = TextSelection::selected_text(window, cx);
        let text = if live.trim().is_empty() { self.selected.clone().unwrap_or_default().to_string() } else { live };
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Above the composer while something in the transcript is selected:
    /// what can be done with it.
    fn render_selection(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let selected = self.selected.as_ref()?;
        let muted = cx.theme().muted_foreground;
        let first = selected.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim().to_string();
        Some(
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .child(div().flex_1().min_w_0().truncate().text_color(muted).child(format!("“{first}”")))
                .child(
                    div().id("selection-quote").test_support().flex_none().child(
                        Button::new("selection-quote-button")
                            .outline()
                            .xsmall()
                            .label(self.t("Folder.chat.messageList.selectionQuote"))
                            .on_click(cx.listener(|this, _, window, cx| this.quote_selection(window, cx))),
                    ),
                )
                .child(
                    div().id("selection-copy").test_support().flex_none().child(
                        Button::new("selection-copy-button")
                            .ghost()
                            .xsmall()
                            .label(self.t("Folder.chat.messageList.selectionCopy"))
                            .on_click(cx.listener(|this, _, window, cx| this.copy_selection(window, cx))),
                    ),
                )
                .child(
                    Button::new("selection-dismiss").ghost().xsmall().label("×").on_click(cx.listener(|this, _, window, cx| {
                        this.selected = None;
                        TextSelection::clear(window, cx);
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }

    /// Put `text` in the composer as if it had been typed, the cursor after
    /// it. (For the smoke test, which has no keyboard.)
    pub fn compose(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let end = text.len();
        self.composer.update(cx, |composer, cx| {
            composer.set_value(text, window, cx);
            composer.set_selected_range(end..end, cx);
        });
        self.sync_mention(cx);
    }

    /// Move the choice Enter takes, up or down the list.
    pub fn move_mention(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(mention) = self.mention.as_mut().filter(|mention| !mention.choices.is_empty()) {
            let count = mention.choices.len() as isize;
            mention.chosen = (mention.chosen as isize + by).rem_euclid(count) as usize;
            cx.notify();
        }
    }

    /// Take a file the `@` offers: it goes with the prompt, and what was
    /// typed of its name becomes its path, so the sentence still reads.
    pub fn pick_mention(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mention) = self.mention.take() else { return };
        let Some(choice) = mention.choices.get(index) else { return };
        let written = if mention.commands {
            // A command: its name is written out, ready for what it takes.
            format!("/{choice} ")
        } else {
            let Some(root) = self.subject.working_dir.clone() else { return };
            self.attach_file(FileRef::of(&std::path::Path::new(&root).join(choice.trim_end_matches('/'))));
            format!("@{choice} ")
        };
        self.composer.update(cx, |composer, cx| {
            composer.set_selected_range(mention.at..mention.cursor, cx);
            composer.replace(written, window, cx);
        });
        cx.notify();
    }

    /// Stop offering files for the `@` being typed.
    pub fn dismiss_mention(&mut self, cx: &mut Context<Self>) {
        if self.mention.take().is_some() {
            cx.notify();
        }
    }

    /// Ask for image files to attach.
    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.attach_files(paths, cx));
            }
        })
        .detach();
    }

    /// Open the session without sending anything, to set its selectors first.
    pub fn connect_now(&mut self, cx: &mut Context<Self>) {
        if self.connection.is_none() && self.phase == Phase::Idle {
            self.failure = None;
            self.connect(cx);
        }
    }

    /// Ask a new conversation's agent to be another one. Only before
    /// anything has been said.
    pub fn choose_agent(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        if !self.untouched() || agent == self.subject.agent {
            return;
        }
        self.subject.agent = agent;
        self.failure = None;
        // A session with the other agent is of no use now.
        self.live = Live::default();
        self.connect(cx);
    }

    /// The selector `id` set to `value`: one of the agent's selectors if it
    /// has one of that id, otherwise its mode for the id `mode`.
    pub fn selector_for(&self, id: String, value: String) -> Selector {
        if id == "mode" && !self.live.config_options.iter().any(|option| option.id == id) {
            Selector::Mode(value)
        } else {
            Selector::Config { id, value }
        }
    }

    /// Set one of the session's selectors.
    pub fn choose(&mut self, selector: Selector, cx: &mut Context<Self>) {
        let Some(id) = self.connection.as_ref().map(|connection| connection.id.clone()) else { return };
        let agent = self.subject.agent;
        self.call(cx, move |core| async move { core.select(&id, agent, selector).await });
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Connecting;
        self.close_session();
        let core = self.core.clone();
        let (agent, working_dir) = (self.subject.agent, self.subject.working_dir.clone());
        // Pick up where the last session left off, if there was one.
        let resume = self.live.session_id.clone().or_else(|| self.subject.external_id.clone());
        cx.spawn(async move |this, cx| {
            let opened = core.spawn({
                let core = core.clone();
                async move {
                    let id = core.connect(agent, working_dir, resume).await?;
                    match core.attach(&id).await {
                        Some(attached) => Ok((id, attached)),
                        None => {
                            core.disconnect(&id).await;
                            Err(ConnectError::Other("the session closed as it opened".into()))
                        }
                    }
                }
            });
            let result = match opened.await {
                Ok(result) => result,
                Err(error) => Err(ConnectError::Other(error.to_string())),
            };
            let opened = result.as_ref().ok().map(|(id, _)| id.clone());
            let shown = this.update(cx, |this, cx| {
                // The agent was changed while this one was starting.
                if this.subject.agent != agent {
                    return false;
                }
                match result {
                    Ok((id, attached)) => this.attached(id, attached, true, cx),
                    Err(error) => {
                        tracing::warn!("[native] {} did not connect: {error}", this.subject.agent);
                        match error {
                            ConnectError::NotInstalled(message) => this.phase = Phase::NotInstalled(message.into()),
                            ConnectError::Other(message) => {
                                this.phase = Phase::Idle;
                                this.failure = Some(message.into());
                                this.returned = this.queued.take();
                            }
                        }
                        this.fork_wanted = None;
                        this.tell_tab(cx);
                        cx.notify();
                    }
                }
                true
            });
            // The view went away while its session was opening, or no longer
            // wants it: nobody is left to close it.
            if let (Err(_) | Ok(false), Some(id)) = (shown, opened) {
                core.spawn({
                    let core = core.clone();
                    async move { core.disconnect(&id).await }
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// The view is on a session: one it opened (`own`), or one it found
    /// running and joined.
    fn attached(&mut self, id: String, attached: Attached, own: bool, cx: &mut Context<Self>) {
        tracing::info!("[native] {} {} as {id}", self.subject.agent, if own { "connected" } else { "joined, running" });
        self.phase = Phase::Idle;
        // What earlier sessions of this view showed stays on screen.
        self.history.append(&mut self.live.items);
        self.stream = None;
        self.live = Live::from_snapshot(&attached.snapshot);
        self.list.reset(self.history.len() + self.live.items.len());
        self.connection = Some(Connection { id: id.clone(), core: self.core.clone(), own });
        self.pump(attached, cx);

        let core = self.core.clone();
        self._heartbeat = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(HEARTBEAT).await;
            // Kept alive while in front or working; otherwise left to idle
            // out, and reopened by the next prompt.
            match this.read_with(cx, |this, _| this.visible || this.is_busy()) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(_) => break,
            }
            let alive = core.spawn({
                let (core, id) = (core.clone(), id.clone());
                async move { core.touch(&id).await }
            });
            if !alive.await.unwrap_or(false) {
                break;
            }
        }));
        self.after_events(false, cx);
    }

    /// Carry the session's events from the core's runtime to this view.
    fn pump(&mut self, attached: Attached, cx: &mut Context<Self>) {
        let mut events = attached.events;
        let (forward, incoming) = smol::channel::unbounded::<Incoming>();
        self.core.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let (next, last) = match events.recv().await {
                    Ok(envelope) => (Incoming::Event(envelope), false),
                    Err(RecvError::Lagged(_)) => (Incoming::Lagged, true),
                    Err(RecvError::Closed) => (Incoming::Closed, true),
                };
                if forward.send(next).await.is_err() || last {
                    break;
                }
            }
        });
        self._pump = Some(cx.spawn(async move |this, cx| {
            while let Ok(first) = incoming.recv().await {
                let mut batch = vec![first];
                while let Ok(next) = incoming.try_recv() {
                    batch.push(next);
                }
                if this.update(cx, |this, cx| this.on_incoming(batch, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(BATCH).await;
            }
        }));
    }

    fn on_incoming(&mut self, batch: Vec<Incoming>, cx: &mut Context<Self>) {
        // A short turn can begin and end inside one batch.
        let mut was_active = self.live.turn_active;
        let was_asked = self.live.permission.is_some();
        let before = self.live.items.len();
        for incoming in batch {
            match incoming {
                Incoming::Event(envelope) => {
                    let active = self.live.turn_active;
                    self.live.apply(&envelope.payload);
                    // A turn began with this event (a quick one may also
                    // end before the batch does).
                    if self.live.turn_active && !active {
                        self.turn_began = Some(Instant::now());
                        self.last_took = None;
                        self.handed_over = false;
                    }
                    was_active |= self.live.turn_active;
                }
                Incoming::Lagged => {
                    tracing::warn!("[native] fell behind the session's events; catching up from its state");
                    self.catch_up(cx);
                }
                Incoming::Closed => {
                    // The session is gone (closed for idleness, or the agent
                    // exited). The next prompt opens a new one and resumes.
                    self.close_session();
                    self.live.status = Some(ConnectionStatus::Disconnected);
                    self.live.turn_active = false;
                    self.live.permission = None;
                    self.handed_over = false;
                    // The session they were to follow in is gone.
                    self.give_back_waiting();
                }
            }
        }
        // Counts only: what is said in a conversation stays out of the log.
        if let (false, Some(permission)) = (was_asked, &self.live.permission) {
            tracing::info!("[native] permission requested, {} option(s)", permission.options.len());
        }
        if was_active && !self.live.turn_active {
            tracing::info!("[native] turn over, {} item(s) this session", self.live.items.len());
        }
        self.sync_list(before);
        self.after_events(was_active, cx);
    }

    /// The list has one row per item; keep it so after the items changed.
    fn sync_list(&mut self, before: usize) {
        let (stored, now) = (self.history.len(), self.live.items.len());
        if let Some(from) = self.live.take_changed() {
            let upto = before.min(now);
            if from < upto {
                self.list.remeasure_items(stored + from..stored + upto);
            }
        }
        if now >= before {
            self.list.splice(stored + before..stored + before, now - before);
        } else {
            self.list.splice(stored + now..stored + before, 0);
        }
    }

    /// What follows from the session's state having moved.
    fn after_events(&mut self, was_active: bool, cx: &mut Context<Self>) {
        self.sync_stream(cx);
        if let Some(id) = self.live.conversation_id.filter(|id| self.subject.conversation_id != Some(*id)) {
            self.subject.conversation_id = Some(id);
            cx.emit(ConversationEvent::Linked(id));
        }
        if self.live.status == Some(ConnectionStatus::Connected) {
            if let Some(outgoing) = self.queued.take() {
                self.prompt(outgoing, cx);
            }
            self.ask_whether_notes_are_taken(cx);
            // The agent says whether it branches before it says it is there.
            if let Some(at) = self.fork_wanted.take() {
                if self.live.can_fork {
                    self.fork(at, cx);
                } else {
                    let text = self.catalog.tf("Folder.conversation.forkSessionFailed", &[("error", "this agent does not branch sessions".into())]);
                    self.live.notice = Some(crate::live::Notice { text: text.into(), grave: true });
                }
            }
        }
        if self.live.turn_active && self._clock.is_none() {
            // Nothing else draws the view while the agent works in silence,
            // and the time the turn has taken is on screen.
            self._clock = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }));
        }
        if !self.live.turn_active {
            self._clock = None;
        }
        if was_active && !self.live.turn_active {
            self.last_took = self.turn_began.take().map(|began| began.elapsed()).or(self.last_took);
            self.handed_over = false;
            cx.emit(ConversationEvent::Settled);
            // The agent may have made or removed files: the next `@` looks again.
            self.folder_files_asked = false;
        }
        // The turn is over and nothing else is on its way: the next of
        // what was lined up behind it goes out.
        if !self.live.turn_active && !self.handed_over && self.queued.is_none() && self.is_connected() {
            if let Some(next) = self.later.pop_front() {
                self.list.set_follow_mode(FollowMode::Tail);
                self.list.scroll_to_end();
                self.prompt(next, cx);
            }
        }
        let handed_on = self.live.delegations();
        let counts = (handed_on.len(), handed_on.iter().filter(|delegation| delegation.outcome.is_some()).count());
        if counts != self.logged_handed_on {
            tracing::info!("[native] handed on={} ended={}", counts.0, counts.1);
            self.logged_handed_on = counts;
        }
        // Which selectors the agent offers, by id: not what they are set to.
        let selectors: Vec<String> = self.selectors().into_iter().map(|(id, _)| id).collect();
        if selectors != self.logged_selectors {
            tracing::info!("[native] selectors: {}", selectors.join(", "));
            self.logged_selectors = selectors;
        }
        self.tell_tab(cx);
        cx.notify();
    }

    /// Once per session, when it is up: whether its agent was given the
    /// tool to look for notes. The core settles that while it opens the
    /// session, after the view has taken its first look at it, and sends no
    /// event when it has.
    fn ask_whether_notes_are_taken(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.connection.as_ref().map(|connection| connection.id.clone()) else { return };
        if self.notes_asked_of.as_ref() == Some(&id) {
            return;
        }
        self.notes_asked_of = Some(id.clone());
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let asked = core.spawn({
                let (core, id) = (core.clone(), id.clone());
                async move { core.takes_notes(&id).await }
            });
            let Ok(takes) = asked.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.connection.as_ref().is_some_and(|connection| connection.id == id) {
                    this.live.takes_notes = takes;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Let the tab know when what it shows of this conversation changed.
    fn tell_tab(&mut self, cx: &mut Context<Self>) {
        let now = (self.is_busy(), self.needs_attention());
        if std::mem::replace(&mut self.shown_to_tab, now) != now {
            cx.emit(ConversationEvent::Changed);
        }
    }

    fn sync_stream(&mut self, cx: &mut Context<Self>) {
        let streaming = match self.live.items.last() {
            Some(Item::Assistant { markdown }) if self.live.streaming_text() => Some(markdown.clone()),
            _ => None,
        };
        let Some(markdown) = streaming else {
            self.stream = None;
            return;
        };
        let at = self.live.items.len() - 1;
        if self.stream.as_ref().is_none_or(|stream| stream.at != at || stream.pushed > markdown.len()) {
            self.stream = Some(Streaming { at, view: cx.new(|cx| TextViewState::markdown("", cx)), pushed: 0 });
        }
        if let Some(stream) = self.stream.as_mut() {
            if let Some(more) = markdown.get(stream.pushed..).filter(|more| !more.is_empty()) {
                stream.view.update(cx, |state, cx| state.push_str(more, cx));
                stream.pushed = markdown.len();
            }
        }
    }

    fn catch_up(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.connection.as_ref().map(|connection| connection.id.clone()) else { return };
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let attached = core.spawn({
                let core = core.clone();
                async move { core.attach(&id).await }
            });
            let Ok(Some(attached)) = attached.await else { return };
            let _ = this.update(cx, |this, cx| {
                let was_active = this.live.turn_active;
                let before = this.live.items.len();
                this.stream = None;
                this.live.resync(&attached.snapshot);
                this.sync_list(before);
                this.pump(attached, cx);
                this.after_events(was_active, cx);
            });
        })
        .detach();
    }

    fn close_session(&mut self) {
        self._pump = None;
        self._heartbeat = None;
        self.connection = None;
    }

    fn prompt(&mut self, outgoing: Outgoing, cx: &mut Context<Self>) {
        let Some(id) = self.connection.as_ref().map(|connection| connection.id.clone()) else { return };
        self.handed_over = true;
        let core = self.core.clone();
        let (folder, conversation) = (self.subject.folder_id, self.subject.conversation_id);
        let mut blocks: Vec<PromptInputBlock> = outgoing.images.iter().map(|image| picture::to_block(image)).collect();
        blocks.extend(outgoing.files.iter().map(FileRef::to_block));
        if !outgoing.text.is_empty() {
            blocks.push(PromptInputBlock::Text { text: outgoing.text });
        }
        cx.spawn(async move |this, cx| {
            let sent = core.spawn({
                let core = core.clone();
                async move { core.prompt_blocks(&id, blocks, Some(folder), conversation).await }
            });
            let result = match sent.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(id)) if this.subject.conversation_id != Some(id) => {
                        this.subject.conversation_id = Some(id);
                        cx.emit(ConversationEvent::Linked(id));
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!("[native] the prompt was not sent: {error}");
                        this.failure = Some(error.into());
                        this.handed_over = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Put what was lined up behind a turn back where it was typed, as one
    /// draft. Returns whether there was anything.
    fn give_back_waiting(&mut self) -> bool {
        if self.later.is_empty() {
            return false;
        }
        let mut back = self.returned.take().unwrap_or(Outgoing { text: String::new(), images: Vec::new(), files: Vec::new() });
        for mut outgoing in self.later.drain(..) {
            if !outgoing.text.is_empty() {
                if !back.text.is_empty() {
                    back.text.push_str("\n\n");
                }
                back.text.push_str(&outgoing.text);
            }
            back.images.append(&mut outgoing.images);
            back.files.append(&mut outgoing.files);
        }
        self.returned = Some(back);
        true
    }

    /// Stop the turn that is running.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        // Not sent yet: there is nothing to stop but the intention.
        if self.queued.take().is_some() {
            self.tell_tab(cx);
            cx.notify();
        }
        // What was lined up behind the turn was meant to follow its end,
        // not its being stopped.
        if self.give_back_waiting() {
            self.tell_tab(cx);
            cx.notify();
        }
        self.handed_over = false;
        let Some(id) = self.connection.as_ref().map(|connection| connection.id.clone()) else { return };
        self.call(cx, move |core| async move { core.cancel(&id).await });
    }

    /// The pending request's option with this id, or failing that the first
    /// of this kind (`allow_once`) or family of kinds (`allow`). Agents name
    /// their options differently; a script can only know the kind it wants.
    pub fn permission_option(&self, wanted: &str) -> Option<String> {
        let options = &self.live.permission.as_ref()?.options;
        let by = |matches: &dyn Fn(&PermissionOptionInfo) -> bool| {
            options.iter().find(|option| matches(option)).map(|option| option.option_id.clone())
        };
        by(&|option| option.option_id == wanted)
            .or_else(|| by(&|option| option.kind == wanted))
            .or_else(|| by(&|option| option.kind.starts_with(wanted)))
    }

    /// Answer the pending permission request with one of its options.
    pub fn answer_permission(&mut self, option_id: String, cx: &mut Context<Self>) {
        let (Some(connection), Some(permission)) = (&self.connection, &self.live.permission) else { return };
        let (id, request) = (connection.id.clone(), permission.request_id.clone());
        self.call(cx, move |core| async move { core.respond_permission(&id, &request, &option_id).await });
    }

    /// Leave a note for the agent while it works. Returns whether it was
    /// taken off the user's hands (it shows above the composer once the
    /// core has it; a refusal is shown as a failure).
    fn leave_note(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let Some(connection) = &self.connection else { return false };
        let id = connection.id.clone();
        tracing::info!("[native] note left");
        self.failure = None;
        self.call(cx, move |core| async move { core.leave_note(&id, text).await });
        true
    }

    /// What went wrong last, as shown above the composer.
    pub fn failure(&self) -> Option<String> {
        self.failure.as_ref().map(|failure| failure.to_string()).or_else(|| self.live.error.clone())
    }

    /// The work this session's agent handed to other agents, as
    /// `(the conversation it runs in, what was said at the end)`: `None`
    /// while it runs, and for one that failed the reason.
    pub fn delegations(&self) -> Vec<(i32, Option<Result<String, String>>)> {
        self.live
            .delegations()
            .into_iter()
            .map(|delegation| {
                let outcome = delegation.outcome.as_ref().map(|outcome| match outcome {
                    DelegationOutcome::Done { said, .. } => Ok(said.as_ref().map(|said| said.to_string()).unwrap_or_default()),
                    DelegationOutcome::Failed(why) => Err(why.to_string()),
                });
                (delegation.child, outcome)
            })
            .collect()
    }

    /// Ask for the conversation an agent that was handed work is doing it in.
    pub fn open_delegated(&mut self, conversation: i32, cx: &mut Context<Self>) {
        cx.emit(ConversationEvent::Open(conversation));
    }

    /// The notes of the turn that is running or was last run, and whether
    /// the agent has read each.
    pub fn notes(&self) -> Vec<(String, bool)> {
        self.live.notes.iter().map(|note| (note.text.to_string(), note.read)).collect()
    }

    /// Whether what is typed while the agent works reaches it as a note.
    pub fn takes_notes(&self) -> bool {
        self.live.takes_notes
    }

    // ---- the agent's questions ---------------------------------------------

    /// How far the user is through what the agent asked, kept in step with
    /// what the session says is waiting: a new set starts at its first
    /// question, a set that is no longer waiting is forgotten.
    fn asking(&mut self) -> Option<&mut Asking> {
        match &self.live.question {
            None => self.asking = None,
            Some(waiting) => {
                if self.asking.as_ref().is_none_or(|asking| asking.id != waiting.id) {
                    tracing::info!("[native] question asked questions={}", waiting.questions.len());
                    self.asking = Some(Asking::new(waiting));
                }
            }
        }
        self.asking.as_mut()
    }

    /// The question in front, which one it is counted from one, and how
    /// many there are.
    pub fn question(&mut self) -> Option<(codeg_lib::acp::question::QuestionSpec, usize, usize)> {
        let asking = self.asking()?;
        let (at, of) = asking.place();
        Some((asking.current()?.clone(), at, of))
    }

    /// Whether a choice of the question in front is picked (on a question
    /// that allows several).
    pub fn is_option_picked(&mut self, label: &str) -> bool {
        self.asking().is_some_and(|asking| asking.is_picked(label))
    }

    fn send_answer(&mut self, answer: codeg_lib::acp::question::QuestionAnswer, cx: &mut Context<Self>) {
        let (Some(connection), Some(question)) = (&self.connection, &self.live.question) else { return };
        let (id, question) = (connection.id.clone(), question.id.clone());
        tracing::info!("[native] question answered declined={} answers={}", answer.declined, answer.answers.len());
        self.call(cx, move |core| async move { core.answer_question(&id, &question, answer).await });
    }

    /// Click a choice of the question in front.
    pub fn pick_option(&mut self, label: &str, cx: &mut Context<Self>) {
        if let Some(answer) = self.asking().and_then(|asking| asking.pick(label)) {
            self.send_answer(answer, cx);
        }
        cx.notify();
    }

    /// Done with a question that allows several choices.
    pub fn confirm_options(&mut self, cx: &mut Context<Self>) {
        if let Some(answer) = self.asking().and_then(|asking| asking.confirm()) {
            self.send_answer(answer, cx);
        }
        cx.notify();
    }

    /// Answer the question in front in the user's own words. Returns
    /// whether there were any.
    fn say_answer(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        if let Some(answer) = self.asking().and_then(|asking| asking.say(text)) {
            self.send_answer(answer, cx);
        }
        cx.notify();
        true
    }

    /// Answer none of them: the agent goes on by its own judgment.
    pub fn decline_question(&mut self, cx: &mut Context<Self>) {
        if self.asking().is_some() {
            self.send_answer(Asking::declined(), cx);
        }
        cx.notify();
    }

    /// Run a core call whose only news is failure.
    fn call<F>(&mut self, cx: &mut Context<Self>, call: impl FnOnce(Arc<Core>) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let done = self.core.spawn(call(self.core.clone()));
        cx.spawn(async move |this, cx| {
            let result = match done.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.failure = Some(error.into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Take up the offer to install the agent's adapter, if one is standing.
    pub fn accept_install(&mut self, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::NotInstalled(_)) {
            self.install(cx);
        }
    }

    /// Install the agent's adapter, then carry on with what was being sent.
    fn install(&mut self, cx: &mut Context<Self>) {
        self.phase = Phase::Installing;
        self.tell_tab(cx);
        let core = self.core.clone();
        let agent = self.subject.agent;
        cx.spawn(async move |this, cx| {
            let installed = core.spawn({
                let core = core.clone();
                async move { core.install_agent(agent, false, format!("native-install-{}", std::process::id())).await }
            });
            let result = match installed.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(version) => {
                    tracing::info!("[native] installed {agent} {}", version.as_deref().unwrap_or("(version unknown)"));
                    this.connect(cx);
                }
                Err(error) => {
                    tracing::error!("[native] installing {agent} failed: {error}");
                    this.phase = Phase::Idle;
                    this.returned = this.queued.take();
                    this.failure = Some(error.into());
                    this.tell_tab(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ---- rendering --------------------------------------------------------

    fn render_item(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let stored = self.history.len();
        let item = if index < stored { self.history.get(index) } else { self.live.items.get(index - stored) };
        let Some(item) = item else { return div().into_any_element() };
        let streaming = self.stream.as_ref().filter(|stream| index >= stored && stream.at == index - stored);
        let theme = cx.theme();
        let body = match item {
            Item::User { text, images } => {
                // The files that went with it come back inside its text, as
                // links: shown as what they are, beside what was typed.
                let (typed, files) = attach::split_references(text);
                v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .bg(theme.accent)
                    .when(!images.is_empty(), |bubble| {
                        bubble.child(h_flex().gap_2().flex_wrap().children(
                            images.iter().map(|image| img(image.clone()).max_h(px(200.)).max_w(px(360.)).rounded_md()),
                        ))
                    })
                    .when(!files.is_empty(), |bubble| {
                        bubble.child(h_flex().gap_2().flex_wrap().children(files.into_iter().map(|file| file_chip(&file, theme))))
                    })
                    // What the user typed, as typed: line breaks kept,
                    // Markdown syntax not interpreted. A long one is cut
                    // until it is asked for in full.
                    .when(!typed.is_empty(), |bubble| match cut_long_message(&typed) {
                        None => bubble.child(div().child(typed)),
                        Some(cut) => {
                            let opened = self.opened.contains(&index);
                            let label = if opened { "Folder.chat.messageList.showLess" } else { "Folder.chat.messageList.showMore" };
                            bubble.child(div().child(if opened { typed } else { cut })).child(
                                div().id(("message-more", index)).test_support().child(
                                    Button::new(("message-more-button", index))
                                        .ghost()
                                        .xsmall()
                                        .label(self.t(label))
                                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx))),
                                ),
                            )
                        }
                    })
                    .into_any_element()
            }
            Item::Stats(stats) => {
                let mut said: Vec<String> = stats.model.iter().map(|model| model.to_string()).collect();
                if let Some(took) = stats.took_ms {
                    let took = how_long(&self.catalog, took.div_ceil(1000));
                    said.push(self.catalog.tf("Folder.chat.messageList.workedFor", &[("duration", took.as_str().into())]));
                }
                if let Some(tokens) = stats.tokens {
                    let names = ["tokenInput", "tokenOutput", "tokenCacheRead", "tokenCacheWrite"];
                    said.extend(names.iter().zip(tokens).filter(|(_, count)| *count > 0).map(|(name, count)| {
                        format!("{} {}", self.catalog.t(&format!("Folder.chat.messageList.{name}")), short_count(count))
                    }));
                }
                if let Some(ended) = stats.ended {
                    said.push(ended.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string());
                }
                div().text_xs().text_color(theme.muted_foreground).child(said.join(" · ")).into_any_element()
            }
            Item::Assistant { markdown } => {
                let view = match streaming {
                    Some(stream) => TextView::new(&stream.view),
                    None => TextView::markdown(("assistant", index), markdown.clone()),
                };
                let answer = Self::answer(view, self.t("Folder.chat.messageList.copyMessage"));
                // Right-clicking an answer: copy all of it, or branch the session after it.
                let (copy, fork) = (self.t("Folder.chat.messageList.copyMessage"), self.t("Folder.chat.messageList.forkFromHere"));
                let make_task = self.t("Tasks.createFromMessage");
                let (markdown, forks, this) = (markdown.clone(), self.forks() && streaming.is_none(), cx.entity().downgrade());
                div()
                    .id(("answer", index))
                    .test_support()
                    .w_full()
                    .child(answer)
                    .context_menu(move |menu, _, _| {
                        let (markdown, this, tasked) = (markdown.clone(), this.clone(), this.clone());
                        let menu = menu.item(PopupMenuItem::new(copy.clone()).on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(markdown.to_string()));
                        }));
                        let menu = menu.item(PopupMenuItem::new(make_task.clone()).on_click(move |_, _, cx| {
                            let _ = tasked.update(cx, |this, cx| this.make_task_from(index, cx));
                        }));
                        match forks {
                            true => menu.item(PopupMenuItem::new(fork.clone()).on_click(move |_, _, cx| {
                                let _ = this.update(cx, |this, cx| this.fork(Some(index), cx));
                            })),
                            false => menu,
                        }
                    })
                    .into_any_element()
            }
            Item::Thinking { text } => {
                let coming_in = index + 1 == stored + self.live.items.len() && index >= stored && self.live.streaming_thought();
                self.render_thinking(index, text, coming_in, self.opened.contains(&index), cx)
            }
            Item::System { text } => div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(clip(text, 4))
                .into_any_element(),
            Item::Compaction { read, summary, failed, done } => self.render_compaction(index, read, summary.as_ref(), (*failed, *done), cx),
            Item::Tool { name, input, output, failed, done, images } => {
                let opened = self.opened.contains(&index);
                let card = self.render_tool(index, name, input.as_ref(), output.as_ref(), (*failed, *done), opened, cx);
                // What the tool gave back to look at, under its card.
                let card = match images.is_empty() {
                    true => card,
                    false => {
                        let copy = self.t("Folder.chat.messageList.copyImage");
                        let pictures = images.iter().enumerate().map(|(place, image)| {
                            let (copy, copied) = (copy.clone(), image.clone());
                            div()
                                .id(SharedString::from(format!("tool-image-{index}-{place}")))
                                .child(img(image.clone()).max_h(px(320.)).max_w(px(480.)).rounded_md())
                                .context_menu(move |menu, _, _| {
                                    let copied = copied.clone();
                                    menu.item(PopupMenuItem::new(copy.clone()).on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_image(&copied));
                                    }))
                                })
                        });
                        v_flex().gap_2().child(card).child(h_flex().gap_2().flex_wrap().children(pictures)).into_any_element()
                    }
                };
                // A tool call that handed work to another agent: who has
                // it, how it stands, and the way to its conversation.
                match index.checked_sub(stored).and_then(|at| self.live.delegation_at(at)) {
                    Some(delegation) => {
                        v_flex().gap_1().child(card).child(self.render_delegation(index, delegation, cx)).into_any_element()
                    }
                    None => card,
                }
            }
        };
        div().w_full().px_6().py_2().child(body).into_any_element()
    }

    /// An answer's text: selectable, and every code block in it with a
    /// button that copies the code.
    fn answer(view: TextView, copy: SharedString) -> TextView {
        view.selectable(true).code_block_actions(move |block, _, _| {
            let code = block.code();
            // One button per block: its id must differ from its siblings'.
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(code.as_ref(), &mut hasher);
            let id = SharedString::from(format!("copy-code-{:x}", std::hash::Hasher::finish(&hasher)));
            Button::new(id).ghost().xsmall().label(copy.clone()).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
            })
        })
    }

    /// The agent's thinking. While it comes in, its latest lines; afterwards
    /// one line that opens into all of it.
    fn render_thinking(
        &self,
        index: usize,
        text: &SharedString,
        coming_in: bool,
        opened: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let block = |text: SharedString| {
            div().pl_3().border_l_2().border_color(theme.border).text_sm().text_color(theme.muted_foreground).child(text)
        };
        if coming_in {
            let lines: Vec<&str> = text.lines().collect();
            let latest = lines[lines.len().saturating_sub(THINKING_LINES)..].join("\n");
            return v_flex()
                .gap_1()
                .child(div().text_xs().text_color(theme.muted_foreground).child(self.t("Folder.chat.reasoning.thinking")))
                .child(block(latest.into()))
                .into_any_element();
        }
        let first_line: SharedString = text.lines().next().unwrap_or_default().to_string().into();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .id(("thinking", index))
                    .test_support()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx)))
                    .child(div().flex_none().w_3().child(if opened { "▾" } else { "▸" }))
                    .child(div().flex_none().child(self.t("Folder.chat.reasoning.thoughtForSeconds")))
                    .when(!opened, |row| row.child(div().flex_1().min_w_0().truncate().child(first_line))),
            )
            .when(opened, |column| column.child(block(clip(text, OPENED_LINES))))
            .into_any_element()
    }

    /// Open or close the card at `index` (a tool's, or the thinking).
    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.opened.remove(&index) {
            self.opened.insert(index);
        }
        // Its height changed.
        self.list.remeasure_items(index..index + 1);
        cx.notify();
    }

    /// The line across the conversation where the agent made room: what
    /// happened, how much smaller the conversation got and how long it
    /// took, and under it (when asked for) the summary that was kept.
    fn render_compaction(&self, index: usize, read: &Compaction, summary: Option<&SharedString>, (failed, done): (bool, bool), cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let t = |key: &str| self.t(&format!("Folder.chat.contextCompaction.{key}"));
        let label = match (failed, done, read.shrank()) {
            (true, _, _) => t("failed"),
            (false, false, _) => t("compacting"),
            (false, true, Some((before, after))) => self
                .catalog
                .tf("Folder.chat.contextCompaction.compactedTokens", &[("before", crate::compaction::grouped(before).into()), ("after", crate::compaction::grouped(after).into())])
                .into(),
            (false, true, None) => t("compacted"),
        };
        // Why it happened, after the label: the agent's reason for failing,
        // or what set it off (in the two words every agent shares, else its own).
        let why: Option<SharedString> = read.error.clone().map(Into::into).or_else(|| match read.trigger() {
            Some(crate::compaction::Trigger::Manual) => Some(t("triggerManual")),
            Some(crate::compaction::Trigger::Automatic) => Some(t("triggerAutomatic")),
            None => read.trigger.clone().map(Into::into),
        });
        let opened = self.opened.contains(&index);
        let rule = || div().flex_1().h(px(1.)).bg(theme.border);
        let line = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .text_xs()
            .text_color(if failed { theme.danger } else { theme.muted_foreground })
            .child(rule())
            .child(div().flex_none().child(label))
            .children(read.took().filter(|_| done && !failed).map(|took| div().flex_none().child(format!("· {took}"))))
            .children(why.map(|why| div().flex_none().max_w(px(320.)).truncate().child(format!("· {why}"))))
            .children(summary.map(|_| {
                h_flex()
                    .id(("compaction-summary", index))
                    .test_support()
                    .flex_none()
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx)))
                    .child(t("summary"))
                    .child(if opened { "▾" } else { "▸" })
            }))
            .child(rule());
        v_flex()
            .w_full()
            .gap_1()
            .child(line)
            .children(summary.filter(|_| opened).map(|summary| {
                div()
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(TextView::markdown(("compaction-kept", index), summary.clone()).selectable(true))
            }))
            .into_any_element()
    }

    /// Whether the card at `index` has been opened.
    pub fn is_opened(&self, index: usize) -> bool {
        self.opened.contains(&index)
    }

    /// A tool call's card: a line saying what it does, then what its kind
    /// calls for (a command's output, a change as a diff), cut short until
    /// the line is clicked.
    #[allow(clippy::too_many_arguments)]
    fn render_tool(
        &self,
        index: usize,
        name: &SharedString,
        input: Option<&ToolInput>,
        output: Option<&SharedString>,
        (failed, done): (bool, bool),
        opened: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let (mark, mark_color) = match (failed, done) {
            (true, _) => ("✗", theme.danger),
            (false, true) => ("✓", theme.success),
            (false, false) => ("…", theme.muted_foreground),
        };
        let first_line = |text: &SharedString| -> SharedString { text.lines().next().unwrap_or_default().to_string().into() };
        // What the call is, in one line; and what of its input needs room.
        let (subject, body): (Option<SharedString>, Option<AnyElement>) = match input {
            Some(ToolInput::Command(command)) => {
                let rest = command.lines().count() > 1;
                (
                    Some(format!("$ {}", first_line(command)).into()),
                    rest.then(|| Self::tool_text(clip(command, if opened { OPENED_LINES } else { INPUT_LINES }), false, theme)),
                )
            }
            Some(ToolInput::Read { path }) => (Some(path.clone()), None),
            Some(ToolInput::Edit { path, removed, added }) => {
                let lines = tool::diff(removed, added, DIFF_CONTEXT);
                let shown = if opened { OPENED_LINES } else { OUTPUT_LINES };
                (Some(path.clone()), (!lines.is_empty()).then(|| Self::render_diff(&lines, shown, theme)))
            }
            Some(ToolInput::Search { query, scope }) => {
                let subject = match scope {
                    Some(scope) => format!("{query}  ·  {scope}"),
                    None => query.to_string(),
                };
                (Some(subject.into()), None)
            }
            Some(ToolInput::Fetch(target)) => (Some(target.clone()), None),
            // One of the app's own tools: a line saying what it is about.
            Some(ToolInput::Companion { about, .. }) => ((!about.is_empty()).then(|| about.clone()), None),
            Some(ToolInput::Other(text)) => {
                (None, Some(Self::tool_text(clip(text, if opened { OPENED_LINES } else { INPUT_LINES }), false, theme)))
            }
            None => (None, None),
        };
        // A file that was read is not repeated under the card unless asked
        // for, and neither is what one of the app's own tools answered (the
        // answer is on screen where it belongs, or is for the agent alone);
        // other output is shown, cut short.
        let hidden = matches!(input, Some(ToolInput::Read { .. } | ToolInput::Companion { .. })) && !opened && !failed;
        // The app's own tools go by what the settings page calls them.
        let name: SharedString = match input {
            Some(ToolInput::Companion { tool, .. }) => self.t(&format!("AgentTools.{}.label", tool.group())),
            _ => name.clone(),
        };
        let output = output.filter(|text| !hidden && !text.trim().is_empty()).map(|text| {
            div()
                .pt_1()
                .border_t_1()
                .border_color(theme.border)
                .child(Self::tool_text(clip(text, if opened { OPENED_LINES } else { OUTPUT_LINES }), true, theme))
        });
        v_flex()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .id(("tool", index))
                    .test_support()
                    .gap_2()
                    .text_xs()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx)))
                    .child(div().flex_none().text_color(mark_color).child(mark))
                    .child(div().flex_none().font_family(mono.clone()).font_weight(FontWeight::MEDIUM).child(name))
                    .children(subject.map(|subject| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(mono.clone())
                            .text_color(theme.muted_foreground)
                            .child(subject)
                    })),
            )
            .children(body)
            .children(output)
            .into_any_element()
    }

    fn tool_text(text: SharedString, muted: bool, theme: &Theme) -> AnyElement {
        div()
            .font_family(theme.mono_font_family.clone())
            .text_xs()
            .text_color(if muted { theme.muted_foreground } else { theme.foreground })
            .child(text)
            .into_any_element()
    }

    fn render_diff(lines: &[DiffLine], shown: usize, theme: &Theme) -> AnyElement {
        let row = |sign: &'static str, text: &str, color: Hsla, tint: Option<Hsla>| {
            h_flex()
                .gap_2()
                .when_some(tint, |row, tint| row.bg(tint))
                .child(div().flex_none().w_3().text_color(color).child(sign))
                .child(div().flex_1().min_w_0().text_color(color).child(text.to_string()))
        };
        let cut = lines.len() > shown;
        v_flex()
            .font_family(theme.mono_font_family.clone())
            .text_xs()
            .children(lines.iter().take(shown).map(|line| match line {
                DiffLine::Context(text) => row(" ", text, theme.muted_foreground, None),
                DiffLine::Removed(text) => row("-", text, theme.danger, Some(theme.danger.opacity(0.12))),
                DiffLine::Added(text) => row("+", text, theme.success, Some(theme.success.opacity(0.12))),
                DiffLine::Gap => row(" ", "⋯", theme.muted_foreground, None),
            }))
            .when(cut, |diff| diff.child(row(" ", "…", theme.muted_foreground, None)))
            .into_any_element()
    }

    /// Under the header: what the agent has running behind its turns, each
    /// with the way to stop it. It stays put while the transcript scrolls.
    fn render_tasks(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tasks = self.live.running_tasks();
        if tasks.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = tasks.into_iter().enumerate().map(|(index, task)| {
            // What it is doing now, as far as the agent says.
            let doing = [task.phase.as_deref(), task.current_agent.as_deref(), task.summary.as_deref()]
                .into_iter()
                .flatten()
                .find(|said| !said.is_empty())
                .or(task.last_tool_name.as_deref())
                .or(Some(task.description.as_str()).filter(|description| !description.is_empty() && *description != task.name));
            let id = task.task_id.clone();
            let stopping = self.stopping.contains(&task.task_id);
            h_flex()
                .h_7()
                .px_6()
                .gap_3()
                .items_center()
                .text_xs()
                .child(div().flex_none().font_family(theme.mono_font_family.clone()).text_color(muted).child(task.task_type.clone()))
                .child(div().flex_none().max_w_1_2().truncate().child(task.name.clone()))
                .when(task.state != "running", |row| row.child(div().flex_none().text_color(theme.warning).child(task.state.clone())))
                .child(div().flex_1().min_w_0().truncate().text_color(muted).children(doing.map(|doing| clip(doing, 1))))
                .children(task.usage.as_ref().map(|usage| {
                    let count = crate::i18n::Arg::Number(usage.total_tokens as f64);
                    div().flex_none().text_color(muted).child(self.catalog.tf("Folder.chat.asyncTasks.tokens", &[("count", count)]))
                }))
                .when(task.can_stop, |row| {
                    row.child(
                        div().id(("task-stop", index)).test_support().flex_none().child(
                            Button::new(("task-stop-button", index))
                                .ghost()
                                .xsmall()
                                .label(self.t("Folder.chat.asyncTasks.stop"))
                                .loading(stopping)
                                .disabled(stopping || self.connection.is_none())
                                .on_click(cx.listener(move |this, _, _, cx| this.stop_task(id.clone(), cx))),
                        ),
                    )
                })
        });
        Some(v_flex().flex_none().border_b_1().border_color(theme.border).bg(theme.muted.opacity(0.3)).children(rows).into_any_element())
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .flex_none()
            .h_10()
            .px_6()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(self.title()))
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.subject.agent.to_string()),
            )
            .children(self.subject.branch.clone().map(|branch| {
                div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(branch)
            }))
            // The user's messages, to jump to: worth it once there are a few.
            .when(self.prompts().len() > 1, |header| {
                let places = self.prompts();
                let label = self.catalog.tf("Folder.chat.messageNav.collapsedSummary", &[("count", crate::i18n::Arg::Number(places.len() as f64))]);
                let this = cx.entity().downgrade();
                header.child(
                    div().id("message-nav").test_support().flex_none().child(
                        Button::new("message-nav-button").ghost().xsmall().label(label).dropdown_menu(move |mut menu, _, _| {
                            for (ordinal, (index, line)) in places.iter().enumerate() {
                                let (this, index) = (this.clone(), *index);
                                menu = menu.item(PopupMenuItem::new(format!("{}. {line}", ordinal + 1)).on_click(move |_, _, cx| {
                                    let _ = this.update(cx, |this, cx| this.jump_to(index, cx));
                                }));
                            }
                            menu.max_h(px(420.)).scrollable(true)
                        }),
                    ),
                )
            })
            // What has been said so far, as a file: Markdown, or a page.
            .when(self.subject.conversation_id.is_some(), |header| {
                let (this, kinds) = (cx.entity().downgrade(), [(self.t("Folder.conversation.exportMarkdown"), Exported::Markdown), (self.t("Folder.conversation.exportHtml"), Exported::Html)]);
                header.child(div().id("export").test_support().flex_none().child(
                    Button::new("export-button").ghost().xsmall().label(self.t("Folder.conversation.exportConversation")).dropdown_menu(move |mut menu, _, _| {
                        for (label, kind) in kinds.clone() {
                            let this = this.clone();
                            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                                let _ = this.update(cx, |this, cx| this.export(kind, cx));
                            }));
                        }
                        menu
                    }),
                ))
            })
            // Only where the agent can do it; greyed while a turn runs.
            .when(self.forks(), |header| {
                header.child(
                    div().id("fork").test_support().flex_none().child(
                        Button::new("fork-button")
                            .ghost()
                            .xsmall()
                            .label(self.t("Folder.conversation.forkSession"))
                            .disabled(!self.can_fork())
                            .on_click(cx.listener(|this, _, _, cx| this.fork(None, cx))),
                    ),
                )
            })
    }

    /// Before the first prompt of a new conversation: which agent to ask.
    fn render_agent_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let agents = self.choices.iter().enumerate().map(|(index, agent)| {
            let agent = *agent;
            Button::new(("agent", index))
                .small()
                .label(agent.to_string())
                .when(agent == self.subject.agent, |button| button.primary())
                .on_click(cx.listener(move |this, _, _, cx| this.choose_agent(agent, cx)))
        });
        v_flex()
            .flex_1()
            // In a short window it gives way, not the box to type in under it.
            .min_h_0()
            .overflow_hidden()
            .items_center()
            .justify_center()
            .gap_4()
            .p_6()
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(self.t("Folder.sidebar.newConversation")))
            .child(h_flex().gap_2().flex_wrap().justify_center().max_w(px(720.)).children(agents))
            .into_any_element()
    }

    fn render_permission(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let permission = self.live.permission.as_ref()?;
        let options = permission.options.iter().enumerate().map(|(index, option)| {
            let id = option.option_id.clone();
            div().id(SharedString::from(format!("permission-{}", option.option_id))).test_support().child(
                Button::new(("permission", index))
                    .small()
                    .label(option.name.clone())
                    .when(option.kind.starts_with("allow"), |button| button.primary())
                    .on_click(cx.listener(move |this, _, _, cx| this.answer_permission(id.clone(), cx))),
            )
        });
        Some(
            v_flex()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().warning)
                .child(
                    v_flex()
                        .gap_1()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(permission.title.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(self.t("Folder.chat.permissionDialog.subtitle")),
                        ),
                )
                .child(h_flex().gap_2().flex_wrap().children(options))
                .into_any_element(),
        )
    }

    /// The files offered for the `@name` being typed, above the composer.
    fn render_mention(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mention = self.mention.as_ref()?;
        let theme = cx.theme();
        if mention.choices.is_empty() {
            // Nothing like it. For files, said only once the folder has been read.
            let said = match mention.commands {
                true => Some("Folder.chat.messageInput.slashSearchEmpty"),
                false => self.folder_files.is_some().then_some("Folder.sidebar.noConversationsFound"),
            };
            return said.map(|key| div().p_2().text_xs().text_color(theme.muted_foreground).child(self.t(key)).into_any_element());
        }
        let rows = mention.choices.iter().enumerate().map(|(index, path)| {
            // A file: its name, then the folder it is in. A command: its
            // name after a slash, then what it does.
            let (folder, name) = match (mention.commands, path.trim_end_matches('/').rsplit_once('/')) {
                (true, _) => (mention.about.get(index).filter(|about| !about.is_empty()).cloned(), format!("/{path}")),
                (false, Some((folder, name))) => (Some(folder.to_string()), name.to_string()),
                (false, None) => (None, path.trim_end_matches('/').to_string()),
            };
            let name = if !mention.commands && path.ends_with('/') { format!("{name}/") } else { name };
            h_flex()
                .id(("mention", index))
                .test_support()
                .w_full()
                .px_2()
                .py_1()
                .gap_2()
                .rounded_sm()
                .cursor_pointer()
                .when(index == mention.chosen, |row| row.bg(theme.accent))
                .hover(|row| row.bg(theme.accent))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_mention(index, window, cx)))
                .child(div().flex_none().text_sm().child(name))
                .children(folder.map(|folder| div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(folder)))
        });
        Some(
            v_flex()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .children(rows)
                .into_any_element(),
        )
    }

    /// The question the agent waits on, above the box the user may answer
    /// it in: its choices as buttons, one question at a time.
    fn render_question(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (question, at, of) = self.question()?;
        let picked: Vec<bool> = question.options.iter().map(|option| self.is_option_picked(&option.label)).collect();
        let last = at >= of;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let options = question.options.iter().enumerate().map(|(index, option)| {
            let label = option.label.clone();
            v_flex()
                .gap_0p5()
                .child(
                    div().id(("question-option", index)).test_support().child(
                        Button::new(("question-option-button", index))
                            .small()
                            .label(option.label.clone())
                            .when(picked[index], |button| button.primary())
                            .when(!picked[index], |button| button.outline())
                            .on_click(cx.listener(move |this, _, _, cx| this.pick_option(&label, cx))),
                    ),
                )
                .when(!option.description.is_empty(), |choice| {
                    choice.child(div().max_w(px(260.)).text_xs().text_color(muted).child(option.description.clone()))
                })
        });
        let kind = if question.multi_select { "Folder.chat.askQuestion.multiSelect" } else { "Folder.chat.askQuestion.singleSelect" };
        let confirm = question.multi_select.then(|| {
            div().id("question-confirm").test_support().child(
                Button::new("question-confirm-button")
                    .primary()
                    .small()
                    .label(self.t(if last { "Folder.chat.askQuestion.submit" } else { "Folder.chat.askQuestion.next" }))
                    .on_click(cx.listener(|this, _, _, cx| this.confirm_options(cx))),
            )
        });
        Some(
            v_flex()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.warning)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(self.t("Folder.chat.askQuestion.title")))
                        .when(of > 1, |title| title.child(div().text_xs().text_color(muted).child(format!("{at}/{of}"))))
                        .child(div().flex_1())
                        .child(
                            div().id("question-skip").test_support().child(
                                Button::new("question-skip-button")
                                    .ghost()
                                    .xsmall()
                                    .label(self.t("Folder.chat.askQuestion.skip"))
                                    .on_click(cx.listener(|this, _, _, cx| this.decline_question(cx))),
                            ),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_start()
                        .when(!question.header.is_empty(), |line| {
                            line.child(
                                div()
                                    .flex_none()
                                    .px_1()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(question.header.clone()),
                            )
                        })
                        .child(div().flex_1().min_w_0().text_sm().child(question.question.clone()))
                        .child(div().flex_none().text_xs().text_color(muted).child(self.t(kind))),
                )
                .child(h_flex().gap_3().flex_wrap().items_start().children(options))
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .children(confirm)
                        // The box under the card takes an answer in the user's own words.
                        .child(div().text_xs().text_color(muted).child(format!(
                            "{}：{}",
                            self.t("Folder.chat.askQuestion.other"),
                            self.t("Folder.chat.askQuestion.otherPlaceholder")
                        ))),
                )
                .into_any_element(),
        )
    }

    /// Under the tool call that handed work on: the agent that has it, what
    /// it was asked, how it stands, and what it said at the end.
    fn render_delegation(&self, index: usize, delegation: &Delegation, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (state, colour): (SharedString, Hsla) = match &delegation.outcome {
            None => (self.t("Folder.chat.delegation.status.running"), theme.primary),
            Some(DelegationOutcome::Done { seconds, .. }) => {
                (format!("{} · {seconds:.1}s", self.t("Folder.chat.delegation.status.ok")).into(), theme.success)
            }
            Some(DelegationOutcome::Failed(why)) => {
                // The core's code for why, in words where the catalog has them.
                let key = format!("Folder.chat.delegation.status.err.{why}");
                let said = match self.catalog.has(&key) {
                    true => self.t(&key),
                    false => format!("{} · {why}", self.t("Folder.chat.delegation.status.err.default")).into(),
                };
                (said, theme.danger)
            }
        };
        let said = match &delegation.outcome {
            Some(DelegationOutcome::Done { said: Some(said), .. }) if !said.is_empty() => Some(said.clone()),
            _ => None,
        };
        let child = delegation.child;
        v_flex()
            .ml_4()
            .gap_1()
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(delegation.agent.to_string()))
                    .child(div().flex_none().text_xs().text_color(colour).child(state))
                    .child(div().flex_1())
                    .child(
                        div().id(("delegation-open", index)).test_support().flex_none().child(
                            Button::new(("delegation-open-button", index))
                                .ghost()
                                .xsmall()
                                .label(self.t("Folder.chat.delegation.openDetail"))
                                .on_click(cx.listener(move |this, _, _, cx| this.open_delegated(child, cx))),
                        ),
                    ),
            )
            .when(!delegation.task.is_empty(), |card| {
                card.child(div().text_xs().text_color(muted).child(clip(&delegation.task, 3)))
            })
            .children(said.map(|said| div().text_sm().child(clip(&said, 8))))
            .into_any_element()
    }

    /// The agent's plan: its steps, and how far it is through them.
    pub fn plan(&self) -> Vec<(String, crate::live::StepState)> {
        self.live.plan.iter().map(|step| (step.text.to_string(), step.state)).collect()
    }

    /// The commands the agent offers, by name.
    pub fn commands(&self) -> Vec<String> {
        self.live.commands.iter().map(|command| command.name.clone()).collect()
    }

    /// How much of the model's context is in use, as a share of a hundred.
    pub fn context_used(&self) -> Option<u32> {
        let (used, of) = self.live.usage.filter(|(_, of)| *of > 0)?;
        Some(((used as f64 / of as f64) * 100.0).round().min(100.0) as u32)
    }

    /// What the session last had to say on the side.
    pub fn side_notice(&self) -> Option<String> {
        self.live.notice.as_ref().map(|notice| notice.text.to_string())
    }

    /// The plan the agent keeps, above the composer: one line while folded
    /// (how far it is, and the step it is on), its steps when opened.
    fn render_plan(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::live::StepState;
        if self.live.plan.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let done = self.live.plan.iter().filter(|step| step.state == StepState::Done).count();
        let on = self.live.plan.iter().find(|step| step.state == StepState::Running).or_else(|| {
            self.live.plan.iter().find(|step| step.state == StepState::Waiting)
        });
        let header = h_flex()
            .id("plan-header")
            .test_support()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.plan_opened = !this.plan_opened;
                cx.notify();
            }))
            .child(div().flex_none().text_xs().text_color(muted).child(if self.plan_opened { "▾" } else { "▸" }))
            .child(div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(self.t("Folder.chat.agentPlanOverlay.title")))
            .child(div().flex_none().text_xs().text_color(muted).child(format!("{done}/{}", self.live.plan.len())))
            .when(!self.plan_opened, |line| {
                line.children(on.map(|step| div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(step.text.clone())))
            });
        let steps = self.plan_opened.then(|| {
            v_flex().gap_0p5().children(self.live.plan.iter().map(|step| {
                let (mark, colour) = match step.state {
                    StepState::Done => ("✓", theme.success),
                    StepState::Running => ("●", theme.primary),
                    StepState::Waiting => ("○", muted),
                };
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(div().flex_none().w_4().text_xs().text_color(colour).child(mark))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .when(step.state == StepState::Done, |text| text.text_color(muted))
                            .child(step.text.clone()),
                    )
            }))
        });
        Some(
            v_flex()
                .gap_1()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(header)
                .children(steps)
                .into_any_element(),
        )
    }

    /// What the session had to say on the side, above the composer.
    fn render_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.live.notice.as_ref()?;
        let theme = cx.theme();
        let colour = if notice.grave { theme.danger } else { theme.muted_foreground };
        Some(div().px_1().text_xs().text_color(colour).child(clip(&notice.text, 4)).into_any_element())
    }

    /// What the user said while the agent worked, and whether it has looked.
    fn render_notes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.live.notes.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let rows = self.live.notes.iter().map(|note| {
            // Left unread when the turn ended: the agent never looked.
            let (state, colour) = match (note.read, self.live.turn_active) {
                (true, _) => (self.t("LiveFeedback.delivered"), theme.success),
                (false, true) => (self.t("LiveFeedback.pending"), theme.muted_foreground),
                (false, false) => (self.t("LiveFeedback.turnEndedUnread"), theme.warning),
            };
            h_flex()
                .gap_2()
                .items_start()
                .child(div().flex_1().min_w_0().text_sm().child(note.text.clone()))
                .child(div().flex_none().text_xs().text_color(colour).child(state))
        });
        Some(
            v_flex()
                .gap_1()
                .p_2()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(div().text_xs().text_color(theme.muted_foreground).child(self.t("LiveFeedback.dialogTitle")))
                .children(rows)
                .into_any_element(),
        )
    }

    fn render_install(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (message, installing) = match &self.phase {
            // The core's own message stays in the log; this is the catalog's.
            Phase::NotInstalled(_) => {
                // Claude Code and Codex are reached through an adapter
                // package that is separate from the vendor's own CLI.
                let key = match self.subject.agent {
                    AgentType::ClaudeCode | AgentType::Codex => "Folder.chat.acpConnections.blocked.adapterMissing",
                    _ => "Folder.chat.acpConnections.blocked.sdkMissing",
                };
                let agent = self.subject.agent.to_string();
                (self.catalog.tf(key, &[("agent", agent.as_str().into())]).into(), false)
            }
            Phase::Installing => (self.t("McpSettings.actions.installing"), true),
            _ => return None,
        };
        Some(
            h_flex()
                .gap_3()
                .p_3()
                .items_center()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .child(div().flex_1().min_w_0().text_sm().child(message))
                .child(
                    div().id("install-agent").test_support().child(
                        Button::new("install")
                            .small()
                            .primary()
                            .loading(installing)
                            .label(self.t("AcpAgentSettings.actions.install"))
                            .on_click(cx.listener(|this, _, _, cx| this.accept_install(cx))),
                    ),
                )
                .into_any_element(),
        )
    }

    /// One button per selector the agent offers, each opening its choices.
    fn render_selectors(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.connection.is_none() {
            return Vec::new();
        }
        let view = cx.entity().downgrade();
        struct Choice {
            name: String,
            value: String,
            in_force: bool,
        }
        struct Group {
            heading: Option<String>,
            choices: Vec<Choice>,
        }
        /// A selector with a list to pick from.
        struct Select {
            id: String,
            label: String,
            groups: Vec<Group>,
            /// How a picked value becomes a selector.
            selector: Rc<dyn Fn(String) -> Selector>,
        }
        let mut selects: Vec<Select> = Vec::new();
        let mut toggles: Vec<AnyElement> = Vec::new();

        // Agents that predate selectors report their modes apart; the ones
        // that have selectors list the mode among them.
        let mode_is_a_selector = self.live.config_options.iter().any(|option| option.category.as_deref() == Some("mode"));
        if let Some(modes) = self.live.modes.as_ref().filter(|_| !mode_is_a_selector) {
            let current = modes.available_modes.iter().find(|mode| mode.id == modes.current_mode_id);
            let label = current.map_or_else(|| modes.current_mode_id.clone(), |mode| mode.name.clone());
            let choices = modes
                .available_modes
                .iter()
                .map(|mode| Choice {
                    name: mode.name.clone(),
                    value: mode.id.clone(),
                    in_force: mode.id == modes.current_mode_id,
                })
                .collect();
            selects.push(Select {
                id: "mode".into(),
                label,
                groups: vec![Group { heading: None, choices }],
                selector: Rc::new(Selector::Mode),
            });
        }
        for (index, option) in self.live.config_options.iter().enumerate() {
            let id = option.id.clone();
            match &option.kind {
                SessionConfigKindInfo::Select(select) => {
                    let choices_of = |options: &[codeg_lib::acp::types::SessionConfigSelectOptionInfo]| {
                        options
                            .iter()
                            .map(|choice| Choice {
                                name: choice.name.clone(),
                                value: choice.value.clone(),
                                in_force: choice.value == select.current_value,
                            })
                            .collect::<Vec<_>>()
                    };
                    let mut groups = Vec::new();
                    if !select.options.is_empty() {
                        groups.push(Group { heading: None, choices: choices_of(&select.options) });
                    }
                    groups.extend(select.groups.iter().map(|group| Group {
                        heading: Some(group.name.clone()),
                        choices: choices_of(&group.options),
                    }));
                    let label = format!("{}: {}", option.name, selected_name(option));
                    selects.push(Select {
                        id: id.clone(),
                        label,
                        groups,
                        selector: Rc::new(move |value| Selector::Config { id: id.clone(), value }),
                    });
                }
                SessionConfigKindInfo::Boolean(flag) => {
                    let turned = (!flag.current_value).to_string();
                    toggles.push(
                        div()
                            .id(SharedString::from(format!("selector-{id}")))
                            .test_support()
                            .child(
                                Button::new(("toggle", index))
                                    .ghost()
                                    .xsmall()
                                    .label(format!("{} {}", option.name, selected_name(option)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.choose(Selector::Config { id: id.clone(), value: turned.clone() }, cx)
                                    })),
                            )
                            .into_any_element(),
                    );
                }
            }
        }

        let buttons = selects.into_iter().enumerate().map(|(index, Select { id, label, groups, selector })| {
            let view = view.clone();
            let button = Button::new(("selector", index)).ghost().xsmall().label(label).dropdown_menu(
                move |mut menu, _, _| {
                    for group in &groups {
                        if let Some(heading) = &group.heading {
                            menu = menu.separator().label(heading.clone());
                        }
                        for Choice { name, value, in_force } in &group.choices {
                            let (view, selector, value) = (view.clone(), selector.clone(), value.clone());
                            menu = menu.item(PopupMenuItem::new(name.clone()).checked(*in_force).on_click(
                                move |_, _, cx| {
                                    let _ = view.update(cx, |this, cx| this.choose(selector(value.clone()), cx));
                                },
                            ));
                        }
                    }
                    menu.max_h(px(420.)).scrollable(true)
                },
            );
            div().id(SharedString::from(format!("selector-{id}"))).test_support().child(button).into_any_element()
        });
        buttons.chain(toggles).collect()
    }

    /// The line under the composer: what the session is doing.
    fn session_line(&self, cx: &mut Context<Self>) -> (SharedString, Hsla) {
        let theme = cx.theme();
        if let Some(failure) = self.failure.clone().or_else(|| self.live.error.clone().map(Into::into)) {
            return (failure, theme.danger);
        }
        let key = match (&self.phase, &self.live.status) {
            (Phase::Connecting, _) | (_, Some(ConnectionStatus::Connecting)) => "Folder.chat.chatInput.connecting",
            (Phase::Installing, _) => "McpSettings.actions.installing",
            (Phase::NotInstalled(_), _) => "Folder.chat.agentSelector.notInstalled",
            (_, Some(ConnectionStatus::Prompting)) => "Folder.chat.reasoning.thinking",
            (_, Some(ConnectionStatus::Connected)) => "Folder.statusBar.connection.connected",
            (_, Some(ConnectionStatus::Error)) => "Folder.chat.connectionLifecycle.errors.connectionFailed",
            (_, Some(ConnectionStatus::Disconnected)) | (_, None) => "Folder.statusBar.connection.disconnected",
        };
        // With how long the turn has taken (or the last one took), and how
        // full the model's context is, once the agent has said.
        let mut line = vec![self.catalog.t(key)];
        match (self.turn_began, self.last_took) {
            (Some(began), _) => line.push(how_long(&self.catalog, began.elapsed().as_secs())),
            // Under a second is not worth a word.
            (None, Some(took)) if took.as_secs() > 0 => {
                let took = how_long(&self.catalog, took.as_secs());
                line.push(self.catalog.tf("Folder.chat.messageList.workedFor", &[("duration", took.as_str().into())]));
            }
            (None, _) => {}
        }
        if let Some(share) = self.context_used() {
            line.push(self.catalog.tf("Folder.chat.contentParts.agentProgressContext", &[("pct", share.into())]));
        }
        (line.join(" · ").into(), theme.muted_foreground)
    }

    fn render_composer(&self, question: Option<AnyElement>, cx: &mut Context<Self>) -> impl IntoElement {
        let (line, color) = self.session_line(cx);
        let running = self.live.turn_active || self.queued.is_some() || self.handed_over;
        let button = if running {
            div().id("stop-button").test_support().child(
                Button::new("stop")
                    .danger()
                    .label(self.t("Folder.chat.asyncTasks.stop"))
                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
            )
        } else {
            div().id("send-button").test_support().child(
                Button::new("send")
                    .primary()
                    .label(self.t("Folder.chat.messageInput.send"))
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
            )
        };
        v_flex()
            .flex_none()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(cx.theme().border)
            // Sent, and waiting for the session to come up.
            .children(self.queued.as_ref().map(|outgoing| {
                let pictures = (!outgoing.images.is_empty()).then(|| format!("🖼 × {}", outgoing.images.len()));
                v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .bg(cx.theme().accent)
                    .opacity(0.6)
                    .text_sm()
                    .children(pictures)
                    .child(clip(&outgoing.text, 4))
            }))
            // Lined up behind the turn that is running.
            .children(self.later.iter().enumerate().map(|(index, outgoing)| {
                let pictures = (!outgoing.images.is_empty()).then(|| format!("🖼 × {} ", outgoing.images.len()));
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_lg()
                    .bg(cx.theme().accent)
                    .opacity(0.7)
                    .text_sm()
                    .items_center()
                    .child(div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(self.t("Folder.chat.messageInput.queueMessage")))
                    .child(div().flex_1().min_w_0().truncate().child(format!("{}{}", pictures.unwrap_or_default(), clip(&outgoing.text, 1))))
                    .child(
                        div().id(("later-remove", index)).test_support().flex_none().child(
                            Button::new(("later-remove-button", index))
                                .ghost()
                                .xsmall()
                                .label("×")
                                .on_click(cx.listener(move |this, _, _, cx| this.drop_waiting(index, cx))),
                        ),
                    )
            }))
            .children(self.render_install(cx))
            .children(self.render_permission(cx))
            .children(question)
            .children(self.render_plan(cx))
            .children(self.render_notes(cx))
            .children(self.render_notice(cx))
            .children(self.render_selection(cx))
            .when(!self.attachments.is_empty(), |column| {
                column.child(h_flex().gap_2().flex_wrap().children(self.attachments.iter().enumerate().map(
                    |(index, image)| {
                        h_flex()
                            .items_start()
                            .child(img(image.clone()).size(px(64.)).rounded_md())
                            .child(
                                div().id(SharedString::from(format!("attachment-remove-{index}"))).test_support().child(
                                    Button::new(("attachment-remove", index)).ghost().xsmall().label("×").on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            if index < this.attachments.len() {
                                                this.attachments.remove(index);
                                                cx.notify();
                                            }
                                        }),
                                    ),
                                ),
                            )
                    },
                )))
            })
            .when(!self.files.is_empty(), |column| {
                column.child(h_flex().gap_2().flex_wrap().children(self.files.iter().enumerate().map(|(index, file)| {
                    h_flex().items_center().child(file_chip(file, cx.theme())).child(
                        div().id(SharedString::from(format!("file-remove-{index}"))).test_support().child(
                            Button::new(("file-remove", index)).ghost().xsmall().label("×").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if index < this.files.len() {
                                        this.files.remove(index);
                                        cx.notify();
                                    }
                                },
                            )),
                        ),
                    )
                })))
            })
            .children(self.render_mention(cx))
            .child(
                div()
                    .id("composer")
                    .test_support()
                    // Files dragged in from a file manager.
                    .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                        this.attach_files(dropped.paths().to_vec(), cx);
                    }))
                    // While files are offered for an `@`, the arrows move
                    // through them, Tab takes one and Escape puts the list
                    // away. The box has these keys bound to actions of its
                    // own, which are taken here on their way to it; with
                    // nothing offered they go on to the box as ever.
                    .capture_action(cx.listener(|this, _: &MoveDown, _, cx| match this.offers_files() {
                        true => this.move_mention(1, cx),
                        false => cx.propagate(),
                    }))
                    .capture_action(cx.listener(|this, _: &MoveUp, _, cx| match this.offers_files() {
                        true => this.move_mention(-1, cx),
                        false => cx.propagate(),
                    }))
                    .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                        match this.mention.as_ref().filter(|mention| !mention.choices.is_empty()).map(|mention| mention.chosen) {
                            Some(chosen) => this.pick_mention(chosen, window, cx),
                            None => cx.propagate(),
                        }
                    }))
                    .capture_action(cx.listener(|this, _: &Escape, _, cx| match this.mention.is_some() {
                        true => this.dismiss_mention(cx),
                        false => cx.propagate(),
                    }))
                    .child(Textarea::new(&self.composer).on_paste({
                        let view = cx.entity().downgrade();
                        // Images are taken here; anything else falls through
                        // to the ordinary paste of text.
                        move |item, _, cx| view.update(cx, |this, cx| this.take_clipboard_images(item, cx)).unwrap_or(false)
                    })),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().flex_none().max_w(px(360.)).truncate().text_xs().text_color(color).child(line))
                    // A stored conversation is only read until asked otherwise.
                    .when(self.connection.is_none() && self.phase == Phase::Idle && !running, |row| {
                        row.child(
                            div().id("connect-button").test_support().child(
                                Button::new("connect")
                                    .ghost()
                                    .xsmall()
                                    .label(self.t("AcpAgentSettings.openCode.connect.action"))
                                    .on_click(cx.listener(|this, _, _, cx| this.connect_now(cx))),
                            ),
                        )
                    })
                    .child(h_flex().flex_1().min_w_0().gap_1().flex_wrap().children(self.render_selectors(cx)))
                    // The quick messages, where there are any: one picked goes into the box.
                    .when(!crate::quick::Kept::current(cx).is_empty(), |row| {
                        let (kept, view) = (crate::quick::Kept::current(cx), cx.entity().downgrade());
                        row.child(div().id("quick-messages").test_support().flex_none().child(
                            Button::new("quick-messages-button").ghost().xsmall().label(self.t("Folder.chat.messageInput.quickMessages")).dropdown_menu(
                                move |mut menu, _, _| {
                                    for (index, item) in kept.iter().enumerate() {
                                        let view = view.clone();
                                        menu = menu.item(PopupMenuItem::new(item.title.clone()).on_click(move |_, window, cx| {
                                            let _ = view.update(cx, |this, cx| this.use_quick(index, window, cx));
                                        }));
                                    }
                                    menu.max_h(px(420.)).scrollable(true)
                                },
                            ),
                        ))
                    })
                    .child(
                        div().id("attach-button").test_support().child(
                            Button::new("attach").ghost().xsmall().label("📎").on_click(cx.listener(|this, _, _, cx| this.pick_files(cx))),
                        ),
                    )
                    .child(button),
            )
    }

    fn notice(&self, text: String, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_1()
            .p_6()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(text)
            .into_any_element()
    }
}

impl Render for ConversationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A prompt that could not be sent goes back where it was typed, in
        // front of whatever has been typed since.
        if let Some(Outgoing { text, mut images, mut files }) = self.returned.take() {
            images.append(&mut self.attachments);
            self.attachments = images;
            files.append(&mut self.files);
            self.files = files;
            self.composer.update(cx, |state, cx| {
                let typed = state.value().to_string();
                let both = if typed.trim().is_empty() { text } else { format!("{text}\n{typed}") };
                state.set_value(both, window, cx);
            });
        }
        self.bench_frame(window);
        let empty = self.history.is_empty() && self.live.items.is_empty();
        let body = match &self.load {
            Load::Loading => self.notice(self.catalog.t("SystemSettings.loading"), cx),
            Load::Failed(error) => self.notice(error.clone(), cx),
            Load::Ready if self.untouched() => self.render_agent_choice(cx),
            Load::Ready if empty => div().flex_1().into_any_element(),
            Load::Ready => list(self.list.clone(), cx.processor(Self::render_item))
                .w_full()
                .flex_1()
                .into_any_element(),
        };
        // What is selected in the window's text, which here is the
        // transcript's: the composer and the terminal keep their own.
        if TextSelection::has_selection(window, cx) {
            let text = TextSelection::selected_text(window, cx);
            self.note_selection(text, cx);
        }
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            // A press in the transcript starts a selection over, or ends it.
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.selected.take().is_some() {
                    cx.notify();
                }
            }))
            .child(body);
        let question = self.render_question(cx);
        v_flex()
            .size_full()
            .child(self.render_header(cx))
            .children(self.render_tasks(cx))
            .child(body)
            .child(self.render_composer(question, cx))
    }
}

#[cfg(test)]
mod tests {
    // Named imports: a glob would bring in gpui's `test` macro, which
    // shadows the built-in `#[test]`.
    use super::{clip, items_from_turns, Item};
    use crate::tool::ToolInput;
    use codeg_lib::models::message::{ContentBlock, MessageTurn, TurnRole};

    fn turn(role: TurnRole, blocks: Vec<ContentBlock>) -> MessageTurn {
        MessageTurn {
            id: "t".into(),
            role,
            blocks,
            timestamp: chrono::Utc::now(),
            usage: None,
            duration_ms: None,
            model: None,
            completed_at: None,
            agent_message_id: None,
        }
    }

    fn text(value: &str) -> ContentBlock {
        ContentBlock::Text { text: value.into() }
    }

    /// Joining a conversation that is at work: what its record holds of
    /// the running turn is left out, since the session gives that turn
    /// whole; what came before stays.
    #[test]
    fn the_record_of_the_running_turn_is_left_to_the_session() {
        use super::before_the_running_turn;
        let named = |id: &str, role: TurnRole, blocks: Vec<ContentBlock>| MessageTurn { id: id.into(), ..turn(role, blocks) };
        let result = ContentBlock::ToolResult { tool_use_id: Some("c".into()), output_preview: Some("ok".into()), is_error: false, agent_stats: None, images: vec![] };
        let record = || {
            vec![
                named("u1", TurnRole::User, vec![text("第一问")]),
                named("a1", TurnRole::Assistant, vec![text("第一答")]),
                named("u2", TurnRole::User, vec![text("  第二问\n")]),
                named("a2", TurnRole::Assistant, vec![text("答到一半")]),
                // Only a tool's result: part of the answer, not something asked.
                named("u3", TurnRole::User, vec![result.clone()]),
            ]
        };
        let ids = |turns: Vec<MessageTurn>| turns.into_iter().map(|turn| turn.id).collect::<Vec<_>>();

        // The core marked where the running turn's prompt is stored: from there on is the session's.
        assert_eq!(ids(before_the_running_turn(record(), Some("u2"), Some("第二问"))), ["u1", "a1"]);
        // Not marked, but the last thing asked is the prompt the session holds.
        assert_eq!(ids(before_the_running_turn(record(), None, Some("第二问"))), ["u1", "a1"]);
        // The session holds a prompt the record has not got to yet: the record is all of the past.
        assert_eq!(ids(before_the_running_turn(record(), None, Some("第三问"))).len(), 5);
        // A turn that no prompt began: what was last asked stays, the half-written answer to it does not.
        assert_eq!(ids(before_the_running_turn(record(), None, None)), ["u1", "a1", "u2"]);
        // A mark that is not in the record is no mark.
        assert_eq!(ids(before_the_running_turn(record(), Some("gone"), Some("第二问"))), ["u1", "a1"]);
        // Nothing stored: nothing to leave out.
        assert!(before_the_running_turn(Vec::new(), Some("u1"), Some("x")).is_empty());
    }

    /// A conversation as a page: its Markdown read as Markdown, in a
    /// document with its own style, and whatever markup the conversation
    /// holds shown as text.
    #[test]
    fn an_exported_page_is_the_markdown_as_a_document_of_its_own() {
        use super::{html_of, Exported};
        use std::path::Path;
        let markdown = "# 标题 <b>\n\n## 用户\n\n看一下 `main.rs`，~~算了~~。\n\n<script>alert(1)</script>\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n";
        let page = html_of("标题 <b> & 别的", markdown);
        assert!(page.starts_with("<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">"));
        assert!(page.contains("<title>标题 &lt;b&gt; &amp; 别的</title>"), "the title is text: {page}");
        for part in ["<h2>用户</h2>", "<code>main.rs</code>", "<del>算了</del>", "<table>", "<td>1</td>", "<pre><code class=\"language-rust\">fn main() {}\n</code></pre>", "<style>"] {
            assert!(page.contains(part), "{part} is missing from {page}");
        }
        // What an agent wrote is shown, never run.
        assert!(!page.contains("<script>") && page.contains("&lt;script&gt;"), "{page}");
        assert!(page.trim_end().ends_with("</html>"));

        assert_eq!(Exported::of(Path::new("/x/会话.html")), Exported::Html);
        assert_eq!(Exported::of(Path::new("/x/会话.HTM")), Exported::Html);
        for other in ["/x/会话.md", "/x/会话", "/x/会话.txt", "/x/html"] {
            assert_eq!(Exported::of(Path::new(other)), Exported::Markdown, "{other}");
        }
    }

    /// A compaction read back from an agent's record: a line across the
    /// conversation with what the record kept, not a tool card, and it is
    /// in what is exported.
    #[test]
    fn a_compaction_in_the_record_is_a_line_with_what_it_kept() {
        use serde_json::json;
        let marked = |id: &str, meta: serde_json::Value, status: Option<&str>| ContentBlock::ToolUse {
            tool_use_id: Some(id.into()),
            tool_name: "Compact conversation".into(),
            input_preview: None,
            status: status.map(Into::into),
            meta: Some(meta),
        };
        let result = |id: &str, output: &str| ContentBlock::ToolResult { tool_use_id: Some(id.into()), output_preview: Some(output.into()), is_error: false, agent_stats: None, images: vec![] };
        let turns = [
            turn(TurnRole::User, vec![text("接着做")]),
            turn(
                TurnRole::Assistant,
                vec![
                    // With its summary: the record says the output is one.
                    marked("a", json!({ "contextCompaction": { "version": 1, "preTokens": 152_340, "postTokens": 31_200, "trigger": "auto" }, "codeg.compactionSummary": true }), Some("completed")),
                    // The older shape: what it wrote is not a summary.
                    marked("b", json!({ "contextCompaction": true, "tokensBefore": 9_000, "tokensAfter": 2_000 }), None),
                    text("好了。"),
                ],
            ),
            turn(TurnRole::User, vec![result("a", "Kept: the plan."), result("b", "{\"trigger\":\"auto\"}")]),
        ];
        let items = items_from_turns(&turns);
        let lines: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                Item::Compaction { read, summary, failed, done } => Some((read.shrank(), summary.as_ref().map(|kept| kept.to_string()), *failed, *done)),
                _ => None,
            })
            .collect();
        assert_eq!(lines, [(Some((152_340, 31_200)), Some("Kept: the plan.".to_string()), false, true), (Some((9_000, 2_000)), None, false, true)]);
        assert!(!items.iter().any(|item| matches!(item, Item::Tool { .. })), "neither is a tool card");

        let labels = super::ExportLabels {
            agent: "代理".into(),
            model: "模型".into(),
            tokens: "令牌统计".into(),
            counts: ["输入", "输出", "缓存读取", "缓存写入"].map(String::from),
            user: "用户".into(),
            assistant: "助手".into(),
            system: "系统".into(),
            result: "结果".into(),
            error: "错误".into(),
            compacted: "上下文已压缩".into(),
        };
        let exported = super::markdown_of("题", "Fake agent", &items, &labels);
        assert!(exported.contains("\n---\n\n> 上下文已压缩: 152,340 → 31,200\n\nKept: the plan.\n"), "{exported}");
        assert!(exported.contains("> 上下文已压缩: 9,000 → 2,000\n"));
    }

    #[test]
    fn what_a_reply_cost_is_added_up_and_shown_once_under_it() {
        use super::{Stats, short_count};
        use codeg_lib::models::message::TurnUsage;
        let ended = chrono::Utc::now();
        let costing = |blocks, model: Option<&str>, took, usage: [u64; 4]| MessageTurn {
            model: model.map(str::to_string),
            duration_ms: took,
            usage: Some(TurnUsage {
                input_tokens: usage[0],
                output_tokens: usage[1],
                cache_read_input_tokens: usage[2],
                cache_creation_input_tokens: usage[3],
            }),
            ..turn(TurnRole::Assistant, blocks)
        };
        let call = ContentBlock::ToolUse { tool_use_id: Some("c".into()), tool_name: "Bash".into(), input_preview: None, status: None, meta: None };
        let result = ContentBlock::ToolResult {
            tool_use_id: Some("c".into()),
            output_preview: Some("ok".into()),
            is_error: false,
            agent_stats: None,
            images: vec![],
        };
        let turns = [
            turn(TurnRole::User, vec![text("跑一下")]),
            costing(vec![text("我来跑。"), call], Some("opus"), Some(2000), [100, 20, 3000, 0]),
            // Only the tool's result: still the same reply.
            turn(TurnRole::User, vec![result]),
            MessageTurn { completed_at: Some(ended), ..costing(vec![text("跑完了。")], None, Some(1500), [150, 30, 0, 40]) },
            turn(TurnRole::User, vec![text("再来")]),
            // An agent that says nothing of what it cost: no line under it.
            costing(vec![text("好。")], None, None, [0; 4]),
        ];
        let items = items_from_turns(&turns);
        let kinds: Vec<&str> = items
            .iter()
            .map(|item| match item {
                Item::User { .. } => "user",
                Item::Assistant { .. } => "answer",
                Item::Tool { .. } => "tool",
                Item::Stats(_) => "stats",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["user", "answer", "tool", "answer", "stats", "user", "answer"]);
        assert_eq!(
            items[4],
            Item::Stats(Stats { model: Some("opus".into()), took_ms: Some(3500), tokens: Some([250, 50, 3000, 40]), ended: Some(ended) })
        );
        assert_eq!([0, 950, 1000, 1234, 34_500, 999_999, 1_200_000].map(short_count), ["0", "950", "1k", "1.2k", "35k", "1000k", "1.2M"]);
    }

    #[test]
    fn pictures_a_tool_gave_back_are_kept_with_its_call() {
        // One transparent pixel.
        const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        use codeg_lib::models::message::ImageData;
        let image = || ImageData { data: PIXEL.into(), mime_type: "image/png".into(), uri: None };
        let turns = [turn(
            TurnRole::Assistant,
            vec![
                ContentBlock::ToolUse { tool_use_id: Some("r".into()), tool_name: "Read".into(), input_preview: None, status: None, meta: None },
                ContentBlock::ToolResult {
                    tool_use_id: Some("r".into()),
                    output_preview: None,
                    is_error: false,
                    agent_stats: None,
                    // One that can be drawn, one of a kind that cannot.
                    images: vec![image(), ImageData { mime_type: "application/pdf".into(), ..image() }],
                },
                ContentBlock::ImageGeneration { revised_prompt: Some("一只猫".into()), image: Some(image()) },
                // Asked for, not made yet.
                ContentBlock::ImageGeneration { revised_prompt: None, image: None },
            ],
        )];
        let items = items_from_turns(&turns);
        let seen: Vec<(String, usize, bool, Option<String>)> = items
            .iter()
            .map(|item| match item {
                Item::Tool { name, images, done, output, .. } => (name.to_string(), images.len(), *done, output.as_ref().map(|output| output.to_string())),
                other => panic!("not a tool call: {other:?}"),
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("Read".to_string(), 1, true, None),
                ("Image generation".to_string(), 1, true, Some("一只猫".to_string())),
                ("Image generation".to_string(), 0, false, None),
            ]
        );
    }

    #[test]
    fn a_length_of_time_is_said_in_two_units_at_most() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        let said = [5, 65, 120, 3725, 7200].map(|seconds| super::how_long(&catalog, seconds));
        assert_eq!(said, ["5 秒", "1 分钟 5 秒", "2 分钟", "1 小时 2 分钟", "2 小时"]);
    }

    #[test]
    fn a_conversation_is_written_out_as_markdown() {
        use super::{markdown_of, ExportLabels, Stats};
        let labels = ExportLabels {
            agent: "代理".into(),
            model: "模型".into(),
            tokens: "令牌统计".into(),
            counts: ["输入", "输出", "缓存读取", "缓存写入"].map(String::from),
            user: "用户".into(),
            assistant: "助手".into(),
            system: "系统".into(),
            result: "结果".into(),
            error: "错误".into(),
            compacted: "上下文已压缩".into(),
        };
        let long: String = (0..60).map(|line| format!("line {line}\n")).collect();
        let items = vec![
            Item::User { text: "改一下问候\n".into(), images: vec![] },
            Item::Thinking { text: "想一想".into() },
            Item::Assistant { markdown: "好的。\n\n```rust\nfn main() {}\n```".into() },
            Item::Tool { name: "Bash".into(), input: Some(ToolInput::Command("cargo test\n--all".into())), output: Some(long.into()), failed: false, done: true, images: vec![] },
            Item::Tool { name: "Read".into(), input: Some(ToolInput::Read { path: "src/a.rs".into() }), output: Some("```\nno such file\n```".into()), failed: true, done: true, images: vec![] },
            Item::Tool { name: "Idle".into(), input: None, output: None, failed: false, done: true, images: vec![] },
            Item::Stats(Stats { model: Some("fast".into()), took_ms: Some(900), tokens: Some([10, 20, 30, 0]), ended: None }),
            Item::System { text: "重试中\n第二行".into() },
            Item::Stats(Stats { model: None, took_ms: None, tokens: Some([1, 2, 0, 4]), ended: None }),
        ];
        let document = markdown_of("问候", "Fake agent", &items, &labels);
        assert!(document.starts_with("# 问候\n\n- 代理: Fake agent\n- 模型: fast\n- 令牌统计: 输入 11 · 输出 22 · 缓存读取 30 · 缓存写入 4\n"), "{document}");
        assert!(document.contains("\n## 用户\n\n改一下问候\n"));
        assert!(document.contains("\n## 助手\n\n好的。\n\n```rust\nfn main() {}\n```\n"));
        assert!(!document.contains("想一想"), "what the agent thought to itself is left out");
        // A tool call: its name, what it was about in a line, and the first lines of what came back.
        assert!(document.contains("\n**Bash** `cargo test`\n\n结果:\n\n```\nline 0\n"));
        assert!(document.contains("line 39\n… (+20)\n```\n") && !document.contains("line 40"));
        // What came back has fences of its own: the one around it is longer.
        assert!(document.contains("\n**Read** `src/a.rs`\n\n错误:\n\n````\n```\nno such file\n```\n````\n"), "{document}");
        assert!(document.contains("\n**Idle**\n"));
        assert!(document.contains("\n> 系统: 重试中\n> 第二行\n"));
        // Nothing spent is not said.
        assert!(!markdown_of("t", "a", &[Item::User { text: "x".into(), images: vec![] }], &labels).contains("令牌统计"));
    }

    #[test]
    fn a_long_message_is_cut_and_a_short_one_is_not() {
        use super::cut_long_message;
        assert_eq!(cut_long_message("一行\n两行"), None);
        let many = (1..=30).map(|line| format!("第 {line} 行")).collect::<Vec<_>>().join("\n");
        let cut = cut_long_message(&many).expect("cut");
        assert_eq!(cut.lines().count(), 12);
        assert!(cut.ends_with("第 12 行…"), "{cut}");
        // One endless line is cut by its length.
        let endless = "长".repeat(4000);
        assert_eq!(cut_long_message(&endless).map(|cut| cut.chars().count()), Some(1501));
    }

    #[test]
    fn an_answer_on_screen_is_named_by_the_stored_turn_it_is_in() {
        let named = |id: &str, role: TurnRole, blocks: Vec<ContentBlock>| MessageTurn { id: id.into(), ..turn(role, blocks) };
        let turns = [
            named("turn-1", TurnRole::User, vec![text("好了吗")]),
            named("turn-2", TurnRole::Assistant, vec![text("好了。")]),
            // What the user typed is not an answer, whatever it reads.
            named("turn-3", TurnRole::User, vec![text("好了。")]),
            named("turn-4", TurnRole::Assistant, vec![ContentBlock::Thinking { text: "好了。".into() }, text("我再看看。"), text("好了。")]),
        ];
        assert_eq!(super::turn_of_answer(&turns, "好了。", 1).as_deref(), Some("turn-2"));
        assert_eq!(super::turn_of_answer(&turns, "好了。", 2).as_deref(), Some("turn-4"), "the second answer saying the same");
        assert_eq!(super::turn_of_answer(&turns, "我再看看。", 1).as_deref(), Some("turn-4"));
        assert_eq!(super::turn_of_answer(&turns, "好了。", 3), None);
        assert_eq!(super::turn_of_answer(&turns, "好了。", 0), None);
        assert_eq!(super::turn_of_answer(&turns, "没说过", 1), None);
    }

    #[test]
    fn a_tool_result_is_folded_into_the_call_it_answers() {
        let turns = [
            turn(TurnRole::User, vec![text("列出文件")]),
            turn(
                TurnRole::Assistant,
                vec![
                    ContentBlock::Thinking { text: "先看目录".into() },
                    text("我来看一下。"),
                    ContentBlock::ToolUse {
                        tool_use_id: Some("call-1".into()),
                        tool_name: "Bash".into(),
                        input_preview: Some(r#"{"command":"ls"}"#.into()),
                        status: None,
                        meta: None,
                    },
                ],
            ),
            // The result arrives in a later turn, as the agents record it.
            turn(
                TurnRole::User,
                vec![ContentBlock::ToolResult {
                    tool_use_id: Some("call-1".into()),
                    output_preview: Some("a.rs\nb.rs".into()),
                    is_error: false,
                    agent_stats: None,
                    images: vec![],
                }],
            ),
            turn(TurnRole::Assistant, vec![text("有两个文件。")]),
        ];
        let items = items_from_turns(&turns);
        assert_eq!(
            items,
            [
                Item::User { text: "列出文件".into(), images: vec![] },
                Item::Thinking { text: "先看目录".into() },
                Item::Assistant { markdown: "我来看一下。".into() },
                Item::Tool {
                    name: "Bash".into(),
                    input: Some(ToolInput::Command("ls".into())),
                    output: Some("a.rs\nb.rs".into()),
                    failed: false,
                    done: true,
                    images: vec![],
                },
                Item::Assistant { markdown: "有两个文件。".into() },
            ]
        );
    }

    #[test]
    fn a_failed_result_marks_the_call_and_the_whole_output_is_kept() {
        let long: String = (0..40).map(|n| format!("line {n}\n")).collect();
        let turns = [turn(
            TurnRole::Assistant,
            vec![
                ContentBlock::ToolUse {
                    tool_use_id: Some("c".into()),
                    tool_name: "Read".into(),
                    input_preview: Some(r#"{"file_path":"/w/long.txt"}"#.into()),
                    status: None,
                    meta: None,
                },
                ContentBlock::ToolResult {
                    tool_use_id: Some("c".into()),
                    output_preview: Some(long),
                    is_error: true,
                    agent_stats: None,
                    images: vec![],
                },
            ],
        )];
        let items = items_from_turns(&turns);
        let [Item::Tool { input, output: Some(output), failed, done, .. }] = items.as_slice() else {
            panic!("one tool item expected, got {items:?}");
        };
        assert_eq!(input, &Some(ToolInput::Read { path: "/w/long.txt".into() }));
        // Kept whole; the card cuts it to what it shows.
        assert_eq!(output.lines().count(), 40);
        assert!(*failed && *done);
        let shown = clip(output, 14);
        assert_eq!(shown.lines().count(), 15);
        assert!(shown.ends_with('…'));
    }
}
