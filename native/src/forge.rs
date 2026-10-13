//! The repository panel: the issues and the pull requests of the forge a
//! folder's `origin` is on (GitHub, GitLab, Gitea), read and answered from
//! here.
//!
//! Which repository it is and which account speaks to it are the core's to
//! work out, from the folder's own remote and the accounts stored on the
//! settings page: nothing here names a repository or carries a token, and
//! with no account for the host nothing leaves the machine. What the core
//! refuses it says in the catalog's words where it names an entry for them
//! (`Failure`), so that "no account for this host" can offer the way to
//! add one.
//!
//! The list is a page at a time, as the forge counts them: the tab that is
//! shown comes with its own count, and the other tab's is asked for
//! beside it. An item is opened beside the list: its description, its
//! comments (a page at a time), a box to add one, and closing or reopening
//! it, which is asked about first because everyone watching the item sees
//! it. After a change the row is the forge's answer, never a guess made
//! here.
//!
//! A pull request opened beside the list also says where it would land
//! and from where, how large it is, whether it can be merged and what its
//! checks say; the files it changes are listed, each with its changes
//! folded away until asked for; and it is merged from here, in one of the
//! ways its repository allows, once that has been asked about. The merge
//! names the commit that was looked at, so that what is merged is what was
//! shown.
//!
//! An item that is open can be made a task of: how it is to be handled
//! (an issue fixed, or planned first; a pull request reviewed and fixed, or
//! only reviewed), by which agent, with anything to add, and whether the
//! outcome is written back as a comment. The task goes onto the board and
//! waits there to be started. An item that already has a task says so on
//! its row, and one being worked on is not made a second task of without
//! that being asked for.
//!
//! How the form starts out is the panel's settings: the way an issue and
//! the way a pull request is handled unless told otherwise, whether the
//! outcome is written back, and words of the user's own that go with every
//! task (or with those handled one way). They are kept for every folder,
//! and a folder can have its own in place of them.
//!
//! Nothing is asked of a forge until this page is shown.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::commands::forge::ForgeRemote;
use codeg_lib::forge::{
    ForgeChangeDetail, ForgeChangedFile, ForgeCheckState, ForgeComment, ForgeFileStatus, ForgeIssueList, ForgeIssueRow, ForgeLabel, ForgeMergeMethod, ForgeMergeOptions, ForgeProvider,
    ForgeSort, ForgeTab,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::{Arg, Catalog};

/// The catalog's entry for "no account is stored for this host".
const NO_ACCOUNT: &str = "Forge.errors.noAccount";

/// Why a call to a forge did not go through: the core's words, and where
/// the core names an entry of the catalog for them, that entry and what
/// goes into it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Failure {
    pub said: String,
    pub key: Option<String>,
    pub params: BTreeMap<String, String>,
}

impl Failure {
    pub fn plainly(said: impl Into<String>) -> Self {
        Failure { said: said.into(), ..Default::default() }
    }

    /// In the language of the page where the catalog has the words.
    pub fn words(&self, catalog: &Catalog) -> String {
        match self.key.as_deref().filter(|key| catalog.has(key)) {
            Some(key) => {
                let params: Vec<(&str, Arg)> = self.params.iter().map(|(name, value)| (name.as_str(), value.as_str().into())).collect();
                catalog.tf(key, &params)
            }
            None => self.said.clone(),
        }
    }

    /// An account for the host is what is missing: adding one is the way on.
    pub fn wants_account(&self) -> bool {
        self.key.as_deref() == Some(NO_ACCOUNT)
    }
}

/// Which of the items are listed, by whether they are still open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Open,
    Closed,
    All,
}

impl Which {
    pub const ALL: [Which; 3] = [Which::Open, Which::Closed, Which::All];

    /// As the core is asked for it, and its name in a test's ids.
    pub fn key(self) -> &'static str {
        match self {
            Which::Open => "open",
            Which::Closed => "closed",
            Which::All => "all",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Which::Open => "Forge.stateOpen",
            Which::Closed => "Forge.stateClosed",
            Which::All => "Forge.stateAll",
        }
    }
}

const SORTS: [(ForgeSort, &str); 4] = [
    (ForgeSort::Newest, "Forge.sortNewest"),
    (ForgeSort::Oldest, "Forge.sortOldest"),
    (ForgeSort::RecentlyUpdated, "Forge.sortRecentlyUpdated"),
    (ForgeSort::LeastRecentlyUpdated, "Forge.sortLeastRecentlyUpdated"),
];

/// The catalog's name for the state an item is in: a draft that is open is
/// a draft before it is anything else.
pub fn state_label(row: &ForgeIssueRow) -> &'static str {
    match (row.state.as_str(), row.draft) {
        ("merged", _) => "Forge.stateMerged",
        ("closed", _) => "Forge.stateClosed",
        (_, true) => "Forge.stateDraft",
        _ => "Forge.stateOpen",
    }
}

/// A moment the forge gave (RFC 3339), to the minute on this machine's
/// clock. What cannot be read as one is shown as it came.
pub fn moment(stamp: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(stamp) {
        Ok(at) => at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string(),
        Err(_) => stamp.to_string(),
    }
}

/// A label's colour as the forge gave it (`#rrggbb`).
fn label_colour(colour: Option<&str>) -> Option<Hsla> {
    let hex = colour?.trim_start_matches('#');
    let value = u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6)?;
    Some(rgb(value).into())
}

pub enum ForgeEvent {
    Closed,
    /// Show where accounts on git servers are added.
    Accounts,
    /// Show the board of tasks.
    Tasks,
}

/// The ways an issue is handled, and the ways a pull request is: the
/// core's name for each, and the catalog's for its label and what it means.
pub const ISSUE_WAYS: [(&str, &str, &str); 2] =
    [("fix", "Forge.scenarioFix", "Forge.scenarioFixHint"), ("plan_first", "Forge.scenarioPlanFirst", "Forge.scenarioPlanFirstHint")];
pub const CHANGE_WAYS: [(&str, &str, &str); 2] =
    [("review_fix", "Forge.scenarioReviewFix", "Forge.scenarioReviewFixHint"), ("review_only", "Forge.scenarioReviewOnly", "Forge.scenarioReviewOnlyHint")];

/// The ways there are to handle an item, by whether it is a pull request.
pub fn ways(change: bool) -> &'static [(&'static str, &'static str, &'static str); 2] {
    match change {
        true => &CHANGE_WAYS,
        false => &ISSUE_WAYS,
    }
}

/// What came of asking for a task to be made of an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Started {
    /// It was made: the task's id.
    Made(i32),
    /// A task is already at work on the item: which, and how it stands.
    Already { task: i32, title: String, status: String },
    /// The folder's remote is not the item's repository (any more): what it is now.
    Elsewhere(Option<String>),
}

/// Whose standing words are in the box: every task's, or those of the tasks handled one way.
pub const PROMPTS_OF: [(&str, &str); 5] = [
    (codeg_lib::forge::settings::SCENARIO_PROMPT_ALL, "Forge.settingsPromptAll"),
    ("fix", "Forge.scenarioFix"),
    ("plan_first", "Forge.scenarioPlanFirst"),
    ("review_fix", "Forge.scenarioReviewFix"),
    ("review_only", "Forge.scenarioReviewOnly"),
];

/// The form the panel's settings are changed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    /// For the folder that is looked at, and not for every folder.
    pub for_folder: bool,
    /// The folder has settings of its own, in place of those for every folder.
    pub own: bool,
    /// How an issue, and how a pull request, is handled unless told otherwise.
    pub issue: &'static str,
    pub change: &'static str,
    /// Whether the outcome is written back, unless told otherwise.
    pub writeback: bool,
    /// Whose standing words are in the box: one of [`PROMPTS_OF`].
    pub prompt_of: &'static str,
    /// The standing words, by whose they are, as last left. Those in the box are read from the box.
    pub prompts: BTreeMap<String, String>,
}

/// The form a task is made of the open item in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    /// The core's name for how the item is to be handled.
    pub way: &'static str,
    /// Which of the agents offered is to do it.
    pub agent: usize,
    /// The outcome is written back to the item as a comment.
    pub writeback: bool,
    /// A task already at work on it, found when making one was tried: its title and how it stands.
    pub found: Option<(String, String)>,
}

const METHODS: [(ForgeMergeMethod, &str, &str); 3] = [
    (ForgeMergeMethod::Merge, "Forge.mergeMethodMerge", "merge"),
    (ForgeMergeMethod::Squash, "Forge.mergeMethodSquash", "squash"),
    (ForgeMergeMethod::Rebase, "Forge.mergeMethodRebase", "rebase"),
];

/// The catalog's name for what a file of a pull request had done to it.
fn file_status(status: ForgeFileStatus) -> &'static str {
    match status {
        ForgeFileStatus::Added => "Forge.fileAdded",
        ForgeFileStatus::Removed => "Forge.fileRemoved",
        ForgeFileStatus::Renamed => "Forge.fileRenamed",
        ForgeFileStatus::Modified => "Forge.fileModified",
    }
}

/// How many of a pull request's checks passed, failed, and are still to end.
pub fn check_counts(change: &ForgeChangeDetail) -> (usize, usize, usize) {
    let count = |wanted: fn(ForgeCheckState) -> bool| change.checks.checks.iter().filter(|check| wanted(check.state)).count();
    (count(|state| state == ForgeCheckState::Success), count(|state| state == ForgeCheckState::Failure), count(ForgeCheckState::is_pending))
}

/// Why a pull request is not to be merged from here, as the catalog's name
/// for the reason; `None` when nothing stands in the way that is known of.
pub fn merge_blocked(change: &ForgeChangeDetail) -> Option<&'static str> {
    match (change.draft, change.mergeable) {
        (true, _) => Some("Forge.mergeBlockedDraft"),
        (_, Some(false)) => Some("Forge.mergeBlockedConflicts"),
        _ => None,
    }
}

/// The item that is open beside the list.
struct Opened {
    row: ForgeIssueRow,
    comments: Vec<ForgeComment>,
    /// The page of comments that comes next, while there is one.
    next: Option<u32>,
    loading: bool,
    failure: Option<SharedString>,
    /// For a pull request: its branches, its size, its checks.
    change: Option<ForgeChangeDetail>,
    change_failure: Option<SharedString>,
    /// The files it changes are shown in place of what is said of it.
    showing_files: bool,
    files: Vec<ForgeChangedFile>,
    /// The page of files that comes next, while there is one. They are
    /// asked for when they are first shown.
    files_next: Option<u32>,
    files_loading: bool,
    files_failure: Option<SharedString>,
    /// The files whose changes are unfolded.
    unfolded: HashSet<String>,
    /// The ways its repository lets it be merged, and the one chosen.
    merge: Option<ForgeMergeOptions>,
    method: Option<ForgeMergeMethod>,
}

impl Opened {
    fn of(row: ForgeIssueRow, next: Option<u32>) -> Self {
        Opened {
            row,
            comments: Vec::new(),
            next,
            loading: false,
            failure: None,
            change: None,
            change_failure: None,
            showing_files: false,
            files: Vec::new(),
            files_next: Some(1),
            files_loading: false,
            files_failure: None,
            unfolded: HashSet::new(),
            merge: None,
            method: None,
        }
    }
}

pub struct ForgeView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The folders that are open, with the names they go by.
    folders: Vec<(i32, SharedString)>,
    folder: Option<i32>,
    remote: Option<ForgeRemote>,
    /// The folder's remote has been asked for, and the answer is in.
    looked: bool,
    tab: ForgeTab,
    which: Which,
    /// Only what is assigned to the account that asks.
    mine: bool,
    /// Only what carries every one of these labels.
    labels: Vec<String>,
    /// The labels the repository has, once they have been asked for.
    known: Option<Vec<ForgeLabel>>,
    sort: ForgeSort,
    page: u32,
    search: Entity<InputState>,
    list: Option<ForgeIssueList>,
    /// How many the tab that is not shown holds, under the same filters.
    other: Option<i64>,
    loading: bool,
    failure: Option<Failure>,
    opened: Option<Opened>,
    comment: Entity<TextareaState>,
    /// A new issue is being written.
    drafting: bool,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    /// The open item asks whether it is really to be closed or reopened.
    asking: bool,
    /// The open pull request asks whether it is really to be merged.
    asking_merge: bool,
    busy: bool,
    said: Option<(SharedString, bool)>,
    /// Who comments are written as.
    me: Option<String>,
    /// The agents a task can be given to, by the core's names, with the names they are shown under.
    agents: Vec<(String, SharedString)>,
    /// How items are handled unless told otherwise: the panel's settings for the folder.
    defaults: codeg_lib::forge::settings::ForgePanelSettings,
    /// The form a task is made of the open item in, while it is shown.
    starting: Option<Start>,
    instruction: Entity<InputState>,
    /// The latest task made of each listed item (a pull request or not, its number): its id and how it stands.
    tasks: Vec<((bool, i64), (i32, String))>,
    /// The form the panel's settings are changed in, while it is shown, and the settings as they are stored.
    panel: Option<Panel>,
    store: codeg_lib::forge::settings::ForgeSettingsStore,
    standing: Entity<TextareaState>,
    window: AnyWindowHandle,
    /// Each reading of the list, so that an older one that ends later does
    /// not write over a newer.
    loads: usize,
    _search: Subscription,
}

impl EventEmitter<ForgeEvent> for ForgeView {}

impl ForgeView {
    pub fn new(
        core: Arc<Core>,
        catalog: Rc<Catalog>,
        folders: Vec<(i32, SharedString)>,
        folder: Option<i32>,
        agents: Vec<(String, SharedString)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let instruction = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Forge.instructionPlaceholder")));
        let standing = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 12).placeholder(catalog.t("Forge.settingsPromptPlaceholder")));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Forge.searchPlaceholder")));
        let comment = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 10).placeholder(catalog.t("Forge.commentPlaceholder")));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Forge.newIssueTitlePlaceholder")));
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 16).placeholder(catalog.t("Forge.newIssueBodyPlaceholder")));
        // The search is asked for when Enter is pressed: every asking costs
        // the forge's quota, a letter at a time would spend it.
        let _search = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.page = 1;
                this.reload(cx);
            }
        });
        let folder = folder.filter(|id| folders.iter().any(|(known, _)| known == id)).or_else(|| folders.first().map(|(id, _)| *id));
        let mut view = Self {
            core,
            catalog,
            folders,
            folder,
            remote: None,
            looked: false,
            tab: ForgeTab::Issues,
            which: Which::Open,
            mine: false,
            labels: Vec::new(),
            known: None,
            sort: ForgeSort::default(),
            page: 1,
            search,
            list: None,
            other: None,
            loading: false,
            failure: None,
            opened: None,
            comment,
            drafting: false,
            title,
            body,
            asking: false,
            asking_merge: false,
            busy: false,
            said: None,
            me: None,
            agents,
            defaults: Default::default(),
            starting: None,
            instruction,
            tasks: Vec::new(),
            panel: None,
            store: Default::default(),
            standing,
            window: window.window_handle(),
            loads: 0,
            _search,
        };
        view.look(cx);
        view
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    // ---- what a test asks about -----------------------------------------------

    pub fn folder(&self) -> Option<i32> {
        self.folder
    }

    pub fn remote(&self) -> Option<&ForgeRemote> {
        self.remote.as_ref()
    }

    pub fn is_settled(&self) -> bool {
        self.looked && !self.loading && !self.busy && self.opened.as_ref().is_none_or(|opened| !opened.loading && !opened.files_loading)
    }

    /// The labels the list is narrowed to, and those the repository has.
    pub fn labels(&self) -> (&[String], Option<&[ForgeLabel]>) {
        (&self.labels, self.known.as_deref())
    }

    /// The open pull request's branches, size and checks, once they are in.
    pub fn change(&self) -> Option<&ForgeChangeDetail> {
        self.opened.as_ref().and_then(|opened| opened.change.as_ref())
    }

    pub fn shows_files(&self) -> bool {
        self.opened.as_ref().is_some_and(|opened| opened.showing_files)
    }

    pub fn files(&self) -> &[ForgeChangedFile] {
        self.opened.as_ref().map_or(&[], |opened| opened.files.as_slice())
    }

    pub fn is_unfolded(&self, path: &str) -> bool {
        self.opened.as_ref().is_some_and(|opened| opened.unfolded.contains(path))
    }

    /// The ways the open pull request may be merged, and the one chosen.
    pub fn merge_methods(&self) -> (Vec<ForgeMergeMethod>, Option<ForgeMergeMethod>) {
        self.opened.as_ref().map_or((Vec::new(), None), |opened| (opened.merge.as_ref().map(|merge| merge.methods.clone()).unwrap_or_default(), opened.method))
    }

    pub fn asks_to_merge(&self) -> bool {
        self.asking_merge
    }

    /// The form a task is made of the open item in, while it is shown.
    pub fn starting(&self) -> Option<&Start> {
        self.starting.as_ref()
    }

    /// The latest task made of an item, and how it stands by the core's name for it.
    pub fn task_of(&self, change: bool, number: i64) -> Option<(i32, &str)> {
        self.tasks.iter().find(|(item, _)| *item == (change, number)).map(|(_, (task, status))| (*task, status.as_str()))
    }

    /// The form the panel's settings are changed in, while it is shown.
    pub fn panel(&self) -> Option<&Panel> {
        self.panel.as_ref()
    }

    /// The agents there are to give a task to have changed.
    pub fn set_agents(&mut self, agents: Vec<(String, SharedString)>, cx: &mut Context<Self>) {
        self.agents = agents;
        cx.notify();
    }

    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn tab(&self) -> ForgeTab {
        self.tab
    }

    pub fn page(&self) -> u32 {
        self.page
    }

    pub fn rows(&self) -> &[ForgeIssueRow] {
        self.list.as_ref().map_or(&[], |list| list.rows.as_slice())
    }

    /// How many the tab that is shown holds, and the other one, where the forge says.
    pub fn counts(&self) -> (Option<i64>, Option<i64>) {
        (self.list.as_ref().and_then(|list| list.total_count), self.other)
    }

    pub fn has_next(&self) -> bool {
        self.list.as_ref().is_some_and(|list| list.has_next)
    }

    /// The item that is open beside the list.
    pub fn opened(&self) -> Option<&ForgeIssueRow> {
        self.opened.as_ref().map(|opened| &opened.row)
    }

    pub fn comments(&self) -> &[ForgeComment] {
        self.opened.as_ref().map_or(&[], |opened| opened.comments.as_slice())
    }

    pub fn more_comments_wait(&self) -> bool {
        self.opened.as_ref().is_some_and(|opened| opened.next.is_some())
    }

    pub fn asks_about_state(&self) -> bool {
        self.asking
    }

    pub fn is_drafting(&self) -> bool {
        self.drafting
    }

    pub fn me(&self) -> Option<&str> {
        self.me.as_deref()
    }

    // ---- the repository ---------------------------------------------------------

    fn forget(&mut self) {
        self.remote = None;
        self.looked = false;
        self.list = None;
        self.other = None;
        self.failure = None;
        self.opened = None;
        self.drafting = false;
        self.asking = false;
        self.asking_merge = false;
        self.said = None;
        self.me = None;
        self.page = 1;
        self.labels.clear();
        self.known = None;
        self.starting = None;
        self.tasks.clear();
        self.defaults = Default::default();
        self.panel = None;
    }

    /// Look at another of the open folders.
    pub fn choose_folder(&mut self, folder: i32, cx: &mut Context<Self>) {
        if self.folder == Some(folder) {
            return;
        }
        self.folder = Some(folder);
        self.forget();
        self.look(cx);
    }

    /// Ask which repository the folder's remote is, and then for its items.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.loads += 1;
        let load = self.loads;
        let Some(folder) = self.folder else {
            self.looked = true;
            cx.notify();
            return;
        };
        let core = self.core.clone();
        let asked = self.core.spawn(async move { Ok::<_, Failure>((core.forge_remote(folder).await?, core.forge_defaults(folder).await)) });
        cx.spawn(async move |this, cx| {
            let asked = asked.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                if this.loads != load {
                    return;
                }
                this.looked = true;
                match asked {
                    Ok((remote, defaults)) => {
                        let supported = remote.as_ref().is_some_and(|remote| remote.supported);
                        this.remote = remote;
                        this.defaults = defaults;
                        if supported {
                            this.reload(cx);
                        }
                    }
                    Err(failure) => this.failure = Some(failure),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn kind_of(row: &ForgeIssueRow) -> &'static str {
        match row.is_pr {
            true => "pr",
            false => "issue",
        }
    }

    /// Read the page of the list that is shown, and how many the other tab holds.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), true) = (self.folder, self.remote.as_ref().is_some_and(|remote| remote.supported)) else {
            // Nothing was known of the repository yet: start from there.
            self.forget();
            self.look(cx);
            return;
        };
        self.loads += 1;
        let load = self.loads;
        self.loading = true;
        self.failure = None;
        let search = Some(self.search.read(cx).value().trim().to_string()).filter(|search| !search.is_empty());
        let (core, tab, which, mine, sort, page) = (self.core.clone(), self.tab, self.which.key().to_string(), self.mine, self.sort, self.page);
        // The repository's labels are asked for once, with the first page.
        let (labels, wants_labels) = (self.labels.clone(), self.known.is_none());
        let read = self.core.spawn(async move {
            let other = match tab {
                ForgeTab::Issues => ForgeTab::Prs,
                ForgeTab::Prs => ForgeTab::Issues,
            };
            let list = core.forge_items(folder, tab, which.clone(), mine, labels.clone(), search.clone(), sort, page).await?;
            let known = match wants_labels {
                true => core.forge_labels(folder).await.ok(),
                false => None,
            };
            Ok::<_, Failure>((list, core.forge_count(folder, other, which, mine, labels, search).await, known))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                if this.loads != load {
                    return;
                }
                this.loading = false;
                match read {
                    Ok((list, other, known)) => {
                        tracing::info!("[native] forge items={} page={} more={}", list.rows.len(), list.page, list.has_next);
                        if known.is_some() {
                            this.known = known;
                        }
                        // The open item as the list has it now, where the list has it.
                        if let Some(opened) = &mut this.opened {
                            if let Some(row) = list.rows.iter().find(|row| row.number == opened.row.number && row.is_pr == opened.row.is_pr) {
                                opened.row = row.clone();
                            }
                        }
                        this.list = Some(list);
                        this.other = other;
                        this.read_tasks(cx);
                    }
                    Err(failure) => {
                        this.list = None;
                        this.other = None;
                        this.failure = Some(failure);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Which of the listed items have a task, and how each stands. Nothing
    /// is asked of the forge for this: the tasks are this application's own.
    fn read_tasks(&mut self, cx: &mut Context<Self>) {
        let Some(remote) = self.remote.clone() else { return };
        let items: Vec<(bool, i64)> = self.rows().iter().map(|row| (row.is_pr, row.number)).chain(self.opened.as_ref().map(|opened| (opened.row.is_pr, opened.row.number))).collect();
        let (core, load) = (self.core.clone(), self.loads);
        let read = self.core.spawn(async move { core.forge_tasks(&remote, items).await });
        cx.spawn(async move |this, cx| {
            let tasks = read.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.loads == load {
                    this.tasks = tasks;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- a task of the open item --------------------------------------------------

    /// Show the form a task is made of the open item in. It starts on the
    /// way the panel's settings name for its kind, where they name one.
    pub fn begin_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(change) = self.opened.as_ref().filter(|opened| opened.row.state != "merged").map(|opened| opened.row.is_pr) else { return };
        let preferred = match change {
            true => self.defaults.default_pr_scenario.as_deref(),
            false => self.defaults.default_issue_scenario.as_deref(),
        };
        let way = ways(change).iter().find(|(way, _, _)| Some(*way) == preferred).unwrap_or(&ways(change)[0]).0;
        self.instruction.update(cx, |state, cx| state.set_value("", window, cx));
        self.starting = Some(Start { way, agent: 0, writeback: self.defaults.writeback_default, found: None });
        self.asking = false;
        self.asking_merge = false;
        self.said = None;
        cx.notify();
    }

    pub fn leave_task(&mut self, cx: &mut Context<Self>) {
        self.starting = None;
        cx.notify();
    }

    /// How the item is to be handled: one of the ways there are for its kind.
    pub fn set_way(&mut self, way: &'static str, cx: &mut Context<Self>) {
        let Some(change) = self.opened.as_ref().map(|opened| opened.row.is_pr) else { return };
        if let Some(start) = self.starting.as_mut().filter(|_| ways(change).iter().any(|(known, _, _)| *known == way)) {
            (start.way, start.found) = (way, None);
            cx.notify();
        }
    }

    pub fn set_task_agent(&mut self, agent: usize, cx: &mut Context<Self>) {
        if let Some(start) = self.starting.as_mut().filter(|_| agent < self.agents.len()) {
            start.agent = agent;
            cx.notify();
        }
    }

    pub fn toggle_writeback(&mut self, cx: &mut Context<Self>) {
        if let Some(start) = &mut self.starting {
            start.writeback = !start.writeback;
            cx.notify();
        }
    }

    /// Make the task. With `anyway`, also when one is already at work on the item.
    pub fn make_task(&mut self, anyway: bool, cx: &mut Context<Self>) {
        let (Some(folder), Some(remote), Some(opened), Some(start), false) = (self.folder, self.remote.clone(), self.opened.as_ref(), self.starting.clone(), self.busy) else { return };
        let (row, item) = (opened.row.clone(), (opened.row.is_pr, opened.row.number));
        let agent = self.agents.get(start.agent).map(|(wire, _)| wire.clone());
        let instruction = Some(self.instruction.read(cx).value().trim().to_string()).filter(|said| !said.is_empty());
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let made = self.core.spawn(async move { core.forge_start_task(folder, &remote, &row, start.way, agent, instruction, start.writeback, anyway).await });
        cx.spawn(async move |this, cx| {
            let made = made.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match made {
                    Ok(Started::Made(task)) => {
                        tracing::info!("[native] forge task made");
                        this.starting = None;
                        this.tasks.retain(|(known, _)| *known != item);
                        this.tasks.push((item, (task, "todo".to_string())));
                        this.said = Some((this.catalog.t("Native.forge.taskMade").into(), false));
                    }
                    Ok(Started::Already { title, status, .. }) => {
                        if let Some(start) = &mut this.starting {
                            start.found = Some((title, status));
                        }
                    }
                    Ok(Started::Elsewhere(remote)) => {
                        let now = remote.unwrap_or_else(|| "—".to_string());
                        this.said = Some((this.catalog.tf("Forge.folderMismatch", &[("remote", now.into())]).into(), true));
                    }
                    Err(failure) => this.said = Some((failure.words(&this.catalog).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- the panel's settings ------------------------------------------------------

    /// The form as the stored settings of a scope have it: the folder's
    /// own where it has any, else those for every folder.
    fn panel_of(&self, for_folder: bool, own: Option<bool>) -> Panel {
        let stored = self.folder.filter(|_| for_folder).and_then(|folder| self.store.folders.get(&folder));
        let from = stored.unwrap_or(&self.store.global);
        let way = |change: bool, preferred: Option<&str>| ways(change).iter().find(|(way, _, _)| Some(*way) == preferred).unwrap_or(&ways(change)[0]).0;
        Panel {
            for_folder,
            own: own.unwrap_or(stored.is_some()),
            issue: way(false, from.default_issue_scenario.as_deref()),
            change: way(true, from.default_pr_scenario.as_deref()),
            writeback: from.writeback_default,
            prompt_of: PROMPTS_OF[0].0,
            prompts: from.scenario_prompts.clone(),
        }
    }

    fn show_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let words = panel.prompts.get(panel.prompt_of).cloned().unwrap_or_default();
        self.standing.update(cx, |state, cx| state.set_value(words, window, cx));
        self.panel = Some(panel);
        cx.notify();
    }

    /// Show the panel's settings: read as they are stored, on the folder's
    /// own where it has any.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        let (core, window) = (self.core.clone(), self.window);
        let read = self.core.spawn(async move { core.forge_settings().await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match read {
                    Ok(store) => {
                        this.store = store;
                        let own = this.folder.is_some_and(|folder| this.store.folders.contains_key(&folder));
                        (this.opened, this.drafting, this.starting, this.said) = (None, false, None, None);
                        this.show_panel(this.panel_of(own, None), window, cx);
                    }
                    Err(failure) => {
                        this.said = Some((failure.words(&this.catalog).into(), true));
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        self.panel = None;
        cx.notify();
    }

    /// Change the settings for every folder, or those of the folder that is looked at.
    pub fn set_scope(&mut self, for_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.as_ref().is_some_and(|panel| panel.for_folder != for_folder) && (!for_folder || self.folder.is_some()) {
            self.show_panel(self.panel_of(for_folder, None), window, cx);
        }
    }

    /// The folder has settings of its own (starting from those it has
    /// followed until now), or follows those for every folder.
    pub fn set_own(&mut self, own: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.as_ref().is_some_and(|panel| panel.for_folder && panel.own != own) {
            self.show_panel(self.panel_of(true, Some(own)), window, cx);
        }
    }

    /// How an issue (or with `change` a pull request) is handled unless told otherwise.
    pub fn set_default_way(&mut self, change: bool, way: &'static str, cx: &mut Context<Self>) {
        if let Some(panel) = self.panel.as_mut().filter(|_| ways(change).iter().any(|(known, _, _)| *known == way)) {
            match change {
                true => panel.change = way,
                false => panel.issue = way,
            }
            cx.notify();
        }
    }

    pub fn toggle_default_writeback(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.panel {
            panel.writeback = !panel.writeback;
            cx.notify();
        }
    }

    /// Put another's standing words into the box: those that were in it are kept as they were left.
    pub fn show_prompt(&mut self, of: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.standing.read(cx).value().to_string();
        let Some(panel) = self.panel.as_mut().filter(|panel| panel.prompt_of != of && PROMPTS_OF.iter().any(|(known, _)| *known == of)) else { return };
        panel.prompts.insert(panel.prompt_of.to_string(), typed);
        panel.prompt_of = of;
        let words = panel.prompts.get(of).cloned().unwrap_or_default();
        self.standing.update(cx, |state, cx| state.set_value(words, window, cx));
        cx.notify();
    }

    /// Put words into the box of standing words, as pasting them would.
    pub fn paste_standing(&mut self, words: String, window: &mut Window, cx: &mut Context<Self>) {
        self.standing.update(cx, |state, cx| state.set_value(words, window, cx));
    }

    /// Store what the form holds, for the scope it is for.
    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        let (Some(mut panel), false) = (self.panel.clone(), self.busy) else { return };
        panel.prompts.insert(panel.prompt_of.to_string(), self.standing.read(cx).value().to_string());
        let folder = self.folder.filter(|_| panel.for_folder);
        // A folder that follows the settings for every folder has none of its own.
        let settings = (!panel.for_folder || panel.own).then(|| codeg_lib::forge::settings::ForgePanelSettings {
            default_issue_scenario: Some(panel.issue.to_string()),
            default_pr_scenario: Some(panel.change.to_string()),
            writeback_default: panel.writeback,
            scenario_prompts: panel.prompts.clone(),
        });
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let stored = self.core.spawn(async move { core.set_forge_settings(folder, settings).await });
        cx.spawn(async move |this, cx| {
            let stored = stored.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match stored {
                    Ok(store) => {
                        // What a task's form starts out as from now on.
                        if let Some(folder) = this.folder {
                            this.defaults = store.effective(folder).clone();
                        }
                        this.store = store;
                        this.panel = None;
                        this.said = Some((this.catalog.t("Native.forge.settingsSaved").into(), false));
                    }
                    Err(failure) => this.said = Some((failure.words(&this.catalog).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- what is listed ---------------------------------------------------------

    fn narrowed(&mut self, cx: &mut Context<Self>) {
        self.page = 1;
        self.opened = None;
        self.asking = false;
        self.asking_merge = false;
        self.said = None;
        self.reload(cx);
    }

    /// Narrow the list to what carries a label as well, or stop narrowing by it.
    pub fn toggle_label(&mut self, label: String, cx: &mut Context<Self>) {
        match self.labels.iter().position(|chosen| *chosen == label) {
            Some(at) => drop(self.labels.remove(at)),
            None => self.labels.push(label),
        }
        self.narrowed(cx);
    }

    pub fn clear_labels(&mut self, cx: &mut Context<Self>) {
        if !self.labels.is_empty() {
            self.labels.clear();
            self.narrowed(cx);
        }
    }

    pub fn set_tab(&mut self, tab: ForgeTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.list = None;
            self.narrowed(cx);
        }
    }

    pub fn set_which(&mut self, which: Which, cx: &mut Context<Self>) {
        if self.which != which {
            self.which = which;
            self.narrowed(cx);
        }
    }

    pub fn toggle_mine(&mut self, cx: &mut Context<Self>) {
        self.mine = !self.mine;
        self.narrowed(cx);
    }

    pub fn set_sort(&mut self, sort: ForgeSort, cx: &mut Context<Self>) {
        if self.sort != sort {
            self.sort = sort;
            self.narrowed(cx);
        }
    }

    /// The next page of the list, or the one before.
    pub fn turn(&mut self, forward: bool, cx: &mut Context<Self>) {
        let to = match forward {
            true if self.has_next() => self.page + 1,
            false if self.page > 1 => self.page - 1,
            _ => return,
        };
        self.page = to;
        self.reload(cx);
    }

    // ---- one item ---------------------------------------------------------------

    /// Open an item of the list beside it: its description is there already,
    /// its comments are asked for.
    pub fn open(&mut self, number: i64, cx: &mut Context<Self>) {
        let Some(row) = self.rows().iter().find(|row| row.number == number).cloned() else { return };
        let is_pr = row.is_pr;
        self.opened = Some(Opened::of(row, Some(1)));
        self.starting = None;
        self.panel = None;
        self.drafting = false;
        self.asking = false;
        self.asking_merge = false;
        self.said = None;
        self.read_comments(cx);
        if is_pr {
            self.read_change(cx);
        }
        // Who a comment would be written as. Nothing is asked of the forge for it.
        if let (Some(folder), None) = (self.folder, &self.me) {
            let core = self.core.clone();
            let asked = self.core.spawn(async move { core.forge_identity(folder).await });
            cx.spawn(async move |this, cx| {
                let me = asked.await.ok().flatten();
                let _ = this.update(cx, |this, cx| {
                    this.me = me;
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub fn close_item(&mut self, cx: &mut Context<Self>) {
        self.opened = None;
        self.asking = false;
        self.asking_merge = false;
        self.starting = None;
        cx.notify();
    }

    // ---- a pull request -----------------------------------------------------------

    /// Read the open pull request's branches, size and checks, and while it
    /// is open, the ways its repository lets it be merged.
    pub fn read_change(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(opened)) = (self.folder, self.opened.as_mut().filter(|opened| opened.row.is_pr)) else { return };
        opened.change_failure = None;
        let (core, number, wants_options) = (self.core.clone(), opened.row.number, opened.merge.is_none());
        let read = self.core.spawn(async move {
            let change = core.forge_change(folder, number).await?;
            // A repository's fact, asked for only when there is something to merge.
            let options = match wants_options && change.state == "open" {
                true => core.forge_merge_options(folder).await.ok(),
                false => None,
            };
            Ok::<_, Failure>((change, options))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                let catalog = this.catalog.clone();
                let Some(opened) = this.opened.as_mut().filter(|opened| opened.row.number == number && opened.row.is_pr) else { return };
                match read {
                    Ok((change, options)) => {
                        // What the forge says of it now is what the row says too.
                        (opened.row.state, opened.row.draft) = (change.state.clone(), change.draft);
                        opened.change = Some(change);
                        if let Some(options) = options {
                            opened.method = Some(options.default_method).filter(|method| options.methods.contains(method)).or_else(|| options.methods.first().copied());
                            opened.merge = Some(options);
                        }
                    }
                    Err(failure) => opened.change_failure = Some(failure.words(&catalog).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Show the files the open pull request changes, or what is said of it.
    pub fn show_files(&mut self, files: bool, cx: &mut Context<Self>) {
        let Some(opened) = self.opened.as_mut().filter(|opened| opened.row.is_pr) else { return };
        opened.showing_files = files;
        if files && opened.files.is_empty() {
            self.read_files(cx);
        }
        cx.notify();
    }

    /// Read the next page of the files the open pull request changes.
    pub fn read_files(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(opened)) = (self.folder, self.opened.as_mut().filter(|opened| opened.row.is_pr)) else { return };
        let (Some(page), false) = (opened.files_next, opened.files_loading) else { return };
        opened.files_loading = true;
        opened.files_failure = None;
        let (core, number) = (self.core.clone(), opened.row.number);
        let read = self.core.spawn(async move { core.forge_change_files(folder, number, page).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                let catalog = this.catalog.clone();
                let Some(opened) = this.opened.as_mut().filter(|opened| opened.row.number == number && opened.row.is_pr) else { return };
                opened.files_loading = false;
                match read {
                    Ok(page) => {
                        opened.files_next = page.has_next.then_some(page.page + 1);
                        for file in page.files {
                            if !opened.files.iter().any(|known| known.path == file.path) {
                                opened.files.push(file);
                            }
                        }
                    }
                    Err(failure) => opened.files_failure = Some(failure.words(&catalog).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Unfold a file's changes, or fold them away again.
    pub fn toggle_file(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(opened) = &mut self.opened {
            if !opened.unfolded.remove(&path) {
                opened.unfolded.insert(path);
            }
            cx.notify();
        }
    }

    /// Which of the ways its repository allows the pull request is merged in.
    pub fn set_method(&mut self, method: ForgeMergeMethod, cx: &mut Context<Self>) {
        if let Some(opened) = self.opened.as_mut().filter(|opened| opened.merge.as_ref().is_some_and(|merge| merge.methods.contains(&method))) {
            opened.method = Some(method);
            cx.notify();
        }
    }

    /// Whether the open pull request can be merged from here now: open, not
    /// a draft, not known to conflict, and its repository allows a way.
    pub fn can_merge(&self) -> bool {
        self.opened.as_ref().is_some_and(|opened| opened.method.is_some() && opened.change.as_ref().is_some_and(|change| change.state == "open" && merge_blocked(change).is_none()))
    }

    /// Ask whether the open pull request is really to be merged.
    pub fn ask_to_merge(&mut self, cx: &mut Context<Self>) {
        if self.can_merge() && !self.busy {
            self.asking_merge = true;
            self.asking = false;
            cx.notify();
        }
    }

    pub fn leave_merge(&mut self, cx: &mut Context<Self>) {
        self.asking_merge = false;
        cx.notify();
    }

    /// Merge the open pull request. It was asked about first.
    pub fn merge(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), true, true, false) = (self.folder, self.asking_merge, self.can_merge(), self.busy) else { return };
        let Some((number, Some(method), head)) = self.opened.as_ref().map(|opened| (opened.row.number, opened.method, opened.change.as_ref().and_then(|change| change.head_sha.clone()))) else { return };
        self.asking_merge = false;
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        // With the commit that was looked at: merged is what was shown, or nothing is.
        let merged = self.core.spawn(async move { core.forge_merge(folder, number, method, head).await });
        cx.spawn(async move |this, cx| {
            let merged = merged.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match merged {
                    Ok(row) => {
                        if let (Some(opened), Some(row)) = (this.opened.as_mut().filter(|opened| opened.row.number == number), row) {
                            opened.row = row;
                        }
                        this.said = Some((this.catalog.t("Forge.mergeDone").into(), false));
                        this.read_change(cx);
                        this.reload(cx);
                    }
                    Err(failure) => this.said = Some((failure.words(&this.catalog).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Read the next page of the open item's comments.
    pub fn read_comments(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(opened)) = (self.folder, self.opened.as_mut()) else { return };
        let (Some(page), false) = (opened.next, opened.loading) else { return };
        opened.loading = true;
        opened.failure = None;
        let (core, kind, number) = (self.core.clone(), Self::kind_of(&opened.row), opened.row.number);
        let read = self.core.spawn(async move { core.forge_comments(folder, kind, number, page).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                let catalog = this.catalog.clone();
                // Another item was opened while this one's were being read.
                let Some(opened) = this.opened.as_mut().filter(|opened| opened.row.number == number && Self::kind_of(&opened.row) == kind) else { return };
                opened.loading = false;
                match read {
                    Ok(page) => {
                        opened.next = page.has_next.then_some(page.page + 1);
                        for comment in page.comments {
                            if !opened.comments.iter().any(|known| known.id == comment.id) {
                                opened.comments.push(comment);
                            }
                        }
                    }
                    Err(failure) => opened.failure = Some(failure.words(&catalog).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Post what is in the box as a comment on the open item.
    pub fn send_comment(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(opened), false) = (self.folder, self.opened.as_ref(), self.busy) else { return };
        let body = self.comment.read(cx).value().trim().to_string();
        if body.is_empty() {
            return;
        }
        self.busy = true;
        self.said = None;
        let (core, kind, number, window) = (self.core.clone(), Self::kind_of(&opened.row), opened.row.number, self.window);
        let posted = self.core.spawn(async move { core.forge_comment(folder, kind, number, body).await });
        cx.spawn(async move |this, cx| {
            let posted = posted.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.busy = false;
                    match posted {
                        Ok(comment) => {
                            // What the forge stored is what is shown, not what was typed.
                            if let Some(opened) = this.opened.as_mut().filter(|opened| opened.row.number == number) {
                                opened.row.comments += 1;
                                if !opened.comments.iter().any(|known| known.id == comment.id) {
                                    opened.comments.push(comment);
                                }
                            }
                            if let Some(row) = this.list.as_mut().and_then(|list| list.rows.iter_mut().find(|row| row.number == number)) {
                                row.comments += 1;
                            }
                            this.comment.update(cx, |state, cx| state.set_value("", window, cx));
                        }
                        Err(failure) => this.said = Some((failure.words(&this.catalog).into(), true)),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask whether the open item is really to be closed (or, closed, reopened).
    pub fn ask_about_state(&mut self, cx: &mut Context<Self>) {
        if self.opened.as_ref().is_some_and(|opened| opened.row.state != "merged") {
            self.asking = true;
            self.asking_merge = false;
            cx.notify();
        }
    }

    pub fn leave_state(&mut self, cx: &mut Context<Self>) {
        self.asking = false;
        cx.notify();
    }

    /// Close the open item, or reopen it. It was asked about first.
    pub fn change_state(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), Some(opened), true, false) = (self.folder, self.opened.as_ref(), self.asking, self.busy) else { return };
        self.asking = false;
        self.busy = true;
        self.said = None;
        let (core, kind, number, close) = (self.core.clone(), Self::kind_of(&opened.row), opened.row.number, opened.row.state == "open");
        let changed = self.core.spawn(async move { core.forge_set_state(folder, kind, number, close).await });
        cx.spawn(async move |this, cx| {
            let changed = changed.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match changed {
                    // The row the forge answers with is the one that is true.
                    Ok(row) => {
                        if let Some(opened) = this.opened.as_mut().filter(|opened| opened.row.number == number) {
                            opened.row = row;
                        }
                        this.reload(cx);
                    }
                    Err(failure) => this.said = Some((failure.words(&this.catalog).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- a new issue ------------------------------------------------------------

    pub fn draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.as_ref().is_none_or(|remote| !remote.supported) {
            return;
        }
        self.title.update(cx, |state, cx| state.set_value("", window, cx));
        self.body.update(cx, |state, cx| state.set_value("", window, cx));
        self.drafting = true;
        self.panel = None;
        self.opened = None;
        self.asking = false;
        self.said = None;
        cx.notify();
    }

    pub fn leave_draft(&mut self, cx: &mut Context<Self>) {
        self.drafting = false;
        self.said = None;
        cx.notify();
    }

    /// Open the issue that was written, on the folder's repository.
    pub fn create(&mut self, cx: &mut Context<Self>) {
        let (Some(folder), true, false) = (self.folder, self.drafting, self.busy) else { return };
        let title = self.title.read(cx).value().trim().to_string();
        if title.is_empty() {
            return;
        }
        let body = Some(self.body.read(cx).value().trim().to_string()).filter(|body| !body.is_empty());
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let made = self.core.spawn(async move { core.forge_new_issue(folder, title, body).await });
        cx.spawn(async move |this, cx| {
            let made = made.await.unwrap_or_else(|error| Err(Failure::plainly(error.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match made {
                    Ok(row) => {
                        this.drafting = false;
                        // It is shown where it is listed: among the issues that are open, from the first page.
                        (this.tab, this.which, this.page) = (ForgeTab::Issues, Which::Open, 1);
                        this.opened = Some(Opened::of(row, None));
                        this.reload(cx);
                    }
                    Err(failure) => this.said = Some((failure.words(&this.catalog).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- drawing ------------------------------------------------------------------

    fn state_chip(&self, row: &ForgeIssueRow, theme: &gpui_kit::component::Theme) -> Div {
        let colour = match (row.state.as_str(), row.draft) {
            ("merged", _) => theme.primary,
            ("closed", _) => theme.danger,
            (_, true) => theme.muted_foreground,
            _ => theme.success,
        };
        div().flex_none().px_1().rounded_sm().border_1().border_color(colour).text_xs().text_color(colour).child(SharedString::from(self.catalog.t(state_label(row))))
    }

    fn render_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = self.rows().iter().enumerate().map(|(index, row)| {
            let number = row.number;
            let chosen = self.opened.as_ref().is_some_and(|opened| opened.row.number == number && opened.row.is_pr == row.is_pr);
            let labels = row.labels.iter().map(|label| {
                let colour = label_colour(label.color.as_deref()).unwrap_or(muted);
                div().flex_none().px_1().rounded_sm().border_1().border_color(colour).text_xs().text_color(colour).child(SharedString::from(label.name.clone()))
            });
            let mut below = vec![format!("#{number}")];
            below.extend(row.author.clone());
            below.extend(row.updated_at.as_deref().map(moment));
            if row.comments > 0 {
                below.push(self.catalog.tf("Forge.commentCount", &[("count", (row.comments.max(0) as usize).into())]));
            }
            if let Some(status) = self.task_of(row.is_pr, number).and_then(|(_, status)| crate::tasks::status_label(status)) {
                below.push(self.catalog.tf("Native.forge.taskOf", &[("status", self.catalog.t(status).into())]));
            }
            v_flex()
                .id(("forge-row", index))
                .test_support()
                .w_full()
                .px_2()
                .py_1()
                .gap_1()
                .rounded_md()
                .cursor_pointer()
                .when(chosen, |row| row.bg(theme.accent))
                .hover(|row| row.bg(theme.accent))
                .on_click(cx.listener(move |this, _, _, cx| this.open(number, cx)))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(self.state_chip(row, theme))
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(SharedString::from(row.title.clone())))
                        .children(labels),
                )
                .child(div().w_full().truncate().text_xs().text_color(muted).child(SharedString::from(below.join(" · "))))
        });
        let nothing = self.rows().is_empty() && !self.loading && self.failure.is_none() && self.list.is_some();
        let turning = h_flex()
            .gap_2()
            .items_center()
            .text_xs()
            .text_color(muted)
            .child(div().id("forge-prev").test_support().child(
                Button::new("forge-prev-button").ghost().xsmall().label(t("Forge.previousPage")).disabled(self.page <= 1 || self.loading).on_click(cx.listener(|this, _, _, cx| this.turn(false, cx))),
            ))
            .child(SharedString::from(self.page.to_string()))
            .child(div().id("forge-next").test_support().child(
                Button::new("forge-next-button").ghost().xsmall().label(t("Forge.nextPage")).disabled(!self.has_next() || self.loading).on_click(cx.listener(|this, _, _, cx| this.turn(true, cx))),
            ))
            .when(self.list.as_ref().is_some_and(|list| list.incomplete), |bar| bar.child(div().text_color(theme.warning).child(t("Forge.incompleteResults"))));
        // The pages are turned from under the list, where they stay in sight however long it is.
        let list = v_flex()
            .id("forge-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .gap_1()
            .when(self.loading && self.list.is_none(), |list| list.child(div().text_xs().text_color(muted).child(t("Forge.commentsLoading"))))
            .when(nothing, |list| list.child(div().text_xs().text_color(muted).child(t(if self.page > 1 { "Forge.emptyPage" } else { "Forge.empty" }))))
            .children(rows);
        v_flex().flex_1().min_w_0().h_full().gap_2().child(list).when(self.list.is_some(), |column| column.child(turning.flex_none()))
    }

    fn render_item(&self, opened: &Opened, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        // A pull request: what it would do, and between what is said of it and the files it changes.
        let change = opened.row.is_pr.then(|| self.render_change(opened, cx).into_any_element());
        let files = (opened.row.is_pr && opened.showing_files).then(|| self.render_files(opened, cx).into_any_element());
        let start = self.starting.as_ref().map(|start| self.render_start(opened, start, cx).into_any_element());
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let row = &opened.row;
        let (number, open, merged) = (row.number, row.state == "open", row.state == "merged");
        let has_task = self.task_of(row.is_pr, number).is_some();
        let url = row.html_url.clone();
        let head = h_flex()
            .gap_2()
            .items_center()
            .child(self.state_chip(row, theme))
            .child(div().flex_1().min_w_0().text_sm().font_weight(FontWeight::BOLD).child(SharedString::from(format!("{} #{number}", row.title))))
            .when(!merged, |head| {
                head.child(div().id("forge-start").test_support().child(
                    Button::new("forge-start-button")
                        .outline()
                        .xsmall()
                        .label(t(if has_task { "Forge.retrigger" } else { "Forge.start" }))
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.begin_task(window, cx))),
                ))
            })
            .when(has_task, |head| {
                head.child(div().id("forge-view-task").test_support().child(
                    Button::new("forge-view-task-button").ghost().xsmall().label(t("Forge.viewTask")).on_click(cx.listener(|_, _, _, cx| cx.emit(ForgeEvent::Tasks))),
                ))
            })
            .child(Button::new("forge-open-item").ghost().xsmall().label(t("Forge.openItem")).on_click(move |_, _, cx| cx.open_url(&url)))
            .child(div().id("forge-item-close").test_support().child(Button::new("forge-item-close-button").ghost().xsmall().label("✕").on_click(cx.listener(|this, _, _, cx| this.close_item(cx)))));
        let mut by = Vec::new();
        by.extend(row.author.clone());
        by.extend(row.updated_at.as_deref().map(|at| self.catalog.tf("Forge.detailUpdated", &[("time", moment(at).into())])));
        // Closing and reopening: asked about, because everyone watching the item sees it.
        let state = match (self.asking, merged) {
            (_, true) => None,
            (false, _) => Some(
                h_flex().child(div().id("forge-state-change").test_support().child(
                    Button::new("forge-state-change-button")
                        .outline()
                        .xsmall()
                        .label(t(if open { "Forge.closeItem" } else { "Forge.reopenItem" }))
                        .tooltip(self.catalog.tf(if open { "Forge.closeItemHint" } else { "Forge.reopenItemHint" }, &[("number", (number.max(0) as usize).into())]))
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.ask_about_state(cx))),
                )),
            ),
            (true, _) => Some(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_xs().text_color(theme.danger).child(self.catalog.tf(if open { "Forge.closeConfirmBody" } else { "Forge.reopenConfirmBody" }, &[("title", row.title.as_str().into())])))
                    .child(div().id("forge-state-confirm").test_support().child(
                        Button::new("forge-state-confirm-button").danger().xsmall().label(t(if open { "Forge.closeItem" } else { "Forge.reopenItem" })).on_click(cx.listener(|this, _, _, cx| this.change_state(cx))),
                    ))
                    .child(Button::new("forge-state-leave").ghost().xsmall().label(t("Forge.cancel")).on_click(cx.listener(|this, _, _, cx| this.leave_state(cx)))),
            ),
        };
        let body = match row.body.as_deref().map(str::trim).filter(|body| !body.is_empty()) {
            Some(body) => div().w_full().text_sm().child(TextView::markdown("forge-item-body", body.to_string()).selectable(true)).into_any_element(),
            None => div().text_xs().text_color(muted).child(t("Forge.detailNoBody")).into_any_element(),
        };
        let comments = opened.comments.iter().map(|comment| {
            let mut by = vec![comment.author.clone().unwrap_or_else(|| self.catalog.t("Forge.commentUnknownAuthor"))];
            by.extend(comment.created_at.as_deref().map(moment));
            let text = match comment.body.trim().is_empty() {
                true => div().text_xs().text_color(muted).child(t("Forge.commentEmptyBody")).into_any_element(),
                false => div().w_full().text_sm().child(TextView::markdown(SharedString::from(format!("forge-comment-{}", comment.id)), comment.body.clone()).selectable(true)).into_any_element(),
            };
            v_flex().w_full().p_2().gap_1().rounded_md().border_1().border_color(theme.border).child(div().text_xs().text_color(muted).child(SharedString::from(by.join(" · ")))).child(text)
        });
        let nothing_said = opened.comments.is_empty() && !opened.loading && opened.failure.is_none();
        let write = v_flex()
            .gap_1()
            .children(self.me.as_deref().map(|me| div().text_xs().text_color(muted).child(self.catalog.tf("Forge.commentAs", &[("name", me.into())]))))
            .child(div().id("forge-comment").test_support().child(Textarea::new(&self.comment)))
            .child(h_flex().child(div().id("forge-comment-send").test_support().child(
                Button::new("forge-comment-send-button")
                    .primary()
                    .small()
                    .label(t(if self.busy { "Forge.commentSubmitting" } else { "Forge.commentSubmit" }))
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.send_comment(cx))),
            )));
        // What is said of the item scrolls; what it is, and the box to answer in, stay in sight.
        let thread = v_flex()
            .id("forge-thread")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .gap_2()
            .child(body)
            .child(div().pt_2().text_xs().text_color(muted).child(t("Forge.comments")))
            .when(nothing_said, |item| item.child(div().text_xs().text_color(muted).child(t("Forge.commentsEmpty"))))
            .children(comments)
            .when(opened.loading, |item| item.child(div().text_xs().text_color(muted).child(t("Forge.commentsLoading"))))
            .children(opened.failure.clone().map(|why| div().text_xs().text_color(theme.danger).child(why)));
        let more = (opened.next.is_some() && !opened.loading && !opened.comments.is_empty() && !opened.showing_files).then(|| {
            h_flex().flex_none().child(div().id("forge-comments-more").test_support().child(
                Button::new("forge-comments-more-button").ghost().xsmall().label(t("Forge.commentsMore")).on_click(cx.listener(|this, _, _, cx| this.read_comments(cx))),
            ))
        });
        let shown = match (start, files) {
            (Some(start), _) => start,
            (None, Some(files)) => files,
            (None, None) => thread.into_any_element(),
        };
        let writing = self.starting.is_none() && !opened.showing_files;
        v_flex()
            .id("forge-item")
            .test_support()
            .flex_none()
            .w(px(560.))
            .h_full()
            .pl_3()
            .gap_2()
            .border_l_1()
            .border_color(theme.border)
            .child(head)
            .child(div().text_xs().text_color(muted).child(SharedString::from(by.join(" · "))))
            .children(state)
            .children(change)
            .child(shown)
            .children(more.filter(|_| writing))
            .when(writing, |item| item.child(write.flex_none()))
    }

    /// The form a task is made of the open item in: how it is to be
    /// handled, by whom, with what added, and whether the outcome is
    /// written back to it.
    fn render_start(&self, opened: &Opened, start: &Start, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let change = opened.row.is_pr;
        let repo = self.remote.as_ref().map(|remote| remote.owner_repo.clone()).unwrap_or_default();
        let about = match (change, self.remote.as_ref().map(|remote| remote.provider)) {
            (false, _) => "Forge.dialogDescription",
            (true, Some(ForgeProvider::GitLab)) => "Forge.dialogDescriptionMr",
            (true, _) => "Forge.dialogDescriptionPr",
        };
        let chosen = ways(change).iter().find(|(way, _, _)| *way == start.way);
        let chips = ways(change).iter().enumerate().map(|(index, (way, label, _))| {
            let (way, on) = (*way, *way == start.way);
            div().id(("forge-way", index)).test_support().child(
                Button::new(("forge-way-button", index))
                    .xsmall()
                    .selected(on)
                    .when(on, |button| button.primary())
                    .when(!on, |button| button.outline())
                    .label(t(label))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_way(way, cx))),
            )
        });
        let agents = self.agents.iter().enumerate().map(|(index, (_, name))| {
            let on = index == start.agent;
            div().id(("forge-task-agent", index)).test_support().child(
                Button::new(("forge-task-agent-button", index))
                    .xsmall()
                    .selected(on)
                    .when(on, |button| button.outline())
                    .when(!on, |button| button.ghost())
                    .label(name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_task_agent(index, cx))),
            )
        });
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        // One already at work on it: said, with the way on regardless and the way to it.
        let found = start.found.as_ref().map(|(title, status)| {
            let status = crate::tasks::status_label(status).map_or_else(|| status.clone(), |key| self.catalog.t(key));
            v_flex()
                .gap_1()
                .child(div().id("forge-task-found").test_support().text_xs().text_color(theme.warning).child(self.catalog.tf("Forge.duplicateBody", &[("title", title.as_str().into()), ("status", status.into())])))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().id("forge-task-anyway").test_support().child(
                            Button::new("forge-task-anyway-button").outline().small().label(t("Forge.createAnyway")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.make_task(true, cx))),
                        ))
                        .child(Button::new("forge-task-existing").ghost().small().label(t("Forge.viewExisting")).on_click(cx.listener(|_, _, _, cx| cx.emit(ForgeEvent::Tasks)))),
                )
        });
        v_flex()
            .id("forge-task-form")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(self.catalog.tf(about, &[("repo", repo.as_str().into())])))
            .child(label(t("Forge.scenarioLabel")))
            .child(h_flex().gap_1().children(chips))
            .children(chosen.map(|(_, _, hint)| div().text_xs().text_color(muted).child(t(hint))))
            .child(label(t("Native.forge.agent")))
            .child(h_flex().flex_wrap().gap_1().children(agents))
            .child(div().id("forge-instruction").test_support().child(Input::new(&self.instruction).small()))
            .child(
                h_flex()
                    .id("forge-writeback")
                    .test_support()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_writeback(cx)))
                    .child(div().flex_none().child(if start.writeback { "☑" } else { "☐" }))
                    .child(t("Forge.writebackLabel")),
            )
            .child(div().text_xs().text_color(muted).child(t("Forge.writebackHint")))
            .children(found)
            .when(start.found.is_none(), |form| {
                form.child(
                    h_flex()
                        .gap_2()
                        .child(div().id("forge-task-create").test_support().child(
                            Button::new("forge-task-create-button")
                                .primary()
                                .small()
                                .label(t(if self.busy { "Forge.creating" } else { "Forge.create" }))
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, _, cx| this.make_task(false, cx))),
                        ))
                        .child(div().id("forge-task-cancel").test_support().child(
                            Button::new("forge-task-cancel-button").ghost().small().label(t("Forge.cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.leave_task(cx))),
                        )),
                )
            })
    }

    /// A pull request's own part of the item: where it lands and from
    /// where, its size, whether it can be merged, its checks, the merge,
    /// and the choice between what is said of it and the files it changes.
    fn render_change(&self, opened: &Opened, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let count = |key: &str, count: i64| self.catalog.tf(key, &[("count", (count.max(0) as usize).into())]);
        let part = v_flex().id("forge-change").test_support().flex_none().w_full().p_2().gap_1().rounded_md().border_1().border_color(theme.border);
        let tabs = h_flex().gap_1().children([(false, "Forge.tabConversation", "forge-tab-conversation"), (true, "Forge.filesTitle", "forge-tab-files")].map(|(files, label, id)| {
            let chosen = opened.showing_files == files;
            let label: SharedString = match opened.change.as_ref().and_then(|change| change.changed_files).filter(|_| files) {
                Some(changed) => format!("{} {changed}", self.catalog.t(label)).into(),
                None => t(label),
            };
            div().id(id).test_support().child(
                Button::new(SharedString::from(format!("{id}-button")))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.outline())
                    .when(!chosen, |button| button.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.show_files(files, cx))),
            )
        }));
        let Some(change) = &opened.change else {
            return part
                .children(opened.change_failure.clone().map(|why| div().text_xs().text_color(theme.danger).child(why)))
                .when(opened.change_failure.is_none(), |part| part.child(div().text_xs().text_color(muted).child(t("Forge.commentsLoading"))))
                .child(tabs);
        };
        // From where, and into what. A fork says whose it is.
        let from = match &change.head_repo {
            Some(repo) => format!("{repo}:{}", change.head_ref),
            None => change.head_ref.clone(),
        };
        let mut size = Vec::new();
        size.extend(change.changed_files.map(|files| count("Forge.filesChanged", files)));
        size.extend(change.commits.map(|commits| count("Forge.commitsCount", commits)));
        let branches = h_flex()
            .gap_2()
            .items_center()
            .text_xs()
            .child(div().min_w_0().truncate().font_family(mono.clone()).child(SharedString::from(from)))
            .child(div().flex_none().text_color(muted).child(t("Forge.mergesInto")))
            .child(div().flex_none().font_family(mono.clone()).child(SharedString::from(change.base_ref.clone())))
            .child(div().flex_1())
            .child(div().flex_none().text_color(muted).child(SharedString::from(size.join(" · "))))
            .children(change.additions.map(|added| div().flex_none().text_color(theme.success).child(format!("+{added}"))))
            .children(change.deletions.map(|removed| div().flex_none().text_color(theme.danger).child(format!("−{removed}"))));
        // Whether it can land without anyone resolving anything. Not knowing yet is its own answer.
        let open = change.state == "open";
        let mergeable = open.then(|| {
            let (colour, words) = match change.mergeable {
                Some(true) => (theme.success, "Forge.mergeableYes"),
                Some(false) => (theme.danger, "Forge.mergeableNo"),
                None => (muted, "Forge.mergeableUnknown"),
            };
            div().text_xs().text_color(colour).child(t(words))
        });
        // The checks: how many each way, then each by name.
        let (passed, failed, pending) = check_counts(change);
        let mut told = Vec::new();
        for (many, key) in [(passed, "Forge.checksPassing"), (failed, "Forge.checksFailing"), (pending, "Forge.checksPending")] {
            if many > 0 {
                told.push(self.catalog.tf(key, &[("count", many.into())]));
            }
        }
        let summary: SharedString = match (change.checks.available, change.checks.checks.is_empty()) {
            (false, _) => t("Forge.checksUnavailable"),
            (true, true) => t("Forge.checksEmpty"),
            (true, false) => told.join(" · ").into(),
        };
        let checks = change.checks.checks.iter().map(|check| {
            let (mark, colour) = match check.state {
                codeg_lib::forge::ForgeCheckState::Success => ("✓", theme.success),
                codeg_lib::forge::ForgeCheckState::Failure => ("✗", theme.danger),
                codeg_lib::forge::ForgeCheckState::Neutral => ("–", muted),
                _ => ("…", theme.warning),
            };
            h_flex()
                .gap_1()
                .text_xs()
                .child(div().flex_none().w_4().text_color(colour).child(mark))
                .child(div().flex_none().child(SharedString::from(check.name.clone())))
                .children(check.summary.clone().map(|says| div().min_w_0().truncate().text_color(muted).child(SharedString::from(says))))
        });
        // Merging: in which way, and asked about before it is done.
        let blocked = merge_blocked(change);
        let merging = (open && opened.merge.is_some()).then(|| {
            let view = cx.entity().downgrade();
            let allowed = opened.merge.as_ref().map(|merge| merge.methods.clone()).unwrap_or_default();
            let ways: Vec<(ForgeMergeMethod, SharedString)> = METHODS.iter().filter(|(method, _, _)| allowed.contains(method)).map(|(method, label, _)| (*method, t(label))).collect();
            let chosen = opened.method;
            let now = METHODS.iter().find(|(method, _, _)| Some(*method) == chosen).map_or_else(|| t("Forge.mergeMethodLabel"), |(_, label, _)| t(label));
            let way = Button::new("forge-merge-method-button").ghost().xsmall().label(now).disabled(self.busy).dropdown_menu(move |mut menu, _, _| {
                for (method, label) in &ways {
                    let (view, method) = (view.clone(), *method);
                    menu = menu.item(PopupMenuItem::new(label.clone()).checked(Some(method) == chosen).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.set_method(method, cx));
                    }));
                }
                menu
            });
            match self.asking_merge {
                false => h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("forge-merge").test_support().child(
                        Button::new("forge-merge-button")
                            .primary()
                            .xsmall()
                            .label(t(if self.busy { "Forge.merging" } else { "Forge.mergeSubmit" }))
                            .disabled(self.busy || !self.can_merge())
                            .on_click(cx.listener(|this, _, _, cx| this.ask_to_merge(cx))),
                    ))
                    .child(way)
                    .children(blocked.map(|why| div().flex_1().min_w_0().text_xs().text_color(theme.warning).child(t(why)))),
                true => h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().text_xs().text_color(theme.danger).child(self.catalog.tf("Forge.mergeConfirmBody", &[("title", opened.row.title.as_str().into()), ("base", change.base_ref.as_str().into())])))
                    .child(div().id("forge-merge-confirm").test_support().child(
                        Button::new("forge-merge-confirm-button").danger().xsmall().label(t("Forge.mergeSubmit")).on_click(cx.listener(|this, _, _, cx| this.merge(cx))),
                    ))
                    .child(Button::new("forge-merge-leave").ghost().xsmall().label(t("Forge.cancel")).on_click(cx.listener(|this, _, _, cx| this.leave_merge(cx)))),
            }
        });
        part.child(branches)
            .children(mergeable)
            .child(div().text_xs().text_color(muted).child(format!("{}: {summary}", self.catalog.t("Forge.checks"))))
            .children(checks)
            .children(merging)
            .child(tabs)
    }

    /// The files a pull request changes, each with its changes folded away
    /// until it is pressed.
    fn render_files(&self, opened: &Opened, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let line_height = px(18.);
        let files = opened.files.iter().enumerate().map(|(index, file)| {
            let path = file.path.clone();
            let unfolded = opened.unfolded.contains(&file.path);
            let status_colour = match file.status {
                ForgeFileStatus::Added => theme.success,
                ForgeFileStatus::Removed => theme.danger,
                _ => muted,
            };
            let head = h_flex()
                .id(("forge-file", index))
                .test_support()
                .w_full()
                .gap_2()
                .items_center()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|row| row.bg(theme.accent))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(path.clone(), cx)))
                .child(div().flex_none().text_xs().text_color(muted).child(if unfolded { "▾" } else { "▸" }))
                .child(div().flex_none().text_xs().text_color(status_colour).child(t(file_status(file.status))))
                .child(div().flex_1().min_w_0().truncate().text_xs().font_family(mono.clone()).child(SharedString::from(file.path.clone())))
                .when(file.binary, |row| row.child(div().flex_none().text_xs().text_color(muted).child(t("Forge.fileBinary"))))
                .children(file.additions.map(|added| div().flex_none().text_xs().text_color(theme.success).child(format!("+{added}"))))
                .children(file.deletions.map(|removed| div().flex_none().text_xs().text_color(theme.danger).child(format!("−{removed}"))));
            let from = file.previous_path.as_deref().filter(|_| unfolded).map(|from| div().px_2().text_xs().text_color(muted).child(self.catalog.tf("Forge.fileRenamedFrom", &[("path", from.into())])));
            // Its changes, as the forge gave them; where it gave none, that is said.
            let changes = unfolded.then(|| match file.patch.as_deref() {
                Some(patch) => v_flex()
                    .w_full()
                    .overflow_hidden()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .text_xs()
                    .font_family(mono.clone())
                    .children(crate::changes::parse_diff(patch).iter().map(|row| crate::changes::diff_row(row, line_height, theme)))
                    .into_any_element(),
                None if file.binary => div().px_2().text_xs().text_color(muted).child(t("Forge.fileBinary")).into_any_element(),
                None => div().px_2().text_xs().text_color(muted).child(t("Forge.fileDiffTooLarge")).into_any_element(),
            });
            v_flex().w_full().gap_1().child(head).children(from).children(changes)
        });
        let nothing = opened.files.is_empty() && !opened.files_loading && opened.files_failure.is_none();
        v_flex()
            .id("forge-files")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .gap_1()
            .when(nothing, |list| list.child(div().text_xs().text_color(muted).child(t("Forge.filesEmpty"))))
            .children(files)
            .when(opened.files_loading, |list| list.child(div().text_xs().text_color(muted).child(t("Forge.commentsLoading"))))
            .children(opened.files_failure.clone().map(|why| div().text_xs().text_color(theme.danger).child(why)))
            .when(opened.files_next.is_some() && !opened.files_loading && !opened.files.is_empty(), |list| {
                list.child(h_flex().child(div().id("forge-files-more").test_support().child(
                    Button::new("forge-files-more-button").ghost().xsmall().label(t("Forge.filesMore")).on_click(cx.listener(|this, _, _, cx| this.read_files(cx))),
                )))
            })
    }

    /// The form the panel's settings are changed in.
    fn render_panel(&self, panel: &Panel, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let folder: SharedString = self.folder.and_then(|id| self.folders.iter().find(|(known, _)| *known == id)).map(|(_, name)| name.clone()).unwrap_or_default();
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let chip = |id: SharedString, text: SharedString, on: bool| Button::new(id).xsmall().selected(on).when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(text);
        let scopes = h_flex()
            .gap_1()
            .child(div().id("forge-scope-global").test_support().child(
                chip("forge-scope-global-button".into(), t("Forge.settingsScopeGlobal"), !panel.for_folder).on_click(cx.listener(|this, _, window, cx| this.set_scope(false, window, cx))),
            ))
            .when(self.folder.is_some(), |scopes| {
                scopes.child(div().id("forge-scope-folder").test_support().child(
                    chip("forge-scope-folder-button".into(), folder.clone(), panel.for_folder).on_click(cx.listener(|this, _, window, cx| this.set_scope(true, window, cx))),
                ))
            });
        let sources = panel.for_folder.then(|| {
            v_flex()
                .gap_1()
                .child(label(t("Forge.settingsSource")))
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().id("forge-source-global").test_support().child(
                            chip("forge-source-global-button".into(), t("Forge.settingsSourceGlobal"), !panel.own).on_click(cx.listener(|this, _, window, cx| this.set_own(false, window, cx))),
                        ))
                        .child(div().id("forge-source-custom").test_support().child(
                            chip("forge-source-custom-button".into(), t("Forge.settingsSourceCustom"), panel.own).on_click(cx.listener(|this, _, window, cx| this.set_own(true, window, cx))),
                        )),
                )
                .child(div().text_xs().text_color(muted).child(t(if panel.own { "Forge.settingsSourceCustomHint" } else { "Forge.settingsSourceGlobalFollow" })))
        });
        // What is set, for a scope that has settings of its own.
        let fields = (!panel.for_folder || panel.own).then(|| {
            let defaults = [(false, "forge-default-issue", "Forge.settingsIssueDefault", "Forge.settingsIssueDefaultHint", panel.issue), (true, "forge-default-change", "Forge.settingsPrDefault", "Forge.settingsPrDefaultHint", panel.change)]
                .map(|(change, id, title, hint, chosen)| {
                    let chips = ways(change).iter().enumerate().map(|(index, (way, name, _))| {
                        let way = *way;
                        div().id((id, index)).test_support().child(
                            chip(SharedString::from(format!("{id}-button-{index}")), t(name), way == chosen).on_click(cx.listener(move |this, _, _, cx| this.set_default_way(change, way, cx))),
                        )
                    });
                    v_flex().gap_1().child(label(t(title))).child(h_flex().gap_1().children(chips)).child(div().text_xs().text_color(muted).child(t(hint)))
                });
            let whose = PROMPTS_OF.iter().enumerate().map(|(index, (of, name))| {
                let of = *of;
                // One that has words says so, whichever is in the box.
                let has = panel.prompts.get(of).is_some_and(|words| !words.trim().is_empty()) && panel.prompt_of != of;
                let name: SharedString = if has { format!("{} •", self.catalog.t(name)).into() } else { t(name) };
                div().id(("forge-prompt-of", index)).test_support().child(
                    chip(SharedString::from(format!("forge-prompt-of-button-{index}")), name, panel.prompt_of == of).on_click(cx.listener(move |this, _, window, cx| this.show_prompt(of, window, cx))),
                )
            });
            v_flex()
                .gap_2()
                .children(defaults)
                .child(
                    h_flex()
                        .id("forge-default-writeback")
                        .test_support()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_default_writeback(cx)))
                        .child(div().flex_none().child(if panel.writeback { "☑" } else { "☐" }))
                        .child(t("Forge.settingsWritebackDefault")),
                )
                .child(div().text_xs().text_color(muted).child(t("Forge.settingsWritebackDefaultHint")))
                .child(div().pt_2().text_xs().text_color(muted).child(t("Forge.settingsPromptsIntro")))
                .child(label(t("Forge.settingsPromptsLabel")))
                .child(h_flex().flex_wrap().gap_1().children(whose))
                .child(div().id("forge-standing").test_support().child(Textarea::new(&self.standing)))
                .child(div().text_xs().text_color(muted).child(t(if panel.prompt_of == PROMPTS_OF[0].0 { "Forge.settingsPromptAllHint" } else { "Forge.settingsPromptScenarioHint" })))
        });
        // What is set scrolls; storing it and leaving it stay in sight.
        let set = v_flex()
            .id("forge-panel-fields")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .gap_2()
            .child(label(t("Forge.settingsScope")))
            .child(scopes)
            .when(!panel.for_folder, |form| form.child(div().text_xs().text_color(muted).child(t("Forge.settingsScopeGlobalHint"))))
            .children(sources)
            .children(fields);
        v_flex()
            .id("forge-panel")
            .test_support()
            .flex_none()
            .w(px(560.))
            .h_full()
            .pl_3()
            .gap_2()
            .border_l_1()
            .border_color(theme.border)
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(t("Forge.settingsTitle")))
            .child(div().text_xs().text_color(muted).child(self.catalog.tf("Forge.settingsDescription", &[("folder", folder.to_string().into())])))
            .child(set)
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .child(div().id("forge-settings-save").test_support().child(
                        Button::new("forge-settings-save-button").primary().small().label(t("Forge.save")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.save_settings(cx))),
                    ))
                    .child(div().id("forge-settings-cancel").test_support().child(
                        Button::new("forge-settings-cancel-button").ghost().small().label(t("Forge.cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.leave_settings(cx))),
                    )),
            )
    }

    fn render_draft(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let repo = self.remote.as_ref().map(|remote| remote.owner_repo.clone()).unwrap_or_default();
        v_flex()
            .flex_none()
            .w(px(560.))
            .h_full()
            .pl_3()
            .gap_2()
            .border_l_1()
            .border_color(theme.border)
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(t("Forge.newIssueTitle")))
            .child(div().text_xs().text_color(muted).child(self.catalog.tf("Forge.newIssueDescription", &[("repo", repo.as_str().into())])))
            .child(div().text_xs().text_color(muted).child(t("Forge.newIssueTitleLabel")))
            .child(div().id("forge-issue-title").test_support().child(Input::new(&self.title).small()))
            .child(div().text_xs().text_color(muted).child(t("Forge.newIssueBodyLabel")))
            .child(div().id("forge-issue-body").test_support().child(Textarea::new(&self.body)))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().id("forge-issue-create").test_support().child(
                        Button::new("forge-issue-create-button")
                            .primary()
                            .small()
                            .label(t(if self.busy { "Forge.newIssueCreating" } else { "Forge.newIssueSubmit" }))
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.create(cx))),
                    ))
                    .child(div().id("forge-issue-cancel").test_support().child(
                        Button::new("forge-issue-cancel-button").ghost().small().label(t("Forge.cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.leave_draft(cx))),
                    )),
            )
    }
}

impl Render for ForgeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let supported = self.remote.as_ref().is_some_and(|remote| remote.supported);
        let folders = self.folders.iter().enumerate().map(|(index, (id, name))| {
            let (id, chosen) = (*id, self.folder == Some(*id));
            div().id(("forge-folder", index)).test_support().child(
                Button::new(("forge-folder-button", index))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.outline())
                    .when(!chosen, |button| button.ghost())
                    .label(name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_folder(id, cx))),
            )
        });
        let head = h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_none().text_sm().font_weight(FontWeight::BOLD).child(t("Forge.title")))
            .child(h_flex().flex_1().min_w_0().flex_wrap().gap_1().children(folders))
            .when(supported, |head| {
                head.child(div().id("forge-new").test_support().child(
                    Button::new("forge-new-button").outline().xsmall().label(t("Forge.newIssue")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.draft(window, cx))),
                ))
            })
            .when(supported, |head| {
                head.child(div().id("forge-settings").test_support().child(
                    Button::new("forge-settings-button").ghost().xsmall().label(t("Forge.settingsTitle")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                ))
            })
            .child(div().id("forge-refresh").test_support().child(
                Button::new("forge-refresh-button").ghost().xsmall().label(t("Forge.refresh")).disabled(self.loading).on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            ))
            .child(div().id("forge-close").test_support().child(Button::new("forge-close-button").ghost().xsmall().label("✕").on_click(cx.listener(|_, _, _, cx| cx.emit(ForgeEvent::Closed)))));

        // Which repository it is, or why there is none to show.
        let about: AnyElement = match (&self.remote, self.looked, self.folder) {
            (_, _, None) => div().text_sm().text_color(muted).child(t("Forge.pickFolder")).into_any_element(),
            (_, false, _) => div().text_xs().text_color(muted).child(t("Forge.commentsLoading")).into_any_element(),
            (None, true, _) if self.failure.is_none() => div().text_sm().text_color(muted).child(t("Forge.noRemote")).into_any_element(),
            (None, true, _) => div().into_any_element(),
            (Some(remote), true, _) if !remote.supported => {
                div().text_sm().text_color(muted).child(self.catalog.tf("Forge.errors.unsupportedHost", &[("host", remote.server_host.as_str().into())])).into_any_element()
            }
            (Some(remote), true, _) => {
                let url = remote.remote_url.trim_end_matches(".git").to_string();
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(div().font_family(cx.theme().mono_font_family.clone()).child(SharedString::from(remote.owner_repo.clone())))
                    .child(SharedString::from(format!("{} · {}", remote.provider.display_name(), remote.server_host)))
                    .when(url.starts_with("http"), |about| about.child(Button::new("forge-open-repo").ghost().xsmall().label(t("Forge.openRepo")).on_click(move |_, _, cx| cx.open_url(&url))))
                    .into_any_element()
            }
        };

        // The tabs, each with how many it holds where the forge says.
        let changes = match self.remote.as_ref().map(|remote| remote.provider) {
            Some(ForgeProvider::GitLab) => "Forge.tabMrs",
            _ => "Forge.tabPrs",
        };
        let (here, there) = self.counts();
        let tabs = [(ForgeTab::Issues, "Forge.tabIssues", "forge-tab-issues"), (ForgeTab::Prs, changes, "forge-tab-prs")].map(|(tab, label, id)| {
            let chosen = self.tab == tab;
            let count = if chosen { here } else { there };
            let label: SharedString = match count {
                Some(count) => format!("{} {count}", self.catalog.t(label)).into(),
                None => t(label),
            };
            div().id(id).test_support().child(
                Button::new(SharedString::from(format!("{id}-button")))
                    .small()
                    .selected(chosen)
                    .when(chosen, |button| button.outline())
                    .when(!chosen, |button| button.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx))),
            )
        });
        let states = Which::ALL.map(|which| {
            let chosen = self.which == which;
            div().id(SharedString::from(format!("forge-state-{}", which.key()))).test_support().child(
                Button::new(SharedString::from(format!("forge-state-button-{}", which.key())))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.outline())
                    .when(!chosen, |button| button.ghost())
                    .label(t(which.label()))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_which(which, cx))),
            )
        });
        let view = cx.entity().downgrade();
        let sort_now = SORTS.iter().find(|(sort, _)| *sort == self.sort).map_or("Forge.sortBy", |(_, label)| label);
        let (sorts, current): (Vec<(ForgeSort, SharedString)>, ForgeSort) = (SORTS.iter().map(|(sort, label)| (*sort, t(label))).collect(), self.sort);
        let sort = Button::new("forge-sort-button").ghost().xsmall().label(format!("{}: {}", self.catalog.t("Forge.sortBy"), self.catalog.t(sort_now))).dropdown_menu(move |mut menu, _, _| {
            for (sort, label) in &sorts {
                let (view, sort) = (view.clone(), *sort);
                menu = menu.item(PopupMenuItem::new(label.clone()).checked(sort == current).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.set_sort(sort, cx));
                }));
            }
            menu
        });
        // By label: the repository's own, each ticked while the list is narrowed by it.
        let (label_view, known, chosen_labels) = (cx.entity().downgrade(), self.known.clone().unwrap_or_default(), self.labels.clone());
        let (clear, none) = (t("Forge.clearLabels"), t("Forge.noLabels"));
        let labels_label: SharedString = match self.labels.len() {
            0 => t("Forge.labelsFilter"),
            many => format!("{} {many}", self.catalog.t("Forge.labelsFilter")).into(),
        };
        let labels = Button::new("forge-labels-button").ghost().xsmall().selected(!self.labels.is_empty()).label(labels_label).dropdown_menu(move |mut menu, _, _| {
            if known.is_empty() {
                return menu.item(PopupMenuItem::new(none.clone()).disabled(true));
            }
            for label in &known {
                let (view, name) = (label_view.clone(), label.name.clone());
                menu = menu.item(PopupMenuItem::new(SharedString::from(label.name.clone())).checked(chosen_labels.contains(&label.name)).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.toggle_label(name.clone(), cx));
                }));
            }
            if !chosen_labels.is_empty() {
                let view = label_view.clone();
                menu = menu.separator().item(PopupMenuItem::new(clear.clone()).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.clear_labels(cx));
                }));
            }
            menu
        });
        let filters = h_flex()
            .gap_2()
            .items_center()
            .children(tabs)
            .child(div().w_2())
            .children(states)
            .child(div().id("forge-mine").test_support().child(
                Button::new("forge-mine-button")
                    .xsmall()
                    .selected(self.mine)
                    .when(self.mine, |button| button.outline())
                    .when(!self.mine, |button| button.ghost())
                    .label(t("Forge.assignedMe"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_mine(cx))),
            ))
            .child(labels)
            .child(div().id("forge-search").test_support().flex_1().min_w_0().child(Input::new(&self.search).small()))
            .child(sort);

        // What went wrong, and for a host without an account, the way to add one.
        let failure = self.failure.as_ref().map(|failure| {
            h_flex()
                .gap_2()
                .items_center()
                .child(div().id("forge-failure").test_support().flex_1().min_w_0().text_sm().text_color(danger).child(SharedString::from(failure.words(&self.catalog))))
                .when(failure.wants_account(), |row| {
                    row.child(div().id("forge-add-account").test_support().child(
                        Button::new("forge-add-account-button").outline().small().label(t("Forge.addAccount")).on_click(cx.listener(|_, _, _, cx| cx.emit(ForgeEvent::Accounts))),
                    ))
                })
        });
        let said = self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { danger } else { cx.theme().success }).child(said));
        let beside: Option<AnyElement> = match (&self.panel, &self.opened, self.drafting) {
            (Some(panel), _, _) => Some(self.render_panel(panel, cx).into_any_element()),
            (_, _, true) => Some(self.render_draft(cx).into_any_element()),
            (_, Some(opened), _) => Some(self.render_item(opened, cx).into_any_element()),
            _ => None,
        };
        let list = supported.then(|| self.render_rows(cx).into_any_element());
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .child(head)
            .child(about)
            .when(supported, |page| page.child(filters))
            .children(failure)
            .children(said)
            .child(h_flex().flex_1().min_h_0().w_full().items_stretch().gap_3().children(list).children(beside))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use codeg_lib::forge::ForgeIssueRow;

    use super::{label_colour, moment, state_label, Failure, Which, NO_ACCOUNT, SORTS};

    fn row(state: &str, draft: bool) -> ForgeIssueRow {
        ForgeIssueRow {
            number: 1,
            title: "t".into(),
            body: None,
            state: state.into(),
            draft,
            labels: Vec::new(),
            author: None,
            author_avatar: None,
            updated_at: None,
            html_url: String::new(),
            is_pr: true,
            comments: 0,
        }
    }

    #[test]
    fn a_refusal_is_said_in_the_pages_language_where_the_catalog_has_the_words() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        let params: BTreeMap<String, String> = [("host", "git.example.com"), ("provider", "Gitea")].map(|(name, value)| (name.to_string(), value.to_string())).into();
        let missing = Failure { said: "no account configured for git.example.com".into(), key: Some(NO_ACCOUNT.into()), params };
        let words = missing.words(&catalog);
        assert!(words.contains("git.example.com") && words.contains("Gitea") && words.contains("版本控制"), "{words}");
        assert!(missing.wants_account());
        // An entry the catalog does not have, or none named: the core's own words.
        let other = Failure { said: "rate limited".into(), key: Some("Forge.errors.noSuchEntry".into()), params: BTreeMap::new() };
        assert_eq!(other.words(&catalog), "rate limited");
        assert_eq!(Failure::plainly("x").words(&catalog), "x");
        assert!(!other.wants_account() && !Failure::plainly("x").wants_account());
    }

    #[test]
    fn an_items_state_and_a_labels_colour() {
        assert_eq!(state_label(&row("open", false)), "Forge.stateOpen");
        assert_eq!(state_label(&row("open", true)), "Forge.stateDraft");
        assert_eq!(state_label(&row("closed", true)), "Forge.stateClosed");
        assert_eq!(state_label(&row("merged", false)), "Forge.stateMerged");
        assert!(label_colour(Some("#d73a4a")).is_some() && label_colour(Some("d73a4a")).is_some());
        for not_one in [None, Some(""), Some("#fff"), Some("#gggggg"), Some("red")] {
            assert!(label_colour(not_one).is_none(), "{not_one:?}");
        }
        assert_eq!(moment("not a time"), "not a time");
        assert_eq!(moment("2026-09-01T00:00:00Z").len(), "2026-09-01 00:00".len());
    }

    #[test]
    fn the_words_for_the_filters_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for which in Which::ALL {
            assert!(catalog.has(which.label()), "{which:?}");
        }
        for (_, label) in SORTS {
            assert!(catalog.has(label), "{label}");
        }
        assert_eq!(Which::ALL.map(Which::key), ["open", "closed", "all"]);
    }
}
