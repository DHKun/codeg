//! Chat channels, on the settings page: the bots through which the
//! application is spoken to from a chat, on Telegram, Feishu or WeChat.
//!
//! A channel that is connected is told of what the agents do (a turn that
//! ended, an error, a permission or a question that waits), sends the
//! day's report where one is asked for, and takes commands: whoever writes
//! to the bot can list sessions, start one on a task, and answer what an
//! agent asks. All of that is the core's, running behind the window; this
//! is where the channels are made, switched and connected, and where what
//! they are told and how they are spoken to is set.
//!
//! A channel's token is typed into a masked box and handed to the core,
//! which keeps it where it keeps tokens (the desktop's keyring in the
//! build that is installed). It never comes back: what is listed says only
//! whether there is one. WeChat has no token to type: it is signed in to
//! by a code that is scanned, and the core keeps what comes of that.
//!
//! The same events can be posted to addresses of the user's own (webhooks),
//! whether or not any channel is connected.

use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// The chat services a channel can be on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Telegram,
    Lark,
    Weixin,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Telegram, Kind::Lark, Kind::Weixin];

    /// What the core calls it.
    pub fn wire(self) -> &'static str {
        match self {
            Kind::Telegram => "telegram",
            Kind::Lark => "lark",
            Kind::Weixin => "weixin",
        }
    }

    pub fn parse(wire: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.wire() == wire)
    }
}

/// Where WeChat's bots are spoken to until a sign-in names another address.
pub const WEIXIN_ADDRESS: &str = "https://ilinkai.weixin.qq.com";

/// Where a channel speaks: what the core stores as its config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// A Telegram chat, and whether each of its forum topics is a conversation of its own.
    Telegram { chat: String, topics: bool },
    /// A Feishu chat, spoken in as the app of this id.
    Lark { app: String, chat: String },
    /// WeChat, at the address its sign-in named.
    Weixin { address: String },
}

impl Place {
    pub fn kind(&self) -> Kind {
        match self {
            Place::Telegram { .. } => Kind::Telegram,
            Place::Lark { .. } => Kind::Lark,
            Place::Weixin { .. } => Kind::Weixin,
        }
    }

    /// As the core stores it.
    pub fn stored(&self) -> String {
        match self {
            Place::Telegram { chat, topics } => serde_json::json!({ "chat_id": chat, "topic_mode": topics }),
            Place::Lark { app, chat } => serde_json::json!({ "app_id": app, "chat_id": chat }),
            Place::Weixin { address } => serde_json::json!({ "base_url": address }),
        }
        .to_string()
    }

    /// From what the core stores. What is missing there is empty here.
    pub fn read(kind: Kind, stored: &str) -> Place {
        let stored: serde_json::Value = serde_json::from_str(stored).unwrap_or_default();
        let text = |key: &str| stored.get(key).and_then(|value| value.as_str()).unwrap_or_default().to_string();
        match kind {
            Kind::Telegram => Place::Telegram { chat: text("chat_id"), topics: stored.get("topic_mode").and_then(|value| value.as_bool()).unwrap_or(false) },
            Kind::Lark => Place::Lark { app: text("app_id"), chat: text("chat_id") },
            Kind::Weixin => Place::Weixin { address: text("base_url") },
        }
    }

    /// The chat it speaks in, or for WeChat the address it speaks to.
    pub fn line(&self) -> &str {
        match self {
            Place::Telegram { chat, .. } | Place::Lark { chat, .. } => chat,
            Place::Weixin { address } => address,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Connected,
    Connecting,
    Disconnected,
    Error,
}

impl Status {
    /// From the core's word for it. A channel it does not hold is not connected.
    pub fn parse(wire: &str) -> Status {
        match wire {
            "connected" => Status::Connected,
            "connecting" => Status::Connecting,
            "error" => Status::Error,
            _ => Status::Disconnected,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Status::Connected => "connected",
            Status::Connecting => "connecting",
            Status::Disconnected => "disconnected",
            Status::Error => "error",
        }
    }
}

/// A channel as it is listed. Its token is not here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub id: i32,
    pub name: String,
    pub place: Place,
    /// Connected when the application starts, and may be connected by hand.
    pub enabled: bool,
    /// When the day's report is sent, where one is.
    pub daily: Option<String>,
    pub status: Status,
    pub has_token: bool,
}

/// What is typed of a channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub place: Place,
    pub daily: Option<String>,
}

/// A line of what went through a channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logged {
    pub inbound: bool,
    /// The core's word for what it was: a command, the answer to one, an event, the day's report.
    pub kind: String,
    pub text: String,
    pub status: String,
    pub error: Option<String>,
    pub at: String,
}

/// An address the events are posted to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Webhook {
    pub address: String,
    pub on: bool,
}

/// What holds for all the channels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// What a command begins with.
    pub prefix: String,
    /// The language the channels are written to in.
    pub language: String,
    /// The events that are told of, by their ids (see [`EVENTS`]).
    pub events: Vec<String>,
    pub webhooks: Vec<Webhook>,
}

/// The commands a channel takes, and the catalog's name for what each does.
pub const COMMANDS: [(&str, &str); 12] = [
    ("folder [n|path]", "folderDesc"),
    ("agent [n|name]", "agentDesc"),
    ("task <description>", "taskDesc"),
    ("sessions", "sessionsDesc"),
    ("resume [id]", "resumeDesc"),
    ("cancel", "cancelDesc"),
    ("approve [always]", "approveDesc"),
    ("deny", "denyDesc"),
    ("search <keyword>", "searchDesc"),
    ("today", "todayDesc"),
    ("status", "statusDesc"),
    ("help", "helpDesc"),
];

/// The languages the core can write to a channel in.
pub const LANGUAGES: [&str; 10] = ["en", "zh-cn", "zh-tw", "ja", "ko", "es", "de", "fr", "pt", "ar"];

/// The events a channel can be told of: the core's id, and the catalog's name for it.
pub const EVENTS: [(&str, &str); 5] = [
    ("user_prompt_sent", "userPromptSent"),
    ("turn_complete", "turnComplete"),
    ("error", "error"),
    ("permission_request", "permissionRequest"),
    ("question_request", "questionRequest"),
];

/// The events that carry what the user wrote out of the machine. They are
/// told of only once switched on by hand: with nothing stored, they are off.
const OPT_IN: [&str; 1] = ["user_prompt_sent"];

/// What is posted to a webhook for each of [`EVENTS`], as the core sends
/// it. Not translated: these are the names a receiver reads.
const EXAMPLES: [&str; 5] = [
    r#"{
  "event": "user_prompt_sent",
  "level": "info",
  "title": "User Message",
  "body": "Please refactor the auth module",
  "fields": [],
  "connection_id": "conn-abc",
  "source": "codeg"
}"#,
    r#"{
  "event": "turn_complete",
  "level": "info",
  "title": "Turn Complete",
  "body": "Claude Code finished its turn.",
  "fields": [{ "label": "Stop Reason", "value": "End Turn" }],
  "connection_id": "conn-abc",
  "source": "codeg"
}"#,
    r#"{
  "event": "error",
  "level": "error",
  "title": "Agent Error",
  "body": "Claude Code encountered an error.",
  "fields": [{ "label": "Error", "value": "connection reset" }],
  "connection_id": "conn-abc",
  "source": "codeg"
}"#,
    r#"{
  "event": "permission_request",
  "level": "warning",
  "title": "Permission Request",
  "body": "An agent is waiting for approval.",
  "fields": [{ "label": "Operation", "value": "Bash: npm test" }],
  "connection_id": "conn-abc",
  "source": "codeg"
}"#,
    r#"{
  "event": "question_request",
  "level": "warning",
  "title": "Agent Question",
  "body": "An agent is asking a question. Answer it in Codeg.",
  "fields": [{ "label": "Approach", "value": "Which approach should we take?\n• MVP first\n• Risk first" }],
  "connection_id": "conn-abc",
  "source": "codeg"
}"#,
];

/// The events that are told of, from what is stored. Nothing stored is all
/// of them but those that are only told of when asked for.
pub fn events_on(stored: Option<&[String]>) -> Vec<String> {
    match stored {
        Some(on) => on.to_vec(),
        None => EVENTS.iter().map(|(id, _)| *id).filter(|id| !OPT_IN.contains(id)).map(str::to_string).collect(),
    }
}

/// What is stored for these events being told of: nothing when they are
/// exactly the ones told of unasked, and the list of them otherwise. (A
/// list is what keeps one that was asked for switched on.)
pub fn events_stored(on: &[String]) -> Option<Vec<String>> {
    let usual = events_on(None);
    let as_usual = on.len() == usual.len() && usual.iter().all(|id| on.contains(id));
    (!as_usual).then(|| on.to_vec())
}

/// Whether a command may begin with this: one to three bytes, none of them a letter or a digit.
pub fn prefix_ok(prefix: &str) -> bool {
    let prefix = prefix.trim();
    !prefix.is_empty() && prefix.len() <= 3 && !prefix.chars().any(char::is_alphanumeric)
}

/// Whether this is a time of day as the core compares it: `HH:MM`.
pub fn time_ok(time: &str) -> bool {
    let two = |part: &str, below: u32| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()) && part.parse::<u32>().is_ok_and(|number| number < below);
    time.split_once(':').is_some_and(|(hours, minutes)| two(hours, 24) && two(minutes, 60))
}

/// Whether this can be posted to: an http(s) address with something after the scheme.
pub fn is_web_address(address: &str) -> bool {
    let address = address.trim();
    ["http://", "https://"].iter().any(|scheme| address.strip_prefix(scheme).is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/') && !rest.contains(char::is_whitespace)))
}

/// The picture of a code to be scanned, from what the core hands over: a
/// `data:` address, or the bare base64 of a PNG.
pub fn picture_of(content: &str) -> Option<Arc<Image>> {
    match content.strip_prefix("data:").and_then(|rest| rest.split_once(";base64,")) {
        Some((mime, data)) => crate::picture::from_base64(data, mime),
        None => crate::picture::from_base64(content, "image/png"),
    }
}

/// The parts of this page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Channels,
    Commands,
    Events,
    Other,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Channels, Tab::Commands, Tab::Events, Tab::Other];

    pub fn key(self) -> &'static str {
        match self {
            Tab::Channels => "channels",
            Tab::Commands => "commands",
            Tab::Events => "events",
            Tab::Other => "other",
        }
    }

    pub fn parse(key: &str) -> Option<Tab> {
        Tab::ALL.into_iter().find(|tab| tab.key() == key)
    }
}

/// What the form is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A new channel, on this service.
    New(Kind),
    /// The stored channel of this id.
    Edit(i32),
}

/// A WeChat sign-in by a code that is scanned, as far as it has come.
#[derive(Clone)]
pub enum Scan {
    /// The code has been asked for.
    Asking,
    /// The code is shown and waits to be scanned. `shaky`: several askings
    /// in a row of whether it was scanned went unanswered.
    Waiting { picture: Option<Arc<Image>>, shaky: bool },
    /// The code ran out, or none came (with why).
    Over(Option<SharedString>),
}

/// How often it is asked whether the code was scanned.
const SCAN_EVERY: Duration = Duration::from_secs(2);
/// A code is good for five minutes: this many askings.
const SCAN_ASKINGS: usize = 150;
/// After this many askings unanswered in a row, the page says the line is shaky.
const SCAN_SHAKY_AFTER: usize = 3;
/// How many lines of a channel's log are read.
const LOG_LINES: u64 = 30;

pub struct ChannelsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The window the boxes are in: what is read later is put into them through it.
    window: AnyWindowHandle,
    tab: Tab,
    channels: Vec<Channel>,
    loaded: bool,
    failure: Option<SharedString>,
    form: Option<Form>,
    name: Entity<InputState>,
    token: Entity<InputState>,
    chat: Entity<InputState>,
    app: Entity<InputState>,
    time: Entity<InputState>,
    /// The form's Telegram channel takes each forum topic as a conversation.
    topics: bool,
    /// The form's channel is sent the day's report.
    daily: bool,
    /// The channel that asks whether it is really to be removed.
    removing: Option<i32>,
    /// Something is being done with a channel; nothing else is begun meanwhile.
    busy: bool,
    said: Option<(SharedString, bool)>,
    /// Each reading of the list, so that an older one that ends later does
    /// not write over a newer.
    loads: usize,
    /// The channel whose log is open, with its lines.
    log: Option<(i32, Vec<Logged>)>,
    /// The WeChat channel that is being signed in to.
    scanning: Option<(i32, Scan)>,
    /// Each sign-in begun, so that one given up stops asking.
    scans: usize,
    /// What holds for all the channels, once read. While it is not, none
    /// of it is offered to be changed: a change made from what is not
    /// known would write over what is stored.
    settings: Option<Settings>,
    settings_failure: Option<SharedString>,
    /// One of the settings is being stored.
    saving: bool,
    prefix: Entity<InputState>,
    hook: Entity<InputState>,
    /// The form for a webhook: a new one (`None`), or the one at this place.
    hook_form: Option<Option<usize>>,
    /// The webhook that asks whether it is really to be removed.
    hook_removing: Option<usize>,
    /// The event whose posted form is shown.
    example: usize,
}

impl ChannelsView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = |key: &str| catalog.t(&format!("ChatChannelSettings.{key}"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t("channelNamePlaceholder")));
        let token = cx.new(|cx| InputState::new(window, cx).masked(true));
        let chat = cx.new(|cx| InputState::new(window, cx));
        let app = cx.new(|cx| InputState::new(window, cx).placeholder("cli_xxxxx"));
        let time = cx.new(|cx| InputState::new(window, cx).placeholder("18:00"));
        let prefix = cx.new(|cx| InputState::new(window, cx));
        let hook = cx.new(|cx| InputState::new(window, cx).placeholder(t("events.webhookUrlPlaceholder")));
        Self {
            core,
            catalog,
            window: window.window_handle(),
            tab: Tab::Channels,
            channels: Vec::new(),
            loaded: false,
            failure: None,
            form: None,
            name,
            token,
            chat,
            app,
            time,
            topics: false,
            daily: false,
            removing: None,
            busy: false,
            said: None,
            loads: 0,
            log: None,
            scanning: None,
            scans: 0,
            settings: None,
            settings_failure: None,
            saving: false,
            prefix,
            hook,
            hook_form: None,
            hook_removing: None,
            example: 1,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    fn t(&self, key: &str) -> SharedString {
        self.catalog.t(&format!("ChatChannelSettings.{key}")).into()
    }

    fn own(&self, key: &str) -> SharedString {
        self.catalog.t(&format!("Native.channels.{key}")).into()
    }

    pub fn is_settled(&self) -> bool {
        self.loaded && !self.busy && !self.saving && (self.settings.is_some() || self.settings_failure.is_some())
    }

    pub fn failure(&self) -> Option<String> {
        self.failure.as_ref().map(|why| why.to_string())
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn form(&self) -> Option<Form> {
        self.form
    }

    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    pub fn asks_to_remove(&self) -> Option<i32> {
        self.removing
    }

    pub fn log(&self) -> Option<(i32, &[Logged])> {
        self.log.as_ref().map(|(id, lines)| (*id, lines.as_slice()))
    }

    /// The WeChat channel that is being signed in to, and how far that has come.
    pub fn scanning(&self) -> Option<(i32, &Scan)> {
        self.scanning.as_ref().map(|(id, scan)| (*id, scan))
    }

    pub fn settings(&self) -> Option<&Settings> {
        self.settings.as_ref()
    }

    pub fn hook_form(&self) -> Option<Option<usize>> {
        self.hook_form
    }

    pub fn asks_to_remove_hook(&self) -> Option<usize> {
        self.hook_removing
    }

    /// This part of the page has come up: read the channels, and what holds for all of them.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
        self.reload_settings(cx);
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.said = None;
        cx.notify();
    }

    /// Read the channels again, with how each is connected.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.loads += 1;
        let load = self.loads;
        self.failure = None;
        let core = self.core.clone();
        let read = self.core.spawn(async move { core.channels().await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.loads != load {
                    return;
                }
                this.loaded = true;
                match read {
                    Ok(channels) => {
                        tracing::info!("[native] chat channels={} connected={}", channels.len(), channels.iter().filter(|channel| channel.status == Status::Connected).count());
                        this.channels = channels;
                    }
                    Err(error) => {
                        this.channels.clear();
                        this.failure = Some(format!("{} {error}", this.t("loadFailed")).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Read again what holds for all the channels.
    pub fn reload_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_failure = None;
        let core = self.core.clone();
        let read = self.core.spawn(async move { core.channel_settings().await });
        let (window, prefix) = (self.window, self.prefix.clone());
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            // What is stored goes into the box.
            if let Ok(settings) = &read {
                let stored = settings.prefix.clone();
                let _ = window.update(cx, |_, window, cx| prefix.update(cx, |state, cx| state.set_value(stored, window, cx)));
            }
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(settings) => this.settings = Some(settings),
                    Err(error) => {
                        this.settings = None;
                        this.settings_failure = Some(format!("{} {error}", this.t("events.loadFailed")).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn channel(&self, id: i32) -> Option<&Channel> {
        self.channels.iter().find(|channel| channel.id == id)
    }

    // ---- the form ---------------------------------------------------------------

    fn fill(&mut self, name: &str, place: &Place, daily: Option<&str>, keeps_token: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut set = |input: &Entity<InputState>, value: &str| input.update(cx, |state, cx| state.set_value(value.to_string(), window, cx));
        let (chat, app, topics) = match place {
            Place::Telegram { chat, topics } => (chat.as_str(), "", *topics),
            Place::Lark { app, chat } => (chat.as_str(), app.as_str(), false),
            Place::Weixin { .. } => ("", "", false),
        };
        set(&self.name, name);
        set(&self.token, "");
        set(&self.chat, chat);
        set(&self.app, app);
        set(&self.time, daily.unwrap_or("18:00"));
        self.topics = topics;
        self.daily = daily.is_some();
        self.hint(place.kind(), keeps_token, window, cx);
    }

    /// What the boxes say while they are empty, for a channel on this service.
    fn hint(&mut self, kind: Kind, keeps_token: bool, window: &mut Window, cx: &mut Context<Self>) {
        let token: SharedString = match (keeps_token, kind) {
            (true, _) => self.t("tokenPlaceholderKeep"),
            (false, Kind::Telegram) => "123456:ABC-DEF...".into(),
            (false, _) => "xxxxx".into(),
        };
        let chat = if kind == Kind::Telegram { "-100123456789" } else { "oc_xxxxx" };
        self.token.update(cx, |state, cx| state.set_placeholder(token, window, cx));
        self.chat.update(cx, |state, cx| state.set_placeholder(chat, window, cx));
    }

    /// Start a new channel.
    pub fn draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fill("", &Place::Telegram { chat: String::new(), topics: false }, None, false, window, cx);
        self.form = Some(Form::New(Kind::Telegram));
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    /// Which service the new channel is on. One that is stored stays where it is.
    pub fn choose_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Form::New(_)) = self.form {
            self.form = Some(Form::New(kind));
            self.hint(kind, false, window, cx);
            cx.notify();
        }
    }

    /// Change a stored channel. One that is connected is disconnected first.
    pub fn edit(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.channel(id).filter(|channel| channel.status != Status::Connected).cloned() else { return };
        self.fill(&channel.name, &channel.place, channel.daily.as_deref(), channel.has_token, window, cx);
        self.form = Some(Form::Edit(id));
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.said = None;
        cx.notify();
    }

    pub fn toggle_topics(&mut self, cx: &mut Context<Self>) {
        self.topics = !self.topics;
        cx.notify();
    }

    pub fn toggle_daily(&mut self, cx: &mut Context<Self>) {
        self.daily = !self.daily;
        cx.notify();
    }

    /// The service the form's channel is on.
    fn form_kind(&self) -> Option<Kind> {
        match self.form? {
            Form::New(kind) => Some(kind),
            Form::Edit(id) => self.channel(id).map(|channel| channel.place.kind()),
        }
    }

    /// Store what the form holds.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(form), Some(kind), false) = (self.form, self.form_kind(), self.busy) else { return };
        let typed = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let (name, token, chat, app) = (typed(&self.name), typed(&self.token), typed(&self.chat), typed(&self.app));
        let time = Some(typed(&self.time)).filter(|time| !time.is_empty()).unwrap_or_else(|| "18:00".to_string());
        let new = matches!(form, Form::New(_));
        let missing = match () {
            _ if name.is_empty() => Some(self.t("nameRequired")),
            _ if kind == Kind::Lark && app.is_empty() => Some(self.own("appIdRequired")),
            _ if kind != Kind::Weixin && new && token.is_empty() => Some(self.t("tokenRequired")),
            _ if kind != Kind::Weixin && chat.is_empty() => Some(self.t("chatIdRequired")),
            _ if self.daily && !time_ok(&time) => Some(self.own("timeInvalid")),
            _ => None,
        };
        if let Some(missing) = missing {
            self.said = Some((missing, true));
            cx.notify();
            return;
        }
        let place = match (kind, form) {
            (Kind::Telegram, _) => Place::Telegram { chat, topics: self.topics },
            (Kind::Lark, _) => Place::Lark { app, chat },
            // The address WeChat is spoken to at is the sign-in's to name: what a stored channel has is kept.
            (Kind::Weixin, Form::Edit(id)) => self.channel(id).map(|channel| channel.place.clone()).unwrap_or(Place::Weixin { address: WEIXIN_ADDRESS.to_string() }),
            (Kind::Weixin, Form::New(_)) => Place::Weixin { address: WEIXIN_ADDRESS.to_string() },
        };
        let draft = Draft { name, place, daily: self.daily.then_some(time) };
        let token = Some(token).filter(|token| !token.is_empty() && kind != Kind::Weixin);
        let core = self.core.clone();
        let done = if new { self.own("created") } else { self.t("editSuccess") };
        self.act(
            async move {
                match form {
                    Form::New(_) => core.add_channel(draft, token).await.map(drop),
                    Form::Edit(id) => core.change_channel(id, draft, token).await,
                }
            },
            done,
            self.t("saveFailed"),
            true,
            cx,
        );
    }

    // ---- what is done with a channel ----------------------------------------------

    /// Do `work` on the core's runtime, with nothing else begun meanwhile;
    /// then say how it went and read the channels again. `closes`: the form
    /// goes when it went well.
    fn act(&mut self, work: impl Future<Output = Result<(), String>> + Send + 'static, done: SharedString, failed: SharedString, closes: bool, cx: &mut Context<Self>) {
        self.busy = true;
        self.said = None;
        let worked = self.core.spawn(work);
        cx.spawn(async move |this, cx| {
            let worked = worked.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match worked {
                    Ok(()) => {
                        if closes {
                            this.form = None;
                        }
                        this.said = Some((done, false));
                    }
                    Err(error) => this.said = Some((join(&failed, &error).into(), true)),
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Switch a channel on or off. One that is switched off is disconnected.
    pub fn toggle_enabled(&mut self, id: i32, cx: &mut Context<Self>) {
        let Some(enabled) = self.channel(id).filter(|_| !self.busy).map(|channel| channel.enabled) else { return };
        let core = self.core.clone();
        let done = self.own(if enabled { "switchedOff" } else { "switchedOn" });
        self.act(async move { core.enable_channel(id, !enabled).await }, done, self.t("saveFailed"), false, cx);
    }

    /// Connect a channel. WeChat, where that does not go through, is signed
    /// in to again: by a code to be scanned.
    pub fn connect(&mut self, id: i32, cx: &mut Context<Self>) {
        let Some(kind) = self.channel(id).filter(|channel| channel.enabled && !self.busy).map(|channel| channel.place.kind()) else { return };
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let connected = self.core.spawn(async move { core.connect_channel(id).await });
        cx.spawn(async move |this, cx| {
            let connected = connected.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match connected {
                    Ok(()) => this.said = Some((this.t("connectSuccess"), false)),
                    Err(error) => {
                        this.said = Some((join(&this.t("connectFailed"), &error).into(), true));
                        if kind == Kind::Weixin {
                            this.scan(id, cx);
                        }
                    }
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn disconnect(&mut self, id: i32, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let core = self.core.clone();
        self.act(async move { core.disconnect_channel(id).await }, self.t("disconnectSuccess"), self.t("disconnectFailed"), false, cx);
    }

    /// Try a channel's token and address, without connecting it.
    pub fn test(&mut self, id: i32, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let core = self.core.clone();
        self.act(async move { core.test_channel(id).await }, self.t("testSuccess"), self.t("testFailed"), false, cx);
    }

    /// Ask whether a channel is really to be removed.
    pub fn ask_to_remove(&mut self, id: i32, cx: &mut Context<Self>) {
        self.removing = Some(id);
        self.said = None;
        cx.notify();
    }

    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.removing = None;
        cx.notify();
    }

    /// Remove the channel that was asked about, with its token and its log.
    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let (Some(id), false) = (self.removing.take(), self.busy) else { return };
        if self.form == Some(Form::Edit(id)) {
            self.form = None;
        }
        if self.log.as_ref().is_some_and(|(open, _)| *open == id) {
            self.log = None;
        }
        if self.scanning.as_ref().is_some_and(|(signing, _)| *signing == id) {
            self.close_scan(cx);
        }
        let core = self.core.clone();
        self.act(async move { core.remove_channel(id).await }, self.t("deleteSuccess"), self.t("deleteFailed"), false, cx);
    }

    /// Open a channel's log, or shut the one that is open.
    pub fn toggle_log(&mut self, id: i32, cx: &mut Context<Self>) {
        if self.log.take().is_some_and(|(open, _)| open == id) {
            cx.notify();
            return;
        }
        self.log = Some((id, Vec::new()));
        let core = self.core.clone();
        let read = self.core.spawn(async move { core.channel_log(id, LOG_LINES).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match (read, &mut this.log) {
                    (Ok(lines), Some((open, shown))) if *open == id => {
                        tracing::info!("[native] chat channel log lines={}", lines.len());
                        *shown = lines;
                    }
                    (Err(error), _) => this.said = Some((join(&this.t("loadFailed"), &error).into(), true)),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- signing in to WeChat --------------------------------------------------------

    /// Sign a WeChat channel in: ask for a code, show it, and ask every
    /// little while whether it was scanned. Once it was, the core has kept
    /// what came of it, and the channel is connected.
    pub fn scan(&mut self, id: i32, cx: &mut Context<Self>) {
        self.scans += 1;
        let scan = self.scans;
        self.scanning = Some((id, Scan::Asking));
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let asked = core.spawn({
                let core = core.clone();
                async move { core.weixin_code().await }
            });
            let code = match asked.await.unwrap_or_else(|error| Err(error.to_string())) {
                Ok((code, picture)) => {
                    let shown = this.update(cx, |this, cx| this.scan_is(scan, Scan::Waiting { picture: picture_of(&picture), shaky: false }, cx));
                    if !matches!(shown, Ok(true)) {
                        return;
                    }
                    code
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.scan_is(scan, Scan::Over(Some(error.into())), cx));
                    return;
                }
            };
            let mut unanswered = 0;
            for _ in 0..SCAN_ASKINGS {
                cx.background_executor().timer(SCAN_EVERY).await;
                // Given up meanwhile, or begun again: this one asks no more.
                if !matches!(this.update(cx, |this, _| this.scans == scan && this.scanning.is_some()), Ok(true)) {
                    return;
                }
                let asked = core.spawn({
                    let (core, code) = (core.clone(), code.clone());
                    async move { core.weixin_scanned(id, code).await }
                });
                match asked.await.unwrap_or_else(|error| Err(error.to_string())).as_deref() {
                    Ok("confirmed") => {
                        let _ = this.update(cx, |this, cx| {
                            if this.scans == scan {
                                this.scanning = None;
                                this.reload(cx);
                                this.connect(id, cx);
                            }
                        });
                        return;
                    }
                    Ok("expired") => break,
                    Ok(_) => unanswered = 0,
                    Err(_) => unanswered += 1,
                }
                let shaky = unanswered >= SCAN_SHAKY_AFTER;
                let _ = this.update(cx, |this, cx| {
                    if let (true, Some((_, Scan::Waiting { shaky: shown, .. }))) = (this.scans == scan, &mut this.scanning) {
                        *shown = shaky;
                        cx.notify();
                    }
                });
            }
            let _ = this.update(cx, |this, cx| this.scan_is(scan, Scan::Over(None), cx));
        })
        .detach();
        cx.notify();
    }

    /// The sign-in of this number has come this far. `false` when it was given up.
    fn scan_is(&mut self, scan: usize, now: Scan, cx: &mut Context<Self>) -> bool {
        match (&mut self.scanning, self.scans == scan) {
            (Some((_, state)), true) => {
                *state = now;
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// Give the sign-in up.
    pub fn close_scan(&mut self, cx: &mut Context<Self>) {
        self.scans += 1;
        self.scanning = None;
        cx.notify();
    }

    // ---- what holds for all the channels -------------------------------------------

    /// Store one of the settings: `next` is what they are once `work` went
    /// well. Until it has ended, nothing else of them is stored.
    fn store(&mut self, next: Settings, work: impl Future<Output = Result<(), String>> + Send + 'static, done: SharedString, failed: SharedString, cx: &mut Context<Self>) {
        self.saving = true;
        self.said = None;
        let worked = self.core.spawn(work);
        cx.spawn(async move |this, cx| {
            let worked = worked.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match worked {
                    Ok(()) => {
                        this.settings = Some(next);
                        this.hook_form = None;
                        this.said = Some((done, false));
                        // The core tidies what it stores (an address is trimmed, one given twice is kept once).
                        this.reload_settings(cx);
                    }
                    Err(error) => this.said = Some((join(&failed, &error).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Store what a command begins with.
    pub fn save_prefix(&mut self, cx: &mut Context<Self>) {
        let Some(mut next) = self.settings.clone().filter(|_| !self.saving) else { return };
        let prefix = self.prefix.read(cx).value().trim().to_string();
        if !prefix_ok(&prefix) {
            self.said = Some((self.t("commands.prefixInvalid"), true));
            cx.notify();
            return;
        }
        next.prefix = prefix.clone();
        let core = self.core.clone();
        self.store(next, async move { core.set_channel_prefix(prefix).await }, self.t("commands.prefixSaved"), self.t("commands.prefixSaveFailed"), cx);
    }

    /// The language the channels are written to in.
    pub fn set_language(&mut self, language: &'static str, cx: &mut Context<Self>) {
        let Some(mut next) = self.settings.clone().filter(|settings| !self.saving && settings.language != language) else { return };
        next.language = language.to_string();
        let core = self.core.clone();
        self.store(next, async move { core.set_channel_language(language.to_string()).await }, self.t("language.saved"), self.t("language.saveFailed"), cx);
    }

    /// Tell of an event, or no longer.
    pub fn toggle_event(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let Some(mut next) = self.settings.clone().filter(|_| !self.saving) else { return };
        match next.events.iter().position(|on| on == id) {
            Some(at) => drop(next.events.remove(at)),
            None => next.events.push(id.to_string()),
        }
        let (core, events) = (self.core.clone(), next.events.clone());
        self.store(next, async move { core.set_channel_events(events).await }, self.t("events.saved"), self.t("events.saveFailed"), cx);
    }

    fn store_webhooks(&mut self, webhooks: Vec<Webhook>, cx: &mut Context<Self>) {
        let Some(mut next) = self.settings.clone().filter(|_| !self.saving) else { return };
        next.webhooks = webhooks.clone();
        let core = self.core.clone();
        self.store(next, async move { core.set_channel_webhooks(webhooks).await }, self.t("events.webhooksSaved"), self.t("events.webhooksSaveFailed"), cx);
    }

    /// Start a new webhook.
    pub fn draft_hook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hook.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        self.hook_form = Some(None);
        self.hook_removing = None;
        self.said = None;
        cx.notify();
    }

    /// Change the address of the webhook at this place.
    pub fn edit_hook(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(address) = self.settings.as_ref().and_then(|settings| settings.webhooks.get(at)).map(|hook| hook.address.clone()) else { return };
        self.hook.update(cx, |state, cx| state.set_value(address, window, cx));
        self.hook_form = Some(Some(at));
        self.hook_removing = None;
        self.said = None;
        cx.notify();
    }

    pub fn cancel_hook(&mut self, cx: &mut Context<Self>) {
        self.hook_form = None;
        self.said = None;
        cx.notify();
    }

    /// Store the webhook the form holds.
    pub fn save_hook(&mut self, cx: &mut Context<Self>) {
        let (Some(editing), Some(settings)) = (self.hook_form, self.settings.as_ref()) else { return };
        let address = self.hook.read(cx).value().trim().to_string();
        let refused = match () {
            _ if !is_web_address(&address) => Some("events.webhookInvalidUrl"),
            _ if settings.webhooks.iter().enumerate().any(|(at, hook)| hook.address == address && Some(at) != editing) => Some("events.webhookDuplicate"),
            _ => None,
        };
        if let Some(refused) = refused {
            self.said = Some((self.t(refused), true));
            cx.notify();
            return;
        }
        let mut webhooks = settings.webhooks.clone();
        match editing {
            None => webhooks.push(Webhook { address, on: true }),
            Some(at) => match webhooks.get_mut(at) {
                Some(hook) => hook.address = address,
                // The list changed underneath: better nothing than the wrong one.
                None => return self.cancel_hook(cx),
            },
        }
        self.store_webhooks(webhooks, cx);
    }

    /// Add this address to the webhooks, as the form would.
    pub fn add_hook(&mut self, address: String, cx: &mut Context<Self>) {
        let Some(mut webhooks) = self.settings.as_ref().map(|settings| settings.webhooks.clone()) else { return };
        webhooks.push(Webhook { address, on: true });
        self.store_webhooks(webhooks, cx);
    }

    /// Post to the webhook at this place, or no longer.
    pub fn toggle_hook(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(mut webhooks) = self.settings.as_ref().map(|settings| settings.webhooks.clone()) else { return };
        let Some(hook) = webhooks.get_mut(at) else { return };
        hook.on = !hook.on;
        self.store_webhooks(webhooks, cx);
    }

    pub fn ask_to_remove_hook(&mut self, at: usize, cx: &mut Context<Self>) {
        self.hook_removing = Some(at);
        self.said = None;
        cx.notify();
    }

    pub fn keep_hook(&mut self, cx: &mut Context<Self>) {
        self.hook_removing = None;
        cx.notify();
    }

    /// Remove the webhook that was asked about.
    pub fn remove_hook(&mut self, cx: &mut Context<Self>) {
        let (Some(at), Some(mut webhooks)) = (self.hook_removing.take(), self.settings.as_ref().map(|settings| settings.webhooks.clone())) else { return };
        if at < webhooks.len() {
            webhooks.remove(at);
            self.store_webhooks(webhooks, cx);
        }
        cx.notify();
    }

    /// Show what is posted for the event at this place of [`EVENTS`].
    pub fn show_example(&mut self, at: usize, cx: &mut Context<Self>) {
        self.example = at.min(EXAMPLES.len() - 1);
        cx.notify();
    }

    // ---- drawing --------------------------------------------------------------------

    fn render_form(&self, form: Form, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let kind = self.form_kind().unwrap_or(Kind::Telegram);
        let new = matches!(form, Form::New(_));
        let label = |text: SharedString| div().flex_none().w_40().text_xs().text_color(muted).child(text);
        let row = |id: &'static str, text: SharedString, input: &Entity<InputState>| {
            h_flex().gap_2().items_center().child(label(text)).child(div().id(id).test_support().flex_1().child(Input::new(input).small()))
        };
        // Which service it is on: chosen for a new one, said of a stored one.
        let kinds = Kind::ALL.into_iter().enumerate().map(|(index, choice)| {
            let chosen = choice == kind;
            div().id(("channel-kind", index)).test_support().child(
                Button::new(("channel-kind-button", index))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.primary())
                    .when(!chosen, |button| button.outline())
                    .label(self.kind_name(choice))
                    .disabled(!new && !chosen)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_kind(choice, window, cx))),
            )
        });
        let tick = |id: &'static str, on: bool, text: SharedString| h_flex().id(id).test_support().gap_2().items_center().cursor_pointer().text_xs().child(div().flex_none().child(if on { "☑" } else { "☐" })).child(text);
        v_flex()
            .w_full()
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(self.t(if new { "addChannel" } else { "editChannel" })))
            .child(row("channel-name", self.t("channelName"), &self.name))
            .child(h_flex().gap_2().items_center().child(label(self.t("channelType"))).child(h_flex().gap_1().children(kinds)))
            .when(kind == Kind::Lark, |form| form.child(row("channel-app", "App ID".into(), &self.app)))
            .when(kind != Kind::Weixin, |form| {
                form.child(row("channel-token", if kind == Kind::Telegram { "Bot Token" } else { "App Secret" }.into(), &self.token)).child(row("channel-chat", "Chat ID".into(), &self.chat))
            })
            .when(kind == Kind::Telegram, |form| {
                form.child(tick("channel-topics", self.topics, self.t("topicMode")).on_click(cx.listener(|this, _, _, cx| this.toggle_topics(cx))))
                    .child(div().text_xs().text_color(muted).child(self.t("topicModeHint")))
            })
            .when(kind == Kind::Weixin, |form| form.child(div().text_xs().text_color(muted).child(self.own("weixinLater"))))
            .child(tick("channel-daily", self.daily, self.t("dailyReport")).on_click(cx.listener(|this, _, _, cx| this.toggle_daily(cx))))
            .when(self.daily, |form| form.child(row("channel-time", self.t("dailyReportTime"), &self.time)))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().id("channel-save").test_support().child(
                        Button::new("channel-save-button").primary().small().label(self.t(if new { "create" } else { "save" })).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ))
                    .child(div().id("channel-cancel").test_support().child(
                        Button::new("channel-cancel-button").ghost().small().label(self.t("cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )),
            )
    }

    fn kind_name(&self, kind: Kind) -> SharedString {
        match kind {
            Kind::Telegram => "Telegram".into(),
            Kind::Lark => self.t("lark"),
            Kind::Weixin => self.t("weixin"),
        }
    }

    /// The code to be scanned, under the WeChat channel it signs in.
    fn render_scan(&self, scan: &Scan, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let frame = || div().flex().flex_none().size(px(192.)).items_center().justify_center().rounded_md().bg(theme.muted).text_xs().text_color(muted);
        let body = match scan {
            Scan::Asking => v_flex().gap_2().child(frame().child(self.t("loading"))),
            Scan::Waiting { picture, shaky } => v_flex()
                .gap_2()
                .child(match picture {
                    Some(picture) => div().flex_none().size(px(192.)).rounded_md().overflow_hidden().child(img(picture.clone()).size_full()),
                    None => frame().child(self.own("noPicture")),
                })
                .child(div().text_xs().text_color(muted).child(self.t("weixinWaitingScan")))
                .when(*shaky, |body| body.child(div().text_xs().text_color(theme.warning).child(self.t("weixinPollError")))),
            Scan::Over(why) => v_flex()
                .gap_2()
                .child(frame().child(self.t("weixinQrcodeExpired")))
                .children(why.clone().map(|why| div().text_xs().text_color(theme.danger).child(why))),
        };
        v_flex()
            .id("channel-scan")
            .test_support()
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(self.t("weixinScanTitle")))
            .child(div().text_xs().text_color(muted).child(self.t("weixinScanDescription")))
            .child(body)
            .child(
                h_flex()
                    .gap_2()
                    .when(matches!(scan, Scan::Over(_)), |row| {
                        let id = self.scanning.as_ref().map(|(id, _)| *id).unwrap_or_default();
                        row.child(div().id("channel-scan-again").test_support().child(
                            Button::new("channel-scan-again-button").outline().xsmall().label(self.t("weixinRefreshQrcode")).on_click(cx.listener(move |this, _, _, cx| this.scan(id, cx))),
                        ))
                    })
                    .child(div().id("channel-scan-close").test_support().child(
                        Button::new("channel-scan-close-button").ghost().xsmall().label(self.t("cancel")).on_click(cx.listener(|this, _, _, cx| this.close_scan(cx))),
                    )),
            )
    }

    fn render_row(&self, index: usize, channel: &Channel, cx: &mut Context<Self>) -> impl IntoElement {
        let scan = self.scanning.as_ref().filter(|(signing, _)| *signing == channel.id).map(|(_, scan)| self.render_scan(scan, cx).into_any_element());
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let id = channel.id;
        let kind = channel.place.kind();
        let connected = channel.status == Status::Connected;
        let asked = self.removing == Some(id);
        let light = match channel.status {
            Status::Connected => theme.success,
            Status::Connecting => theme.warning,
            Status::Error => theme.danger,
            Status::Disconnected => muted,
        };
        let enabled: SharedString = self.catalog.t(if channel.enabled { "AcpAgentSettings.status.enabled" } else { "AcpAgentSettings.status.disabled" }).into();
        let button = |name: &'static str, label: SharedString| Button::new((name, index)).ghost().xsmall().label(label).disabled(self.busy);
        let log = self.log.as_ref().filter(|(open, _)| *open == id).map(|(_, lines)| {
            let lines = lines.iter().map(|line| {
                h_flex()
                    .gap_2()
                    .text_xs()
                    .child(div().flex_none().w_32().text_color(muted).child(SharedString::from(clock(&line.at))))
                    .child(div().flex_none().w_10().text_color(muted).child(self.own(if line.inbound { "inbound" } else { "outbound" })))
                    .child(div().flex_none().w_32().truncate().text_color(muted).font_family(mono.clone()).child(SharedString::from(line.kind.clone())))
                    .child(div().flex_1().min_w_0().truncate().child(SharedString::from(first_line(&line.text))))
                    .children(line.error.clone().or_else(|| (line.status != "sent").then(|| line.status.clone())).map(|error| div().flex_none().max_w_64().truncate().text_color(theme.danger).child(SharedString::from(error))))
            });
            v_flex()
                .id(("channel-log-lines", index))
                .test_support()
                .w_full()
                .pt_1()
                .gap_1()
                .border_t_1()
                .border_color(theme.border)
                .when(lines.len() == 0, |log| log.child(div().text_xs().text_color(muted).child(self.own("noLog"))))
                .children(lines)
        });
        v_flex()
            .w_full()
            .p_2()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(if connected { theme.primary } else { theme.border })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_none().text_sm().font_weight(FontWeight::BOLD).child(SharedString::from(channel.name.clone())))
                    .child(div().flex_none().px_1().rounded_sm().bg(theme.muted).text_xs().text_color(muted).child(self.kind_name(kind)))
                    .child(div().flex_none().size_2().rounded_full().bg(light))
                    .child(div().id(("channel-status", index)).test_support().flex_none().text_xs().text_color(muted).child(self.own(&format!("status.{}", channel.status.key()))))
                    .child(div().flex_1())
                    .when(!asked, |row| {
                        row.child(div().id(("channel-enabled", index)).test_support().child(
                            Button::new(("channel-enabled-button", index))
                                .xsmall()
                                .selected(channel.enabled)
                                .when(channel.enabled, |button| button.primary())
                                .when(!channel.enabled, |button| button.outline())
                                .label(enabled)
                                .disabled(self.busy)
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_enabled(id, cx))),
                        ))
                        .child(match connected {
                            true => div().id(("channel-disconnect", index)).test_support().child(button("channel-disconnect-button", self.t("disconnect")).on_click(cx.listener(move |this, _, _, cx| this.disconnect(id, cx)))),
                            false => div().id(("channel-connect", index)).test_support().child(
                                button("channel-connect-button", self.t("connect")).disabled(self.busy || !channel.enabled).on_click(cx.listener(move |this, _, _, cx| this.connect(id, cx))),
                            ),
                        })
                        .child(div().id(("channel-test", index)).test_support().child(button("channel-test-button", self.t("test")).on_click(cx.listener(move |this, _, _, cx| this.test(id, cx)))))
                        .when(kind == Kind::Weixin && !connected, |row| {
                            row.child(div().id(("channel-scan-open", index)).test_support().child(button("channel-scan-open-button", self.t("weixinScanTitle")).on_click(cx.listener(move |this, _, _, cx| this.scan(id, cx)))))
                        })
                        .child(div().id(("channel-edit", index)).test_support().child(
                            button("channel-edit-button", self.t("editChannel")).disabled(self.busy || connected).on_click(cx.listener(move |this, _, window, cx| this.edit(id, window, cx))),
                        ))
                        .child(div().id(("channel-log", index)).test_support().child(button("channel-log-button", self.own("log")).on_click(cx.listener(move |this, _, _, cx| this.toggle_log(id, cx)))))
                        .child(div().id(("channel-remove", index)).test_support().child(button("channel-remove-button", self.t("delete")).on_click(cx.listener(move |this, _, _, cx| this.ask_to_remove(id, cx)))))
                    })
                    .when(asked, |row| {
                        row.child(div().flex_none().text_xs().text_color(theme.danger).child(self.t("deleteConfirmMessage")))
                            .child(div().id("channel-remove-confirm").test_support().child(
                                Button::new("channel-remove-confirm-button").danger().xsmall().label(self.t("delete")).on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
                            ))
                            .child(Button::new("channel-keep-button").ghost().xsmall().label(self.t("cancel")).on_click(cx.listener(|this, _, _, cx| this.keep(cx))))
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .text_color(muted)
                    .child(div().min_w_0().truncate().font_family(mono.clone()).child(SharedString::from(channel.place.line().to_string())))
                    .when(matches!(channel.place, Place::Telegram { topics: true, .. }), |line| line.child(div().flex_none().child(self.t("topicMode"))))
                    .children(channel.daily.clone().map(|time| div().flex_none().child(SharedString::from(format!("{}: {time}", self.t("dailyReport"))))))
                    .when(!channel.has_token, |line| line.child(div().flex_none().text_color(theme.warning).child(self.own("noToken")))),
            )
            .when(kind == Kind::Weixin, |row| row.child(div().text_xs().text_color(muted).child(self.t("weixinReconnectNotice"))))
            .children(scan)
            .children(log)
    }

    fn render_channels(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let form = self.form.map(|form| self.render_form(form, cx).into_any_element());
        let rows: Vec<AnyElement> = self.channels.iter().enumerate().map(|(index, channel)| self.render_row(index, channel, cx).into_any_element()).collect();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let nothing = rows.is_empty() && self.loaded && self.failure.is_none();
        v_flex()
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(v_flex().flex_1().min_w_0().child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("channelListTitle"))).child(div().text_xs().text_color(muted).child(self.t("channelListDescription"))))
                    .child(div().id("channels-new").test_support().flex_none().child(
                        Button::new("channels-new-button").outline().xsmall().label(self.t("addChannel")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.draft(window, cx))),
                    )),
            )
            .child(div().text_xs().text_color(muted).child(self.own("note")))
            .children(self.failure.clone().map(|why| div().text_xs().text_color(theme.danger).child(why)))
            .children(form)
            .when(nothing, |page| page.child(div().text_xs().text_color(muted).child(self.t("noChannels"))))
            .children(rows)
    }

    fn render_commands(&self, settings: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let commands = COMMANDS.iter().map(|(command, does)| {
            h_flex()
                .gap_3()
                .px_3()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(div().flex_none().text_xs().font_family(mono.clone()).child(SharedString::from(format!("{}{command}", settings.prefix))))
                .child(div().flex_1())
                .child(div().flex_none().text_xs().text_color(muted).child(self.t(&format!("commands.{does}"))))
        });
        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("commands.prefixLabel")))
            .child(div().text_xs().text_color(muted).child(self.t("commands.prefixDescription")))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("channels-prefix").test_support().flex_none().w_20().child(Input::new(&self.prefix).small()))
                    .child(div().id("channels-prefix-save").test_support().child(
                        Button::new("channels-prefix-save-button").outline().small().label(self.t("commands.save")).disabled(self.saving).on_click(cx.listener(|this, _, _, cx| this.save_prefix(cx))),
                    )),
            )
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("commands.title")))
            .child(div().text_xs().text_color(muted).child(self.t("commands.description")))
            .children(commands)
    }

    fn render_events(&self, settings: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let events = EVENTS.into_iter().enumerate().map(|(index, (id, name))| {
            let on = settings.events.iter().any(|told| told == id);
            h_flex()
                .id(("channels-event", index))
                .test_support()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .child(div().flex_none().text_xs().child(if on { "☑" } else { "☐" }))
                .child(div().flex_none().text_xs().child(self.t(&format!("events.{name}"))))
                .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(self.t(&format!("events.{name}Desc"))))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_event(id, cx)))
        });
        let hooks = settings.webhooks.iter().enumerate().map(|(index, hook)| {
            let asked = self.hook_removing == Some(index);
            let on: SharedString = self.catalog.t(if hook.on { "AcpAgentSettings.status.enabled" } else { "AcpAgentSettings.status.disabled" }).into();
            h_flex()
                .gap_2()
                .items_center()
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .child(div().flex_1().min_w_0().truncate().text_xs().font_family(mono.clone()).child(SharedString::from(hook.address.clone())))
                .when(!asked, |row| {
                    row.child(div().id(("channels-hook-on", index)).test_support().child(
                        Button::new(("channels-hook-on-button", index))
                            .xsmall()
                            .selected(hook.on)
                            .when(hook.on, |button| button.primary())
                            .when(!hook.on, |button| button.outline())
                            .label(on)
                            .disabled(self.saving)
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_hook(index, cx))),
                    ))
                    .child(div().id(("channels-hook-edit", index)).test_support().child(
                        Button::new(("channels-hook-edit-button", index)).ghost().xsmall().label(self.t("events.editWebhook")).disabled(self.saving).on_click(cx.listener(move |this, _, window, cx| this.edit_hook(index, window, cx))),
                    ))
                    .child(div().id(("channels-hook-remove", index)).test_support().child(
                        Button::new(("channels-hook-remove-button", index)).ghost().xsmall().label(self.t("events.delete")).disabled(self.saving).on_click(cx.listener(move |this, _, _, cx| this.ask_to_remove_hook(index, cx))),
                    ))
                })
                .when(asked, |row| {
                    row.child(div().flex_none().text_xs().text_color(theme.danger).child(self.t("events.deleteWebhookMessage")))
                        .child(div().id("channels-hook-remove-confirm").test_support().child(
                            Button::new("channels-hook-remove-confirm-button").danger().xsmall().label(self.t("events.delete")).on_click(cx.listener(|this, _, _, cx| this.remove_hook(cx))),
                        ))
                        .child(Button::new("channels-hook-keep-button").ghost().xsmall().label(self.t("events.cancel")).on_click(cx.listener(|this, _, _, cx| this.keep_hook(cx))))
                })
        });
        let hook_form = self.hook_form.map(|editing| {
            h_flex()
                .gap_2()
                .items_center()
                .child(div().id("channels-hook-address").test_support().flex_1().child(Input::new(&self.hook).small()))
                .child(div().id("channels-hook-save").test_support().child(
                    Button::new("channels-hook-save-button").primary().small().label(self.t(if editing.is_none() { "events.addWebhook" } else { "events.webhookSave" })).disabled(self.saving).on_click(cx.listener(|this, _, _, cx| this.save_hook(cx))),
                ))
                .child(Button::new("channels-hook-cancel-button").ghost().small().label(self.t("events.cancel")).on_click(cx.listener(|this, _, _, cx| this.cancel_hook(cx))))
        });
        let examples = EVENTS.into_iter().enumerate().map(|(index, (_, name))| {
            let shown = self.example == index;
            Button::new(("channels-example", index))
                .xsmall()
                .selected(shown)
                .when(shown, |button| button.outline())
                .when(!shown, |button| button.ghost())
                .label(self.t(&format!("events.{name}")))
                .on_click(cx.listener(move |this, _, _, cx| this.show_example(index, cx)))
        });
        let fact = |name: SharedString, value: &'static str| h_flex().gap_2().text_xs().child(div().text_color(muted).child(SharedString::from(format!("{name}:")))).child(div().font_family(mono.clone()).child(value));
        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("events.title")))
            .child(div().text_xs().text_color(muted).child(self.t("events.description")))
            .children(events)
            .child(
                h_flex()
                    .pt_2()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("events.webhooksTitle")))
                    .child(div().id("channels-hook-new").test_support().child(
                        Button::new("channels-hook-new-button").outline().xsmall().label(self.t("events.addWebhook")).disabled(self.saving).on_click(cx.listener(|this, _, window, cx| this.draft_hook(window, cx))),
                    )),
            )
            .child(div().text_xs().text_color(muted).child(self.t("events.webhooksDescription")))
            .children(hook_form)
            .when(settings.webhooks.is_empty(), |page| page.child(div().text_xs().text_color(muted).child(self.t("events.webhooksEmpty"))))
            .children(hooks)
            .child(div().pt_2().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("events.docsTitle")))
            .child(fact(self.t("events.docsMethod"), "POST"))
            .child(fact(self.t("events.docsContentType"), "application/json"))
            .child(div().text_xs().text_color(muted).child(self.t("events.docsNote")))
            .child(h_flex().gap_1().flex_wrap().children(examples))
            .child(div().p_2().rounded_md().bg(theme.muted).text_xs().font_family(mono.clone()).child(SharedString::from(EXAMPLES[self.example.min(EXAMPLES.len() - 1)])))
    }

    fn render_other(&self, settings: &Settings, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let languages = LANGUAGES.into_iter().enumerate().map(|(index, language)| {
            let chosen = settings.language == language;
            div().id(("channels-language", index)).test_support().child(
                Button::new(("channels-language-button", index))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.primary())
                    .when(!chosen, |button| button.outline())
                    .label(self.t(&format!("language.{language}")))
                    .disabled(self.saving)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_language(language, cx))),
            )
        });
        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("language.title")))
            .child(div().text_xs().text_color(muted).child(self.t("language.description")))
            .child(h_flex().gap_1().flex_wrap().children(languages))
    }
}

/// What was being done, and what the core said of why it was not.
fn join(failed: &str, error: &str) -> String {
    let failed = failed.trim_end_matches(['.', '。', ':', '：']);
    format!("{failed}: {error}")
}

/// The first line of a logged text: the rest of it is not what a list shows.
fn first_line(text: &str) -> String {
    text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default().trim().to_string()
}

/// A logged moment, in this machine's own time, to the minute.
fn clock(at: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(at) {
        Ok(at) => at.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string(),
        Err(_) => at.to_string(),
    }
}

impl Render for ChannelsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.clone();
        let body = match (self.tab, &settings) {
            (Tab::Channels, _) => Some(self.render_channels(cx).into_any_element()),
            (Tab::Commands, Some(settings)) => Some(self.render_commands(settings, cx).into_any_element()),
            (Tab::Events, Some(settings)) => Some(self.render_events(settings, cx).into_any_element()),
            (Tab::Other, Some(settings)) => Some(self.render_other(settings, cx).into_any_element()),
            _ => None,
        };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let tabs = Tab::ALL.into_iter().enumerate().map(|(index, tab)| {
            let on = self.tab == tab;
            div().id(("channels-tab", index)).test_support().child(
                Button::new(("channels-tab-button", index))
                    .small()
                    .selected(on)
                    .when(on, |button| button.outline())
                    .when(!on, |button| button.ghost())
                    .label(self.t(&format!("tabs.{}", tab.key())))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx))),
            )
        });
        let said = self.said.clone().map(|(said, failed)| div().id("channels-said").test_support().text_xs().text_color(if failed { theme.danger } else { theme.success }).child(said));
        // What holds for all the channels could not be read: nothing of it is offered, only reading it again.
        let unread = (body.is_none()).then(|| {
            v_flex()
                .gap_2()
                .child(div().text_xs().text_color(if self.settings_failure.is_some() { theme.danger } else { muted }).child(self.settings_failure.clone().unwrap_or_else(|| self.t("loading"))))
                .when(self.settings_failure.is_some(), |page| {
                    page.child(h_flex().child(div().id("channels-retry").test_support().child(
                        Button::new("channels-retry-button").outline().xsmall().label(self.t("events.retry")).on_click(cx.listener(|this, _, _, cx| this.reload_settings(cx))),
                    )))
                })
        });
        v_flex()
            .w_full()
            .gap_3()
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(self.t("sectionTitle")))
            .child(div().text_xs().text_color(muted).child(self.t("sectionDescription")))
            .child(h_flex().gap_1().children(tabs))
            .children(said)
            .children(body)
            .children(unread)
    }
}

#[cfg(test)]
mod tests {
    use super::{events_on, events_stored, first_line, is_web_address, join, picture_of, prefix_ok, time_ok, Kind, Place, Status, Tab, COMMANDS, EVENTS, EXAMPLES, LANGUAGES, OPT_IN, WEIXIN_ADDRESS};

    #[test]
    fn a_channels_place_is_stored_as_the_core_reads_it() {
        let telegram = Place::Telegram { chat: "-100123".into(), topics: true };
        assert_eq!(serde_json::from_str::<serde_json::Value>(&telegram.stored()).unwrap(), serde_json::json!({ "chat_id": "-100123", "topic_mode": true }));
        let lark = Place::Lark { app: "cli_a".into(), chat: "oc_b".into() };
        assert_eq!(serde_json::from_str::<serde_json::Value>(&lark.stored()).unwrap(), serde_json::json!({ "app_id": "cli_a", "chat_id": "oc_b" }));
        let weixin = Place::Weixin { address: WEIXIN_ADDRESS.into() };
        assert_eq!(serde_json::from_str::<serde_json::Value>(&weixin.stored()).unwrap(), serde_json::json!({ "base_url": WEIXIN_ADDRESS }));
        // And back.
        for place in [telegram, lark, weixin] {
            assert_eq!(Place::read(place.kind(), &place.stored()), place);
        }
        // What is not there is empty: a Telegram channel made before topics has none.
        assert_eq!(Place::read(Kind::Telegram, r#"{"chat_id":"7"}"#), Place::Telegram { chat: "7".into(), topics: false });
        assert_eq!(Place::read(Kind::Lark, "not json"), Place::Lark { app: String::new(), chat: String::new() });
        // The core's own types take what is stored.
        for kind in Kind::ALL {
            let known: codeg_lib::chat_channel::types::ChannelType = serde_json::from_value(kind.wire().into()).unwrap();
            assert_eq!(known.to_string(), kind.wire());
            assert_eq!(Kind::parse(kind.wire()), Some(kind));
        }
        assert_eq!(Kind::parse("slack"), None);
        assert_eq!([Status::parse("connected"), Status::parse("connecting"), Status::parse("error"), Status::parse("disconnected"), Status::parse("unknown")], [
            Status::Connected,
            Status::Connecting,
            Status::Error,
            Status::Disconnected,
            Status::Disconnected
        ]);
    }

    #[test]
    fn events_that_carry_what_was_written_are_only_told_of_when_asked_for() {
        let ids = |on: &[&str]| on.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        // Nothing stored: all of them but the one that carries the prompt.
        let usual = events_on(None);
        assert_eq!(usual, ids(&["turn_complete", "error", "permission_request", "question_request"]));
        assert_eq!(events_stored(&usual), None);
        // In another order it is still the usual.
        assert_eq!(events_stored(&ids(&["error", "question_request", "turn_complete", "permission_request"])), None);
        // Asked for: a list, which is what keeps it on when read again.
        let mut asked = usual.clone();
        asked.push("user_prompt_sent".into());
        assert_eq!(events_stored(&asked), Some(asked.clone()));
        assert_eq!(events_on(events_stored(&asked).as_deref()), asked);
        // One switched off: a list too. None at all: an empty list, not the usual.
        assert_eq!(events_stored(&ids(&["error"])), Some(ids(&["error"])));
        assert_eq!(events_stored(&[]), Some(Vec::new()));
        assert_eq!(events_on(Some(&[])), Vec::<String>::new());
    }

    #[test]
    fn what_is_typed_is_checked_as_the_core_checks_it() {
        for ok in ["/", "!", "!!", "#/", " / ", "。"] {
            assert!(prefix_ok(ok), "{ok:?}");
        }
        for not in ["", " ", "a", "/a", "1", "////", "。。"] {
            assert!(!prefix_ok(not), "{not:?}");
        }
        for ok in ["00:00", "18:00", "23:59", "09:05"] {
            assert!(time_ok(ok), "{ok:?}");
        }
        for not in ["", "18", "24:00", "18:60", "8:00", "18:0", "18-00", "１８:00", "+1:00"] {
            assert!(!time_ok(not), "{not:?}");
        }
        for ok in ["https://example.com/hook", "http://127.0.0.1:8080", " https://example.com "] {
            assert!(is_web_address(ok), "{ok:?}");
        }
        for not in ["", "example.com", "ftp://example.com", "https://", "https:///path", "https://exa mple.com"] {
            assert!(!is_web_address(not), "{not:?}");
        }
    }

    #[test]
    fn a_code_to_be_scanned_is_drawn_from_either_form_it_comes_in() {
        const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        assert!(picture_of(&format!("data:image/png;base64,{PIXEL}")).is_some());
        assert!(picture_of(PIXEL).is_some());
        assert!(picture_of("data:text/html;base64,PGh0bWw+").is_none());
        assert!(picture_of("https://example.com/qr").is_none());
    }

    #[test]
    fn a_failure_is_said_with_what_was_being_done() {
        assert_eq!(join("保存失败。", "no such channel"), "保存失败: no such channel");
        assert_eq!(join("连接失败", "Token not set"), "连接失败: Token not set");
        assert_eq!(join("Failed to save.", "x"), "Failed to save: x");
        assert_eq!(first_line("\n  Turn Complete \nClaude Code finished"), "Turn Complete");
        assert_eq!(first_line(""), "");
    }

    #[test]
    fn the_words_are_there() {
        for locale in [crate::i18n::Locale::ZhCn, crate::i18n::Locale::En] {
            let catalog = crate::i18n::Catalog::load(locale);
            for (_, does) in COMMANDS {
                assert!(catalog.has(&format!("ChatChannelSettings.commands.{does}")), "{does}");
            }
            for (_, name) in EVENTS {
                assert!(catalog.has(&format!("ChatChannelSettings.events.{name}")), "{name}");
                assert!(catalog.has(&format!("ChatChannelSettings.events.{name}Desc")), "{name}Desc");
            }
            for language in LANGUAGES {
                assert!(catalog.has(&format!("ChatChannelSettings.language.{language}")), "{language}");
            }
            for tab in Tab::ALL {
                assert!(catalog.has(&format!("ChatChannelSettings.tabs.{}", tab.key())), "{tab:?}");
            }
            let own = ["note", "created", "switchedOn", "switchedOff", "appIdRequired", "timeInvalid", "weixinLater", "noPicture", "noToken", "log", "noLog", "inbound", "outbound"];
            let status = ["status.connected", "status.connecting", "status.disconnected", "status.error"];
            for key in own.into_iter().chain(status) {
                assert!(catalog.has(&format!("Native.channels.{key}")), "{key}");
            }
        }
        assert_eq!(EVENTS.len(), EXAMPLES.len());
        for ((id, _), example) in EVENTS.iter().zip(EXAMPLES) {
            assert_eq!(serde_json::from_str::<serde_json::Value>(example).unwrap()["event"], *id);
        }
        // The languages are the ones the core takes.
        assert!(OPT_IN.iter().all(|id| EVENTS.iter().any(|(known, _)| known == id)));
    }
}
