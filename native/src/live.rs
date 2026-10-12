//! What an agent is doing right now, folded from the core's session snapshot
//! and event stream into transcript items.
//!
//! This is the native counterpart of the web UI's live-message reducer: pure
//! state in, state out, so it is tested without a window or an agent.

use std::collections::HashMap;

use codeg_lib::acp::types::{
    async_task_state_is_terminal, AsyncTaskRecord, ConnectionStatus, ToolCallImageInfo, DelegationResultSummary, PermissionOptionInfo, SessionConfigKindInfo, SessionConfigOptionInfo,
    SessionModeStateInfo,
};
use codeg_lib::models::AgentType;
use codeg_lib::acp::{
    AcpEvent, LiveContentBlock, LiveSessionSnapshot, ToolCallOutput, ToolCallState, ToolCallStatus, UserMessageBlock,
};
use codeg_lib::acp::feedback::FeedbackStatus;
use codeg_lib::acp::question::QuestionSpec;
use gpui_kit::SharedString;

use crate::conversation::Item;
use crate::compaction::Compaction;
use crate::tool::{self, ToolKind};

/// A tool call waiting for the user's decision.
#[derive(Clone, Debug)]
pub struct Permission {
    pub request_id: String,
    pub title: String,
    pub options: Vec<PermissionOptionInfo>,
}

/// Questions an agent put to the user through the companion's tool. The
/// tool call is held until they are answered or declined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: String,
    pub questions: Vec<QuestionSpec>,
}

/// Something the user said to the agent while it was working, for it to
/// pick up at its next look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub text: SharedString,
    /// The agent has looked and got it.
    pub read: bool,
}

/// A piece of work the agent handed to another agent through the
/// companion's `delegate_to_agent`: it runs in a session and a conversation
/// of its own, and its result comes back to the tool call it was started by.
#[derive(Clone, Debug, PartialEq)]
pub struct Delegation {
    /// The conversation the other agent works in.
    pub child: i32,
    pub agent: AgentType,
    /// The start of what it was asked to do.
    pub task: SharedString,
    /// `None` while it works.
    pub outcome: Option<DelegationOutcome>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DelegationOutcome {
    /// It finished; the start of what it said last, when it said anything.
    Done { seconds: f32, said: Option<SharedString> },
    /// It did not: the core's code for why (timed out, cancelled, …).
    Failed(SharedString),
}

/// One step of the plan an agent keeps while it works (its to-do list).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub text: SharedString,
    pub state: StepState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Waiting,
    Running,
    Done,
}

/// A command the agent offers, typed as `/name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub description: String,
    /// What it expects after its name, when it says.
    pub hint: Option<String>,
}

/// Something the session had to say that is neither an answer nor an
/// error that ends the turn: a retry under way, a setting the agent would
/// not take, a session that could not be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: SharedString,
    /// Something went wrong, as against something merely being said.
    pub grave: bool,
}

#[derive(Default)]
pub struct Live {
    pub status: Option<ConnectionStatus>,
    /// The turns of this session that are not in the stored history yet.
    pub items: Vec<Item>,
    pub permission: Option<Permission>,
    pub question: Option<Question>,
    /// What the user said during the turn that is running or was last run.
    pub notes: Vec<Note>,
    /// Whether this session's agent was given the tool to look for notes
    /// when it was launched: only then is there any point leaving one.
    pub takes_notes: bool,
    /// What was handed to other agents, by the id of the tool call that did it.
    delegations: HashMap<String, Delegation>,
    /// The agent's plan, as it last gave it. Empty when it keeps none.
    pub plan: Vec<Step>,
    /// The commands the agent offers.
    pub commands: Vec<Command>,
    /// How much of the model's context is in use: `(used, of)`, in tokens.
    pub usage: Option<(u64, u64)>,
    /// The last thing the session had to say on the side.
    pub notice: Option<Notice>,
    /// A prompt is in flight: between sending it and the turn completing.
    pub turn_active: bool,
    pub error: Option<String>,
    /// Set when the core links the session to a conversation row: for a new
    /// conversation this is how the view learns its id.
    pub conversation_id: Option<i32>,
    /// The agent's own id for this session: what a later connection passes
    /// to pick the session up again.
    pub session_id: Option<String>,
    /// What the agent lets the user choose for this session: its modes, and
    /// its other selectors (model, reasoning effort, …), each with the value
    /// in force. Both are the agent's to define and can change at any time.
    pub modes: Option<SessionModeStateInfo>,
    pub config_options: Vec<SessionConfigOptionInfo>,
    /// Whether the agent takes images in a prompt, once it has said.
    pub accepts_images: Option<bool>,
    /// Whether the agent can branch a session off this one.
    pub can_fork: bool,
    /// Work the agent left running behind its turns (a shell, a workflow,
    /// a monitor), by the agent's id for it. The ones that have ended stay,
    /// since a late word about one must not bring it back as running.
    tasks: std::collections::BTreeMap<String, AsyncTaskRecord>,
    tool_at: HashMap<String, usize>,
    /// The kind each tool call was first reported as: its input can arrive
    /// later, and is read for that kind.
    tool_kind: HashMap<String, ToolKind>,
    /// What has been said so far of each compaction that is under way, by
    /// the id of its tool call: a later word adds to an earlier.
    compaction_meta: HashMap<String, serde_json::Value>,
    /// Whether the last item is assistant text or thinking still being
    /// streamed into (so the next delta extends it instead of starting anew).
    streaming_text: bool,
    streaming_thought: bool,
    /// The lowest index of an item changed since [`Live::take_changed`].
    changed_from: Option<usize>,
}

impl Live {
    /// Start from where the session already is: attaching to a session that
    /// is mid-turn must show what has streamed so far.
    pub fn from_snapshot(snapshot: &LiveSessionSnapshot) -> Self {
        let mut live = Live { status: Some(snapshot.status.clone()), ..Default::default() };
        live.conversation_id = snapshot.conversation_id;
        live.session_id = snapshot.external_id.clone();
        live.modes = snapshot.modes.clone();
        if let (Some(modes), Some(current)) = (live.modes.as_mut(), &snapshot.current_mode) {
            modes.current_mode_id = current.clone();
        }
        live.config_options = snapshot.config_options.clone().unwrap_or_default();
        live.accepts_images = snapshot.prompt_capabilities.as_ref().map(|capabilities| capabilities.image);
        live.error = snapshot.last_error.as_ref().map(|error| error.message.clone());
        // The prompt of the turn that is running: its one-shot event is not
        // repeated for whoever attaches later.
        if let Some(pending) = &snapshot.pending_user_message {
            live.push_user(&pending.blocks);
        }
        if let Some(message) = &snapshot.live_message {
            for block in &message.content {
                match block {
                    LiveContentBlock::Text { text, parent_tool_use_id: None } => live.push_text(text),
                    LiveContentBlock::Thinking { text, parent_tool_use_id: None } => live.push_thought(text),
                    LiveContentBlock::ToolCallRef { tool_call_id } => {
                        if let Some(call) = snapshot.active_tool_calls.iter().find(|call| &call.id == tool_call_id) {
                            live.push_tool_state(call);
                        }
                    }
                    _ => {}
                }
            }
        }
        // A turn is running when its prompt is still held, when something of
        // its answer has come, or when the session says so: the last, alone,
        // is how a turn started by something that is no prompt shows.
        live.turn_active = snapshot.pending_user_message.is_some() || snapshot.live_message.is_some() || snapshot.status == ConnectionStatus::Prompting;
        live.permission = snapshot.pending_permission.as_ref().map(|pending| Permission {
            request_id: pending.request_id.clone(),
            title: permission_title(&pending.tool_call),
            options: pending.options.clone(),
        });
        live.question = snapshot
            .pending_question
            .as_ref()
            .map(|pending| Question { id: pending.question_id.clone(), questions: pending.questions.clone() });
        live.notes = snapshot
            .feedback
            .iter()
            .map(|item| Note { id: item.id.clone(), text: item.text.clone().into(), read: item.status == FeedbackStatus::Delivered })
            .collect();
        live.takes_notes = snapshot.feedback_tool_available;
        live.can_fork = snapshot.fork_supported;
        live.tasks = snapshot.async_tasks.iter().map(|task| (task.task_id.clone(), task.clone())).collect();
        live.commands = snapshot.available_commands.iter().map(Command::of).collect();
        live.usage = snapshot.usage.as_ref().map(|usage| (usage.used, usage.size));
        live
    }

    /// The lowest index of an item added or altered since the last call:
    /// what the list has to lay out again.
    pub fn take_changed(&mut self) -> Option<usize> {
        self.changed_from.take()
    }

    fn touch(&mut self, index: usize) {
        self.changed_from = Some(self.changed_from.map_or(index, |from| from.min(index)));
    }

    /// The item of a tool call looks different now, if it is on screen yet.
    fn touch_tool(&mut self, tool_call: &str) {
        if let Some(at) = self.tool_at.get(tool_call).copied() {
            self.touch(at);
        }
    }

    /// The work handed on by the tool call shown as item `at`, if that is
    /// what the tool call did.
    pub fn delegation_at(&self, at: usize) -> Option<&Delegation> {
        let (id, _) = self.tool_at.iter().find(|(_, item)| **item == at)?;
        self.delegations.get(id)
    }

    /// Everything handed on in this session, in no particular order.
    pub fn delegations(&self) -> Vec<&Delegation> {
        self.delegations.values().collect()
    }

    /// The work still running behind the turns, in the order of its ids.
    pub fn running_tasks(&self) -> Vec<&AsyncTaskRecord> {
        self.tasks.values().filter(|task| !async_task_state_is_terminal(&task.state)).collect()
    }

    /// Drop what this session streamed: the view shows the stored history
    /// in its place. What the session is (its selectors, its commands) stays.
    pub fn forget_items(&mut self) {
        self.items.clear();
        self.tool_at.clear();
        self.tool_kind.clear();
        self.compaction_meta.clear();
        self.delegations.clear();
        self.notes.clear();
        self.streaming_text = false;
        self.streaming_thought = false;
        self.touch(0);
    }

    /// Whether the last item is assistant text the agent may still add to.
    pub fn streaming_text(&self) -> bool {
        self.streaming_text
    }

    /// Whether the last item is thinking the agent is still doing.
    pub fn streaming_thought(&self) -> bool {
        self.streaming_thought && self.turn_active
    }

    /// Catch up after events were lost. What the session has streamed since
    /// the last prompt is rebuilt from `snapshot`; the turns before it, which
    /// no snapshot carries, are kept as they were.
    pub fn resync(&mut self, snapshot: &LiveSessionSnapshot) {
        let fresh = Live::from_snapshot(snapshot);
        self.status = fresh.status;
        self.permission = fresh.permission;
        self.question = fresh.question;
        self.notes = fresh.notes;
        self.takes_notes = fresh.takes_notes;
        self.can_fork = fresh.can_fork;
        self.tasks = fresh.tasks;
        self.commands = fresh.commands;
        self.usage = fresh.usage.or(self.usage);
        self.turn_active = fresh.turn_active;
        self.conversation_id = fresh.conversation_id.or(self.conversation_id);
        self.session_id = fresh.session_id.or(self.session_id.take());
        self.modes = fresh.modes;
        self.config_options = fresh.config_options;
        self.accepts_images = fresh.accepts_images.or(self.accepts_images);
        // No turn is running: what is on screen is all there will ever be.
        if snapshot.live_message.is_none() {
            return;
        }
        let keep = match (self.items.iter().rposition(|item| matches!(item, Item::User { .. })), fresh.items.first()) {
            // The snapshot brings the running turn's prompt itself.
            (Some(at), Some(Item::User { .. })) => at,
            (Some(at), _) => at + 1,
            (None, _) => 0,
        };
        self.items.truncate(keep);
        self.tool_at.retain(|_, at| *at < keep);
        self.tool_at.extend(fresh.tool_at.into_iter().map(|(id, at)| (id, at + keep)));
        self.tool_kind.extend(fresh.tool_kind);
        self.compaction_meta.extend(fresh.compaction_meta);
        self.items.extend(fresh.items);
        self.streaming_text = fresh.streaming_text;
        self.streaming_thought = fresh.streaming_thought;
        self.touch(keep);
    }

    /// Fold one event in. Returns whether anything the view shows changed.
    pub fn apply(&mut self, event: &AcpEvent) -> bool {
        match event {
            AcpEvent::UserMessage { blocks, .. } => {
                self.push_user(blocks);
                self.error = None;
                self.notice = None;
                // The notes were for the turn before this one.
                self.notes.clear();
            }
            AcpEvent::FeedbackSubmitted { item } => {
                if !self.notes.iter().any(|note| note.id == item.id) {
                    self.notes.push(Note {
                        id: item.id.clone(),
                        text: item.text.clone().into(),
                        read: item.status == FeedbackStatus::Delivered,
                    });
                }
            }
            AcpEvent::DelegationStarted { parent_tool_use_id, child_conversation_id, agent_type, task_preview, .. } => {
                self.delegations.insert(
                    parent_tool_use_id.clone(),
                    Delegation {
                        child: *child_conversation_id,
                        agent: *agent_type,
                        task: task_preview.clone().into(),
                        outcome: None,
                    },
                );
                self.touch_tool(parent_tool_use_id);
            }
            AcpEvent::DelegationCompleted { parent_tool_use_id, child_conversation_id, agent_type, result, .. } => {
                let outcome = match result {
                    DelegationResultSummary::Ok { duration_ms, text_preview } => DelegationOutcome::Done {
                        seconds: *duration_ms as f32 / 1000.0,
                        said: text_preview.clone().map(Into::into),
                    },
                    DelegationResultSummary::Err { error_code } => DelegationOutcome::Failed(error_code.clone().into()),
                };
                // The start may have been missed (attached mid-flight): the end says enough.
                let delegation = self.delegations.entry(parent_tool_use_id.clone()).or_insert_with(|| Delegation {
                    child: *child_conversation_id,
                    agent: *agent_type,
                    task: SharedString::default(),
                    outcome: None,
                });
                delegation.outcome = Some(outcome);
                self.touch_tool(parent_tool_use_id);
            }
            AcpEvent::PlanUpdate { entries } => {
                self.plan = entries
                    .iter()
                    .map(|entry| Step {
                        text: entry.content.clone().into(),
                        state: match entry.status.as_str() {
                            "completed" => StepState::Done,
                            "in_progress" => StepState::Running,
                            _ => StepState::Waiting,
                        },
                    })
                    .collect();
            }
            AcpEvent::AvailableCommands { commands } => self.commands = commands.iter().map(Command::of).collect(),
            AcpEvent::UsageUpdate { used, size } => self.usage = Some((*used, *size)),
            AcpEvent::TurnRetrying { message, attempt, max_retries, .. } => {
                let count = match (attempt, max_retries) {
                    (Some(attempt), Some(most)) => format!(" ({attempt}/{most})"),
                    (Some(attempt), None) => format!(" ({attempt})"),
                    _ => String::new(),
                };
                self.notice = Some(Notice { text: format!("{message}{count}").into(), grave: false });
            }
            AcpEvent::SessionNotice { notice } => {
                let text = match notice.description.as_deref().filter(|more| !more.is_empty()) {
                    Some(more) => format!("{}: {more}", notice.title),
                    None => notice.title.clone(),
                };
                self.notice = Some(Notice { text: text.into(), grave: notice.severity == "error" });
            }
            AcpEvent::SessionFailure { record } => {
                let text = match record.details.as_deref().filter(|more| !more.is_empty()) {
                    Some(more) => format!("{}: {more}", record.title),
                    None => record.title.clone(),
                };
                self.notice = Some(Notice { text: text.into(), grave: true });
            }
            AcpEvent::SessionLoadFailed { message, .. } => {
                self.notice = Some(Notice { text: message.clone().into(), grave: true });
            }
            // A setting was asked for and the agent took another.
            AcpEvent::ConfigOptionRejected { option_name, requested, actual, .. } => {
                self.notice = Some(Notice { text: format!("{option_name}: {requested} → {actual}").into(), grave: false });
            }
            AcpEvent::FeedbackConsumed { ids, .. } => {
                for note in self.notes.iter_mut().filter(|note| ids.contains(&note.id)) {
                    note.read = true;
                }
            }
            // Text of a sub-agent belongs inside its tool card; not shown yet.
            AcpEvent::ContentDelta { text, parent_tool_use_id: None } => self.push_text(text),
            AcpEvent::Thinking { text, parent_tool_use_id: None } => self.push_thought(text),
            AcpEvent::ToolCall { tool_call_id, title, kind, status, content, raw_input, raw_output, images, meta, .. } => {
                self.close_streams();
                let output = raw_output.clone().or_else(|| content.clone());
                // Not a tool, but the agent making room in the conversation:
                // a line across it.
                if let Some(read) = Compaction::read(meta.as_ref()) {
                    self.tool_at.insert(tool_call_id.clone(), self.items.len());
                    self.touch(self.items.len());
                    self.items.push(Item::Compaction {
                        failed: read.error.is_some() || status == "failed",
                        done: matches!(status.as_str(), "completed" | "failed"),
                        summary: output.filter(|kept| read.has_summary && !kept.trim().is_empty()).map(Into::into),
                        read,
                    });
                    self.compaction_meta.insert(tool_call_id.clone(), meta.clone().unwrap_or_default());
                    return true;
                }
                let tool_kind = tool::kind_of_live(kind, title);
                self.tool_kind.insert(tool_call_id.clone(), tool_kind);
                self.tool_at.insert(tool_call_id.clone(), self.items.len());
                self.touch(self.items.len());
                self.items.push(Item::Tool {
                    name: if title.is_empty() { kind.clone() } else { title.clone() }.into(),
                    input: raw_input.as_deref().map(|raw| tool::parse_input(tool_kind, raw)),
                    output: output.map(Into::into),
                    failed: status == "failed",
                    done: matches!(status.as_str(), "completed" | "failed"),
                    images: pictures(images.as_deref().unwrap_or_default()),
                });
            }
            AcpEvent::ToolCallUpdate {
                tool_call_id, title, status, content, raw_input, raw_output, raw_output_append, images, meta, ..
            } => {
                let Some(at) = self.tool_at.get(tool_call_id).copied() else { return false };
                self.touch(at);
                if let Some(Item::Compaction { read, summary, failed, done }) = self.items.get_mut(at) {
                    // What is said of it now is laid over what was said before:
                    // the counts, and whether its output is the summary, may
                    // only come with the end.
                    if meta.is_some() {
                        let known = crate::compaction::merged(self.compaction_meta.get(tool_call_id), meta.as_ref());
                        if let Some(again) = Compaction::read(known.as_ref()) {
                            *read = again;
                        }
                        self.compaction_meta.insert(tool_call_id.clone(), known.unwrap_or_default());
                    }
                    if let Some(text) = raw_output.as_ref().or(content.as_ref()).filter(|_| read.has_summary) {
                        *summary = Some(match (raw_output_append.unwrap_or(false), summary.as_ref()) {
                            (true, Some(so_far)) => format!("{so_far}{text}").into(),
                            _ => text.clone().into(),
                        });
                    }
                    if let Some(status) = status {
                        *done = matches!(status.as_str(), "completed" | "failed");
                        *failed = status == "failed";
                    }
                    *failed = *failed || read.error.is_some();
                    return true;
                }
                let Some(Item::Tool { name, input, output, failed, done, images: shown }) = self.items.get_mut(at) else {
                    return false;
                };
                // Said again, they take the place of what was there; not said, those stay.
                if let Some(images) = images {
                    *shown = pictures(images);
                }
                if let Some(title) = title.as_ref().filter(|title| !title.is_empty()) {
                    *name = title.clone().into();
                }
                if let Some(raw) = raw_input {
                    let kind = self.tool_kind.get(tool_call_id).copied().unwrap_or(ToolKind::Other);
                    *input = Some(tool::parse_input(kind, raw));
                }
                if let Some(text) = raw_output.as_ref().or(content.as_ref()) {
                    *output = Some(match (raw_output_append.unwrap_or(false), output.as_ref()) {
                        (true, Some(so_far)) => format!("{so_far}{text}").into(),
                        _ => text.clone().into(),
                    });
                }
                if let Some(status) = status {
                    *failed = status == "failed";
                    *done = matches!(status.as_str(), "completed" | "failed");
                }
            }
            AcpEvent::PermissionRequest { request_id, tool_call, options, .. } => {
                self.permission = Some(Permission {
                    request_id: request_id.clone(),
                    title: permission_title(tool_call),
                    options: options.clone(),
                });
            }
            AcpEvent::PermissionResolved { request_id } => {
                if self.permission.as_ref().is_some_and(|pending| &pending.request_id == request_id) {
                    self.permission = None;
                }
            }
            AcpEvent::QuestionRequest { question_id, questions } => {
                self.question = Some(Question { id: question_id.clone(), questions: questions.clone() });
            }
            // Answered here or elsewhere, or the tool call was given up.
            AcpEvent::QuestionResolved { question_id } => {
                if self.question.as_ref().is_some_and(|pending| &pending.id == question_id) {
                    self.question = None;
                }
            }
            AcpEvent::TurnComplete { .. } => {
                // The streams stay open: the core can announce the end of a
                // turn before the last of its text, and that text belongs to
                // the sentence already on screen.
                self.turn_active = false;
                self.permission = None;
                self.question = None;
            }
            AcpEvent::StatusChanged { status } => self.status = Some(status.clone()),
            AcpEvent::ConversationLinked { conversation_id, .. } => self.conversation_id = Some(*conversation_id),
            AcpEvent::SessionStarted { session_id } => {
                // What ran behind the session that was left is not heard of here again.
                if self.session_id.as_deref() != Some(session_id.as_str()) {
                    self.tasks.clear();
                }
                self.session_id = Some(session_id.clone());
            }
            // The core's own rule: only the word that announces a task makes one.
            AcpEvent::AsyncTask { delta } => match self.tasks.get_mut(&delta.task_id) {
                Some(task) => delta.apply_to(task),
                None if delta.spawned => {
                    self.tasks.insert(delta.task_id.clone(), delta.to_record());
                }
                None => return false,
            },
            AcpEvent::ForkSupported { supported } => self.can_fork = *supported,
            AcpEvent::SessionModes { modes } => self.modes = Some(modes.clone()),
            AcpEvent::ModeChanged { mode_id } => match self.modes.as_mut() {
                Some(modes) => modes.current_mode_id = mode_id.clone(),
                None => return false,
            },
            AcpEvent::SessionConfigOptions { config_options } => self.config_options = config_options.clone(),
            AcpEvent::PromptCapabilities { prompt_capabilities } => self.accepts_images = Some(prompt_capabilities.image),
            AcpEvent::Error { message, .. } => {
                self.close_streams();
                self.turn_active = false;
                self.error = Some(message.clone());
            }
            _ => return false,
        }
        true
    }

    fn push_user(&mut self, blocks: &[UserMessageBlock]) {
        let text: Vec<&str> = blocks
            .iter()
            .filter_map(|block| match block {
                UserMessageBlock::Text { text } => Some(text.as_str()),
                UserMessageBlock::Image { .. } => None,
            })
            .collect();
        let images = blocks
            .iter()
            .filter_map(|block| match block {
                UserMessageBlock::Image { data, mime_type } => crate::picture::from_base64(data, mime_type),
                UserMessageBlock::Text { .. } => None,
            })
            .collect();
        self.close_streams();
        self.touch(self.items.len());
        self.items.push(Item::User { text: text.join("\n").into(), images });
        self.turn_active = true;
    }

    fn close_streams(&mut self) {
        self.streaming_text = false;
        self.streaming_thought = false;
    }

    fn push_text(&mut self, text: &str) {
        self.streaming_thought = false;
        self.touch(self.items.len().saturating_sub(usize::from(self.streaming_text)));
        match self.items.last_mut() {
            Some(Item::Assistant { markdown }) if self.streaming_text => {
                *markdown = SharedString::from(format!("{markdown}{text}"));
            }
            _ => {
                self.items.push(Item::Assistant { markdown: text.to_string().into() });
                self.streaming_text = true;
            }
        }
    }

    fn push_thought(&mut self, text: &str) {
        self.streaming_text = false;
        self.touch(self.items.len().saturating_sub(usize::from(self.streaming_thought)));
        match self.items.last_mut() {
            Some(Item::Thinking { text: thought }) if self.streaming_thought => {
                *thought = SharedString::from(format!("{thought}{text}"));
            }
            _ => {
                self.items.push(Item::Thinking { text: text.to_string().into() });
                self.streaming_thought = true;
            }
        }
    }

    fn push_tool_state(&mut self, call: &ToolCallState) {
        self.close_streams();
        let output = call.output.as_ref().map(|output| match output {
            ToolCallOutput::Text { content } => content.clone(),
            ToolCallOutput::Error { message } => message.clone(),
            ToolCallOutput::Json { value } => value.to_string(),
        });
        // The core's kinds are the protocol's, under the same names.
        let protocol_kind = serde_json::to_value(&call.kind).ok().and_then(|kind| kind.as_str().map(str::to_string));
        let kind = tool::kind_of_live(protocol_kind.as_deref().unwrap_or_default(), &call.label);
        self.tool_kind.insert(call.id.clone(), kind);
        self.tool_at.insert(call.id.clone(), self.items.len());
        self.touch(self.items.len());
        self.items.push(Item::Tool {
            name: call.label.clone().into(),
            input: call.input.as_ref().map(|input| tool::parse_input(kind, &input.to_string())),
            output: output.map(Into::into),
            failed: matches!(call.status, ToolCallStatus::Failed),
            done: matches!(call.status, ToolCallStatus::Completed | ToolCallStatus::Failed),
            images: pictures(&call.images),
        });
    }
}

/// The pictures a tool call came with, those of them that can be drawn.
fn pictures(images: &[ToolCallImageInfo]) -> Vec<std::sync::Arc<gpui_kit::Image>> {
    images.iter().filter_map(|image| crate::picture::from_base64(&image.data, &image.mime_type)).collect()
}

/// The name of the value a selector is set to, for its button.
pub fn selected_name(option: &SessionConfigOptionInfo) -> String {
    match &option.kind {
        SessionConfigKindInfo::Select(select) => select
            .options
            .iter()
            .chain(select.groups.iter().flat_map(|group| &group.options))
            .find(|choice| choice.value == select.current_value)
            .map_or_else(|| select.current_value.clone(), |choice| choice.name.clone()),
        SessionConfigKindInfo::Boolean(flag) => if flag.current_value { "✓" } else { "✗" }.to_string(),
    }
}

impl Command {
    fn of(command: &codeg_lib::acp::types::AvailableCommandInfo) -> Command {
        Command { name: command.name.clone(), description: command.description.clone(), hint: command.input_hint.clone() }
    }
}

/// The commands `typed` may mean, of those an agent offers: those whose
/// name begins with it, then those that have it inside, each in the
/// agent's order. `typed` is what follows the `/`.
pub fn commands_matching<'a>(commands: &'a [Command], typed: &str, limit: usize) -> Vec<&'a Command> {
    let typed = typed.to_lowercase();
    let begins = commands.iter().filter(|command| command.name.to_lowercase().starts_with(&typed));
    let has = commands.iter().filter(|command| {
        let name = command.name.to_lowercase();
        !name.starts_with(&typed) && name.contains(&typed)
    });
    begins.chain(has).take(limit).collect()
}

/// What to call the tool in the permission prompt.
fn permission_title(tool_call: &serde_json::Value) -> String {
    ["title", "kind", "toolCallId"]
        .iter()
        .find_map(|key| tool_call.get(key).and_then(|value| value.as_str()))
        .filter(|title| !title.is_empty())
        .unwrap_or("tool")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{Live, Permission};
    use crate::conversation::Item;
    use crate::tool::ToolInput;
    use codeg_lib::acp::types::{ConnectionStatus, PermissionOptionInfo};
    use codeg_lib::acp::{AcpEvent, LiveSessionSnapshot, UserMessageBlock};

    fn delta(text: &str) -> AcpEvent {
        AcpEvent::ContentDelta { text: text.into(), parent_tool_use_id: None }
    }

    fn tool_call(id: &str, title: &str, input: &str) -> AcpEvent {
        AcpEvent::ToolCall {
            tool_call_id: id.into(),
            title: title.into(),
            kind: "execute".into(),
            status: "pending".into(),
            content: None,
            raw_input: Some(input.into()),
            raw_output: None,
            locations: None,
            meta: None,
            images: None,
        }
    }

    fn tool_update(id: &str, status: Option<&str>, output: Option<&str>, append: bool) -> AcpEvent {
        AcpEvent::ToolCallUpdate {
            tool_call_id: id.into(),
            title: None,
            status: status.map(Into::into),
            content: None,
            raw_input: None,
            raw_output: output.map(Into::into),
            raw_output_append: Some(append),
            locations: None,
            meta: None,
            images: None,
        }
    }

    /// An agent making room: the call starts with only its mark, the counts
    /// and the claim that its output is the summary come later, the summary
    /// arrives in pieces, and it is never a tool card.
    #[test]
    fn a_compaction_is_a_line_of_its_own_that_later_words_fill_in() {
        use serde_json::json;
        let started = AcpEvent::ToolCall {
            tool_call_id: "c1".into(),
            title: "Compact conversation".into(),
            kind: "think".into(),
            status: "in_progress".into(),
            content: None,
            raw_input: None,
            raw_output: None,
            locations: None,
            meta: Some(json!({ "contextCompaction": { "version": 1, "trigger": "automatic" } })),
            images: None,
        };
        let more = |status: Option<&str>, output: Option<&str>, append: bool, meta: Option<serde_json::Value>| AcpEvent::ToolCallUpdate {
            tool_call_id: "c1".into(),
            title: None,
            status: status.map(Into::into),
            content: None,
            raw_input: None,
            raw_output: output.map(Into::into),
            raw_output_append: Some(append),
            locations: None,
            meta,
            images: None,
        };
        let mut live = Live::default();
        assert!(live.apply(&started));
        let at = live.items.len() - 1;
        let Item::Compaction { read, summary, failed, done } = &live.items[at] else { panic!("not a compaction: a tool card") };
        assert_eq!((read.shrank(), summary.is_none(), *failed, *done), (None, true, false, false));

        // Output before anything says it is the summary is not taken for one.
        live.apply(&more(None, Some("{\"trigger\":\"auto\"}"), false, None));
        assert!(matches!(&live.items[at], Item::Compaction { summary: None, .. }));
        // Then the claim, and the summary in two pieces.
        live.apply(&more(None, Some("Kept: the plan"), false, Some(json!({ "codeg.compactionSummary": true }))));
        live.apply(&more(None, Some(" and the open questions."), true, None));
        // The end, with the counts.
        live.apply(&more(Some("completed"), None, false, Some(json!({ "contextCompaction": { "version": 1, "preTokens": 90_000, "postTokens": 12_000, "durationMs": 3_240 } }))));
        let Item::Compaction { read, summary, failed, done } = &live.items[at] else { panic!("no longer a compaction") };
        assert_eq!((read.shrank(), read.took().as_deref(), read.has_summary), (Some((90_000, 12_000)), Some("3.2s"), true));
        assert_eq!((summary.as_ref().map(|kept| kept.as_ref()), *failed, *done), (Some("Kept: the plan and the open questions."), false, true));

        // One that fails says so, by its status or by an error in its mark.
        let mut live = Live::default();
        live.apply(&started);
        live.apply(&more(Some("completed"), None, false, Some(json!({ "contextCompaction": { "version": 1, "error": "out of room" } }))));
        assert!(matches!(live.items.last(), Some(Item::Compaction { failed: true, done: true, .. })));
    }

    #[test]
    fn a_turn_streams_into_items_in_the_order_it_happened() {
        let mut live = Live::default();
        let events = [
            AcpEvent::StatusChanged { status: ConnectionStatus::Prompting },
            AcpEvent::UserMessage {
                message_id: "m1".into(),
                blocks: vec![UserMessageBlock::Text { text: "跑一下测试".into() }],
            },
            AcpEvent::Thinking { text: "先看".into(), parent_tool_use_id: None },
            AcpEvent::Thinking { text: "配置".into(), parent_tool_use_id: None },
            delta("好的，"),
            delta("我来跑。"),
            tool_call("c1", "cargo test", r#"{"command":"cargo test"}"#),
            tool_update("c1", Some("in_progress"), Some("running 3 tests\n"), true),
            tool_update("c1", None, Some("test result: ok\n"), true),
            tool_update("c1", Some("completed"), None, false),
            delta("全部通过。"),
        ];
        for event in &events {
            assert!(live.apply(event));
        }
        assert!(live.turn_active);
        assert_eq!(
            live.items,
            [
                Item::User { text: "跑一下测试".into(), images: vec![] },
                Item::Thinking { text: "先看配置".into() },
                // Deltas of one stretch of text are one item …
                Item::Assistant { markdown: "好的，我来跑。".into() },
                Item::Tool {
                    name: "cargo test".into(),
                    input: Some(ToolInput::Command("cargo test".into())),
                    // … and appended output accumulates.
                    output: Some("running 3 tests\ntest result: ok\n".into()),
                    failed: false,
                    done: true,
                    images: vec![],
                },
                // … but text after a tool call starts a new item.
                Item::Assistant { markdown: "全部通过。".into() },
            ]
        );

        live.apply(&AcpEvent::TurnComplete {
            session_id: "s".into(),
            stop_reason: "end_turn".into(),
            agent_type: "claude_code".into(),
        });
        assert!(!live.turn_active);
        // Text that arrives after the turn was announced over still belongs
        // to it …
        live.apply(&delta("共 3 个。"));
        assert_eq!(live.items.last(), Some(&Item::Assistant { markdown: "全部通过。共 3 个。".into() }));
        // … but the next turn's text does not glue onto it.
        live.apply(&AcpEvent::UserMessage { message_id: "m2".into(), blocks: vec![] });
        live.apply(&delta("下一轮"));
        assert_eq!(live.items.len(), 7);
    }

    #[test]
    fn what_changed_is_reported_from_the_lowest_item_touched() {
        let mut live = Live::default();
        live.apply(&AcpEvent::UserMessage { message_id: "m".into(), blocks: vec![] });
        live.apply(&tool_call("c1", "ls", "{}"));
        live.apply(&delta("一"));
        assert_eq!(live.take_changed(), Some(0));
        assert_eq!(live.take_changed(), None);

        // More of the same text: only the last item.
        live.apply(&delta("二"));
        assert_eq!(live.take_changed(), Some(2));
        // An update to an earlier tool call reaches back to it.
        live.apply(&delta("三"));
        live.apply(&tool_update("c1", Some("completed"), Some("a\n"), false));
        assert_eq!(live.take_changed(), Some(1));
        // A status change alters no item.
        live.apply(&AcpEvent::StatusChanged { status: ConnectionStatus::Connected });
        assert_eq!(live.take_changed(), None);
    }

    #[test]
    fn after_lost_events_the_running_turn_is_rebuilt_and_earlier_turns_are_kept() {
        let mut live = Live::default();
        for event in [
            AcpEvent::UserMessage { message_id: "m1".into(), blocks: vec![] },
            delta("第一轮的回答"),
            AcpEvent::UserMessage {
                message_id: "m2".into(),
                blocks: vec![UserMessageBlock::Text { text: "第二问".into() }],
            },
            delta("只收到一半"),
        ] {
            live.apply(&event);
        }
        live.take_changed();

        let snapshot: LiveSessionSnapshot = serde_json::from_value(serde_json::json!({
            "connection_id": "c",
            "conversation_id": 7,
            "folder_id": 1,
            "status": "prompting",
            "external_id": "s",
            "live_message": {
                "id": "a2",
                "role": "assistant",
                "started_at": "2026-10-07T00:00:00Z",
                "content": [
                    { "kind": "text", "text": "只收到一半，现在完整了" },
                    { "kind": "tool_call_ref", "tool_call_id": "c9" },
                ],
            },
            "active_tool_calls": [{
                "id": "c9", "kind": "execute", "label": "ls", "status": "in_progress",
                "input": { "command": "ls" }, "output": null, "content": null, "locations": null, "meta": null,
            }],
            "pending_permission": null,
            "pending_user_message": { "message_id": "m2", "blocks": [{ "type": "text", "text": "第二问" }] },
            "modes": null, "current_mode": null, "config_options": null, "prompt_capabilities": null,
            "usage": null, "fork_supported": false, "available_commands": [], "selectors_ready": true,
            "event_seq": 40,
        }))
        .expect("a snapshot");
        live.resync(&snapshot);

        assert_eq!(live.items.len(), 5);
        assert_eq!(live.items[1], Item::Assistant { markdown: "第一轮的回答".into() });
        assert_eq!(live.items[2], Item::User { text: "第二问".into(), images: vec![] });
        assert_eq!(live.items[3], Item::Assistant { markdown: "只收到一半，现在完整了".into() });
        assert!(live.turn_active);
        assert_eq!((live.conversation_id, live.take_changed()), (Some(7), Some(2)));
        // The rebuilt tool call is still found by the updates that follow.
        assert!(live.apply(&tool_update("c9", Some("completed"), Some("a.rs"), false)));
        assert!(matches!(&live.items[4], Item::Tool { done: true, output: Some(output), .. } if output == "a.rs"));
    }

    #[test]
    fn a_permission_request_waits_until_it_is_resolved() {
        let mut live = Live::default();
        let option = |id: &str, name: &str| PermissionOptionInfo {
            option_id: id.into(),
            name: name.into(),
            kind: "allow_once".into(),
            meta: None,
        };
        live.apply(&tool_call("c1", "Write a.txt", "{}"));
        live.apply(&AcpEvent::PermissionRequest {
            request_id: "r1".into(),
            tool_call: serde_json::json!({ "toolCallId": "c1", "title": "Write a.txt" }),
            options: vec![option("allow", "Allow"), option("reject", "Reject")],
            queued: 0,
        });
        let Some(Permission { request_id, title, options }) = live.permission.clone() else {
            panic!("a permission should be pending");
        };
        assert_eq!((request_id.as_str(), title.as_str(), options.len()), ("r1", "Write a.txt", 2));

        // Someone else's resolution does not clear ours.
        live.apply(&AcpEvent::PermissionResolved { request_id: "other".into() });
        assert!(live.permission.is_some());
        live.apply(&AcpEvent::PermissionResolved { request_id: "r1".into() });
        assert!(live.permission.is_none());
    }

    #[test]
    fn the_plan_the_commands_the_context_and_what_is_said_on_the_side_are_kept() {
        use super::{commands_matching, StepState};
        use codeg_lib::acp::types::{AvailableCommandInfo, PlanEntryInfo};
        let mut live = Live::default();
        let step = |content: &str, status: &str| PlanEntryInfo { content: content.into(), priority: "medium".into(), status: status.into() };
        assert!(live.apply(&AcpEvent::PlanUpdate {
            entries: vec![step("读代码", "completed"), step("改代码", "in_progress"), step("跑测试", "pending"), step("别的", "某种新状态")],
        }));
        assert_eq!(
            live.plan.iter().map(|step| (step.text.as_ref(), step.state)).collect::<Vec<_>>(),
            [("读代码", StepState::Done), ("改代码", StepState::Running), ("跑测试", StepState::Waiting), ("别的", StepState::Waiting)]
        );
        // The plan is replaced whole each time the agent gives it.
        live.apply(&AcpEvent::PlanUpdate { entries: vec![step("只剩一步", "pending")] });
        assert_eq!(live.plan.len(), 1);

        let command = |name: &str, description: &str| AvailableCommandInfo { name: name.into(), description: description.into(), input_hint: None };
        live.apply(&AcpEvent::AvailableCommands {
            commands: vec![command("compact", "压缩"), command("review", "审查"), command("pr-comments", "评论"), command("recap", "回顾")],
        });
        let names = |typed: &str| commands_matching(&live.commands, typed, 10).into_iter().map(|command| command.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names(""), ["compact", "review", "pr-comments", "recap"], "nothing typed: all, in the agent's order");
        assert_eq!(names("RE"), ["review", "recap"], "those that begin with it");
        assert_eq!(names("c"), ["compact", "pr-comments", "recap"], "then those that have it inside");
        assert!(names("zzz").is_empty());

        live.apply(&AcpEvent::UsageUpdate { used: 50_000, size: 200_000 });
        assert_eq!(live.usage, Some((50_000, 200_000)));

        // A retry under way is said, with which attempt it is; the next prompt clears it.
        live.apply(&AcpEvent::TurnRetrying {
            message: "API overloaded".into(),
            error_status: Some(529),
            attempt: Some(2),
            max_retries: Some(10),
            retry_delay_ms: Some(2000),
        });
        assert_eq!(live.notice.as_ref().map(|notice| (notice.text.as_ref(), notice.grave)), Some(("API overloaded (2/10)", false)));
        live.apply(&AcpEvent::ConfigOptionRejected {
            config_id: "model".into(),
            option_name: "Model".into(),
            requested: "Opus".into(),
            actual: "Sonnet".into(),
            requested_value: "opus".into(),
            actual_value: "sonnet".into(),
        });
        assert_eq!(live.notice.as_ref().map(|notice| notice.text.as_ref()), Some("Model: Opus → Sonnet"));
        live.apply(&AcpEvent::SessionLoadFailed { session_id: "s".into(), message: "session file is gone".into(), code: "not_found".into() });
        assert_eq!(live.notice.as_ref().map(|notice| (notice.text.as_ref(), notice.grave)), Some(("session file is gone", true)));
        live.apply(&AcpEvent::UserMessage { message_id: "m".into(), blocks: vec![] });
        assert_eq!(live.notice, None);
        assert_eq!(live.plan.len(), 1, "the plan stays until the agent changes it");
    }

    #[test]
    fn an_error_ends_the_turn_and_is_kept_for_display() {
        let mut live = Live::default();
        live.apply(&AcpEvent::UserMessage { message_id: "m".into(), blocks: vec![] });
        live.apply(&AcpEvent::Error {
            message: "agent exited".into(),
            agent_type: "claude_code".into(),
            code: None,
            details: None,
            terminal: true,
        });
        assert!(!live.turn_active);
        assert_eq!(live.error.as_deref(), Some("agent exited"));
        // Whether the session can be branched is something the view shows.
        assert!(live.apply(&AcpEvent::ForkSupported { supported: true }) && live.can_fork);
    }

    #[test]
    fn work_behind_the_turns_is_listed_while_it_runs_and_only_once_announced() {
        use codeg_lib::acp::types::AsyncTaskDelta;
        let word = |id: &str, spawned: bool, state: Option<&str>| AcpEvent::AsyncTask {
            delta: AsyncTaskDelta {
                task_id: id.into(),
                spawned,
                name: spawned.then(|| format!("task {id}")),
                task_type: spawned.then(|| "shell".to_string()),
                description: None,
                show_in_transcript: None,
                can_stop: spawned.then_some(true),
                state: state.map(str::to_string),
                summary: None,
                last_tool_name: None,
                usage: None,
                output_file_path: None,
                tool_call_id: None,
                phase: None,
                current_agent: None,
            },
        };
        let mut live = Live::default();
        let names = |live: &Live| live.running_tasks().iter().map(|task| (task.name.clone(), task.state.clone())).collect::<Vec<_>>();
        // Progress of something never announced makes nothing, and changes nothing.
        assert!(!live.apply(&word("ghost", false, Some("running"))));
        assert!(live.apply(&word("a", true, None)) && live.apply(&word("b", true, None)));
        assert!(live.apply(&word("b", false, Some("paused"))));
        assert_eq!(names(&live), [("task a".to_string(), "running".to_string()), ("task b".to_string(), "paused".to_string())]);
        // Ended: off the list, and a late word about it does not bring it back.
        live.apply(&word("a", false, Some("completed")));
        live.apply(&word("a", false, None));
        assert_eq!(names(&live), [("task b".to_string(), "paused".to_string())]);
        // The same session said again keeps them; another session has none of them.
        live.apply(&AcpEvent::SessionStarted { session_id: "s1".into() });
        live.apply(&word("c", true, None));
        live.apply(&AcpEvent::SessionStarted { session_id: "s1".into() });
        assert_eq!(live.running_tasks().len(), 1, "the first session id clears what came before it had one");
        live.apply(&AcpEvent::SessionStarted { session_id: "s2".into() });
        assert!(live.running_tasks().is_empty());
    }
}
