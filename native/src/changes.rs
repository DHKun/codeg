//! What has changed in a folder's working tree since its last commit: the
//! list of files as git reports them, and the change to the one picked.
//!
//! This is for looking at what an agent did, and then keeping it or not:
//! the files ticked can be committed with a message, and a file can be put
//! back to what the last commit has, after its row has asked.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::{Core, GitError};
use crate::i18n::Catalog;

/// A file that is new to git has no change to show, so its content is
/// shown instead, up to this much of it.
const NEW_FILE_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// `diff --git`, `index`, `---`, `+++`: which file, not what changed.
    Meta,
    /// `@@ -1,4 +1,6 @@`: where in the file.
    Hunk,
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiffRow {
    pub kind: LineKind,
    pub text: SharedString,
}

/// A unified diff, as `git diff` prints it, line by line.
pub fn parse_diff(text: &str) -> Vec<DiffRow> {
    let mut in_hunk = false;
    text.lines()
        .map(|line| {
            let kind = if line.starts_with("diff --git") {
                in_hunk = false;
                LineKind::Meta
            } else if line.starts_with("@@") {
                in_hunk = true;
                LineKind::Hunk
            } else if !in_hunk {
                // Before the first hunk of a file, `---` and `+++` name it.
                LineKind::Meta
            } else if line.starts_with('+') {
                LineKind::Added
            } else if line.starts_with('-') {
                LineKind::Removed
            } else {
                LineKind::Context
            };
            DiffRow { kind, text: line.to_string().into() }
        })
        .collect()
}

/// The content of a file git does not know yet, as lines that are all new.
pub fn new_file_rows(content: &str) -> Vec<DiffRow> {
    content.lines().map(|line| DiffRow { kind: LineKind::Added, text: format!("+{line}").into() }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Git's two-letter status, trimmed: `M`, `A`, `D`, `??`, …
    pub status: String,
    pub file: String,
}

impl Change {
    pub fn untracked(&self) -> bool {
        self.status == "??"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    /// No folder to look at.
    Empty,
    Loading,
    NotARepository,
    Failed(String),
    Ready,
}

pub struct ChangesView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    root: Option<String>,
    /// The folder's id in Codeg, passed along with a commit so that whoever
    /// follows the folder hears of it.
    folder_id: Option<i32>,
    state: State,
    changes: Vec<Change>,
    selected: Option<usize>,
    diff: Vec<DiffRow>,
    /// Counts the loads asked for, so that an answer that comes back after
    /// a later one was asked for is dropped.
    asked: u64,
    /// Files left out of the next commit. Everything else that changed goes in.
    left_out: HashSet<String>,
    message: Entity<TextareaState>,
    committing: bool,
    /// How the last commit or rollback went, to say so under the list.
    outcome: Option<(bool, SharedString)>,
    /// The file whose row asks whether its changes are really to be thrown away.
    rolling_back: Option<String>,
    /// The message box is emptied at the next frame: that takes the window.
    clear_message: bool,
    files_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    /// The branch checked out (`None` on a detached head, and before it
    /// is known), and the repository's local branches.
    branch: Option<String>,
    branches: Vec<String>,
    /// What is going on with the remote, while it is.
    remote: Option<Remote>,
    /// How the last thing done to a branch or a remote went.
    said: Option<(bool, SharedString)>,
    /// The box a new branch is named in, and whether it is shown.
    branch_name: Entity<InputState>,
    naming_branch: bool,
}

/// Something done with the repository's remote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remote {
    Fetch,
    Pull,
    Push,
}

impl ChangesView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6));
        let branch_name =
            cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Folder.branchDropdown.dialogs.branchNamePlaceholder")));
        cx.subscribe_in(&branch_name, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let name = this.branch_name.read(cx).value().to_string();
                this.branch_name.update(cx, |state, cx| state.set_value("", window, cx));
                this.create_branch(name, cx);
            }
        })
        .detach();
        Self {
            core,
            catalog,
            root: None,
            folder_id: None,
            state: State::Empty,
            changes: Vec::new(),
            selected: None,
            diff: Vec::new(),
            asked: 0,
            left_out: HashSet::new(),
            message,
            committing: false,
            outcome: None,
            branch: None,
            branches: Vec::new(),
            remote: None,
            said: None,
            branch_name,
            naming_branch: false,
            rolling_back: None,
            clear_message: false,
            files_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    /// Look at another folder (or none).
    pub fn set_root(&mut self, root: Option<String>, folder_id: Option<i32>, cx: &mut Context<Self>) {
        self.folder_id = folder_id;
        if self.root != root {
            self.root = root;
            self.left_out.clear();
            self.outcome = None;
            self.said = None;
            self.branch = None;
            self.branches.clear();
            self.naming_branch = false;
            self.rolling_back = None;
            self.selected = None;
            self.diff.clear();
            self.changes.clear();
            self.refresh(cx);
        }
    }

    pub fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn diff_rows(&self) -> &[DiffRow] {
        &self.diff
    }

    pub fn is_loading(&self) -> bool {
        self.state == State::Loading
    }

    pub fn is_repository(&self) -> bool {
        self.state != State::NotARepository
    }

    /// Ask git again. The file that was picked stays picked if it is still
    /// among the changes.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            self.state = State::Empty;
            cx.notify();
            return;
        };
        if self.changes.is_empty() {
            self.state = State::Loading;
        }
        self.asked += 1;
        let (asked, core) = (self.asked, self.core.clone());
        let picked = self.selected.and_then(|index| self.changes.get(index)).map(|change| change.file.clone());
        cx.spawn(async move |this, cx| {
            let listed = core.spawn({
                let core = core.clone();
                async move {
                    let changes = core.git_changes(root.clone()).await;
                    // Its branches too, where it is a repository at all.
                    let branches = match &changes {
                        Ok(_) => core.git_branches(root).await.ok(),
                        Err(_) => None,
                    };
                    (changes, branches)
                }
            });
            let (result, branches) = match listed.await {
                Ok(listed) => listed,
                Err(error) => (Err(GitError::Other(error.to_string())), None),
            };
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                if let Some((branch, all)) = branches {
                    this.branch = branch;
                    this.branches = all;
                }
                match result {
                    Ok(changes) => {
                        this.changes = changes.into_iter().map(|(status, file)| Change { status, file }).collect();
                        this.state = State::Ready;
                        let again = picked.and_then(|file| this.changes.iter().position(|change| change.file == file));
                        match again.or(if this.changes.is_empty() { None } else { Some(0) }) {
                            Some(index) => this.select(index, cx),
                            None => {
                                this.selected = None;
                                this.diff.clear();
                            }
                        }
                    }
                    Err(GitError::NotARepository) => {
                        this.changes.clear();
                        this.diff.clear();
                        this.selected = None;
                        this.state = State::NotARepository;
                    }
                    Err(GitError::Other(error)) => this.state = State::Failed(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Show the change to the file at `index`.
    pub fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(change), Some(root)) = (self.changes.get(index).cloned(), self.root.clone()) else { return };
        self.selected = Some(index);
        self.asked += 1;
        let (asked, core) = (self.asked, self.core.clone());
        cx.spawn(async move |this, cx| {
            let loaded = core.spawn({
                let core = core.clone();
                async move {
                    if change.untracked() {
                        // Nothing to compare with: the file itself is the change.
                        let path = std::path::Path::new(&root).join(&change.file);
                        let size = tokio::fs::metadata(&path).await.map(|meta| meta.len()).unwrap_or(0);
                        if size > NEW_FILE_BYTES {
                            return Ok(vec![DiffRow { kind: LineKind::Meta, text: format!("{} ({size} bytes)", change.file).into() }]);
                        }
                        let bytes = tokio::fs::read(&path).await.map_err(|error| error.to_string())?;
                        Ok(new_file_rows(&String::from_utf8_lossy(&bytes)))
                    } else {
                        core.git_diff(root, change.file.clone()).await.map(|text| parse_diff(&text))
                    }
                }
            });
            let rows = match loaded.await {
                Ok(Ok(rows)) => rows,
                Ok(Err(error)) => vec![DiffRow { kind: LineKind::Meta, text: error.into() }],
                Err(error) => vec![DiffRow { kind: LineKind::Meta, text: error.to_string().into() }],
            };
            let _ = this.update(cx, |this, cx| {
                if this.asked == asked {
                    this.diff = rows;
                    this.diff_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ---- branches and the remote -------------------------------------------

    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    pub fn branches(&self) -> &[String] {
        &self.branches
    }

    /// What is going on with the remote right now.
    pub fn remote_busy(&self) -> Option<Remote> {
        self.remote
    }

    /// How the last thing done to a branch or the remote went: whether it
    /// went well, and what there is to say.
    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(fine, text)| (*fine, text.to_string()))
    }

    /// Run something against the repository and say how it went.
    fn act<F>(&mut self, cx: &mut Context<Self>, remote: Option<Remote>, run: impl FnOnce(Arc<Core>, String) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<Option<String>, String>> + Send + 'static,
    {
        let Some(root) = self.root.clone() else { return };
        if self.remote.is_some() {
            return;
        }
        self.remote = remote;
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn(run(core.clone(), root));
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.remote = None;
                this.said = match result {
                    Ok(Some(text)) => Some((true, text.into())),
                    Ok(None) => None,
                    // git's own words: what it would have printed.
                    Err(error) => Some((false, error.into())),
                };
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Check out another of the repository's branches.
    pub fn checkout(&mut self, branch: String, cx: &mut Context<Self>) {
        if self.branch.as_deref() != Some(branch.as_str()) {
            self.act(cx, None, move |core, root| async move { core.git_checkout(root, branch).await.map(|_| None) });
        }
    }

    /// Show the box a new branch is named in, or put it away.
    pub fn name_branch(&mut self, naming: bool, cx: &mut Context<Self>) {
        self.naming_branch = naming;
        cx.notify();
    }

    /// Make a branch of this name from what is checked out, and check it out.
    pub fn create_branch(&mut self, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        self.naming_branch = false;
        if !name.is_empty() {
            self.act(cx, None, move |core, root| async move { core.git_new_branch(root, name).await.map(|_| None) });
        }
        cx.notify();
    }

    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        self.act(cx, Some(Remote::Fetch), |core, root| async move { core.git_fetch(root).await.map(|_| None) });
    }

    /// Bring the branch up to what it tracks.
    pub fn pull(&mut self, cx: &mut Context<Self>) {
        let catalog = self.catalog.clone();
        let said = move |files: usize, conflicts: Vec<String>| match conflicts.is_empty() {
            true => Ok(Some(catalog.tf("Folder.branchDropdown.toasts.updatedFiles", &[("count", files.into())]))),
            // Left for the user to settle: say which files.
            false => Err(conflicts.join(", ")),
        };
        // The catalog is not for another thread: the words are made back here.
        let Some(root) = self.root.clone() else { return };
        if self.remote.is_some() {
            return;
        }
        self.remote = Some(Remote::Pull);
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let core = core.clone();
                async move { core.git_pull(root).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.remote = None;
                this.said = match result.and_then(|(files, conflicts)| said(files, conflicts)) {
                    Ok(text) => text.map(|text| (true, text.into())),
                    Err(error) => Some((false, error.into())),
                };
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Push the branch to what it tracks, setting that up on a first push.
    pub fn push(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        if self.remote.is_some() {
            return;
        }
        self.remote = Some(Remote::Push);
        self.said = None;
        let (core, folder) = (self.core.clone(), self.folder_id);
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let core = core.clone();
                async move { core.git_push(root, folder).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.remote = None;
                let count = |commits: usize| [("count", crate::i18n::Arg::from(commits))];
                this.said = Some(match result {
                    Ok((0, false)) => (true, this.catalog.t("Folder.branchDropdown.toasts.noCommitsToPush").into()),
                    Ok((0, true)) => (true, this.catalog.t("Folder.branchDropdown.toasts.upstreamSet").into()),
                    Ok((commits, true)) => (true, this.catalog.tf("Folder.branchDropdown.toasts.upstreamSetAndPushed", &count(commits)).into()),
                    Ok((commits, false)) => (true, this.catalog.tf("Folder.branchDropdown.toasts.pushedCommits", &count(commits)).into()),
                    Err(error) => (false, error.into()),
                });
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The line under the header: the branch, and what can be done with the remote.
    fn render_branch_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let view = cx.entity().downgrade();
        let (current, branches) = (self.branch.clone(), self.branches.clone());
        let new_branch = t("Folder.branchDropdown.newBranch");
        let label: SharedString = match &self.branch {
            Some(branch) => format!("⎇ {branch}").into(),
            None => t("Folder.branchDropdown.noBranch"),
        };
        let branch = Button::new("branch-button").ghost().xsmall().label(label).dropdown_menu(move |mut menu, _, _| {
            for name in &branches {
                let (view, branch) = (view.clone(), name.clone());
                menu = menu.item(PopupMenuItem::new(name.clone()).checked(current.as_deref() == Some(name.as_str())).on_click(
                    move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.checkout(branch.clone(), cx));
                    },
                ));
            }
            let view = view.clone();
            menu.separator()
                .item(PopupMenuItem::new(new_branch.clone()).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.name_branch(true, cx));
                }))
                .max_h(px(420.))
                .scrollable(true)
        });
        let busy = self.remote;
        let remote = |id: &'static str, op: Remote, label: SharedString| {
            div().id(id).test_support().child(
                Button::new(SharedString::from(format!("{id}-button")))
                    .ghost()
                    .xsmall()
                    .loading(busy == Some(op))
                    .label(label),
            )
        };
        let naming = self.naming_branch.then(|| {
            h_flex()
                .gap_2()
                .child(div().id("branch-name").test_support().w(px(200.)).child(Input::new(&self.branch_name).small()))
                .child(
                    Button::new("branch-name-cancel")
                        .ghost()
                        .xsmall()
                        .label(t("AcpAgentSettings.actions.cancel"))
                        .on_click(cx.listener(|this, _, _, cx| this.name_branch(false, cx))),
                )
        });
        v_flex()
            .flex_none()
            .px_3()
            .py_1()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("branch").test_support().child(branch))
                    .child(div().flex_1())
                    .child(remote("git-fetch", Remote::Fetch, t("Folder.branchDropdown.fetchRemoteBranches")).on_click(cx.listener(|this, _, _, cx| this.fetch(cx))))
                    .child(remote("git-pull", Remote::Pull, t("Folder.branchDropdown.pullCode")).on_click(cx.listener(|this, _, _, cx| this.pull(cx))))
                    .child(remote("git-push", Remote::Push, t("Folder.branchDropdown.pushBranch")).on_click(cx.listener(|this, _, _, cx| this.push(cx)))),
            )
            .children(naming)
            .children(self.said.clone().map(|(fine, text)| {
                div().text_xs().text_color(if fine { theme.muted_foreground } else { theme.danger }).child(crate::conversation::clip(&text, 4))
            }))
            .into_any_element()
    }

    /// How the last commit or rollback went, if it has anything to say.
    pub fn outcome(&self) -> Option<String> {
        self.outcome.as_ref().map(|(_, text)| text.to_string())
    }

    /// The files that would go into a commit now.
    pub fn files_to_commit(&self) -> Vec<String> {
        self.changes.iter().map(|change| change.file.clone()).filter(|file| !self.left_out.contains(file)).collect()
    }

    /// Take the file at `index` out of the next commit, or put it back in.
    pub fn toggle_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(change) = self.changes.get(index) {
            if !self.left_out.remove(&change.file) {
                self.left_out.insert(change.file.clone());
            }
            cx.notify();
        }
    }

    /// Commit the files that are ticked, with what is in the message box.
    fn commit(&mut self, cx: &mut Context<Self>) {
        let message = self.message.read(cx).value().trim().to_string();
        let files = self.files_to_commit();
        let Some(root) = self.root.clone() else { return };
        if message.is_empty() || files.is_empty() || self.committing {
            return;
        }
        self.committing = true;
        self.outcome = None;
        let (core, folder_id) = (self.core.clone(), self.folder_id);
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let core = core.clone();
                async move { core.git_commit(root, folder_id, message, files).await }
            });
            let result = match done.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                this.committing = false;
                match result {
                    Ok(count) => {
                        tracing::info!("[native] committed {count} file(s)");
                        this.outcome = Some((true, format!("✓ {count}").into()));
                        this.clear_message = true;
                        this.refresh(cx);
                    }
                    Err(error) => {
                        tracing::warn!("[native] the commit failed");
                        this.outcome = Some((false, error.into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Have a file's row ask whether its changes are really to be thrown away.
    pub fn ask_rollback(&mut self, file: String, cx: &mut Context<Self>) {
        self.rolling_back = Some(file);
        cx.notify();
    }

    /// Put a file back to what the last commit has.
    fn rollback(&mut self, file: String, cx: &mut Context<Self>) {
        self.rolling_back = None;
        let Some(root) = self.root.clone() else { return };
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let core = core.clone();
                async move { core.git_rollback(root, file).await }
            });
            let result = match done.await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.outcome = Some((false, error.into()));
                }
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn render_files(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        range
            .filter_map(|index| {
                let change = self.changes.get(index)?;
                let colour = match change.status.chars().next() {
                    Some('?') | Some('A') => theme.success,
                    Some('D') => theme.danger,
                    _ => theme.warning,
                };
                let (folder, name) = match change.file.trim_end_matches('/').rsplit_once('/') {
                    Some((folder, name)) => (Some(folder.to_string()), name.to_string()),
                    None => (None, change.file.clone()),
                };
                let ticked = !self.left_out.contains(&change.file);
                let file = change.file.clone();
                let row = h_flex()
                    .h(px(26.))
                    .w_full()
                    .pl_1()
                    .pr_3()
                    .gap_1()
                    .items_center()
                    .text_sm()
                    .when(self.selected == Some(index), |row| row.bg(theme.accent))
                    .hover(|style| style.bg(theme.accent))
                    .child(
                        div().id(SharedString::from(format!("change-tick-{index}"))).test_support().flex_none().child(
                            Button::new(("change-tick", index))
                                .ghost()
                                .xsmall()
                                .label(if ticked { "☑" } else { "☐" })
                                .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(index, cx))),
                        ),
                    );
                // Asked whether to throw the file's changes away.
                if self.rolling_back.as_deref() == Some(change.file.as_str()) {
                    let confirmed = file.clone();
                    return Some(
                        row.child(div().flex_1().min_w_0().truncate().child(name))
                            .child(
                                div().id(SharedString::from(format!("rollback-confirm-{index}"))).test_support().flex_none().child(
                                    Button::new(("rollback-confirm", index))
                                        .danger()
                                        .xsmall()
                                        .label(self.catalog.t("Folder.gitChangesTab.actions.rollback"))
                                        .on_click(cx.listener(move |this, _, _, cx| this.rollback(confirmed.clone(), cx))),
                                ),
                            )
                            .child(
                                Button::new(("rollback-cancel", index))
                                    .ghost()
                                    .xsmall()
                                    .label(self.catalog.t("Folder.sidebar.folderHeaderMenu.setAliasCancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rolling_back = None;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                let tracked = !change.untracked();
                let rollback = self.catalog.t("Folder.gitChangesTab.actions.rollback");
                let view = cx.entity().downgrade();
                let row = row.child(
                        h_flex()
                            .id(("change", index))
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_2()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
                            .child(div().flex_none().w_5().font_family(theme.mono_font_family.clone()).text_xs().text_color(colour).child(change.status.clone()))
                            .child(div().flex_none().child(name))
                            .children(folder.map(|folder| {
                                div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(folder)
                            })),
                    );
                // Only a file git knows can be put back to what it was.
                if !tracked {
                    return Some(row.into_any_element());
                }
                Some(
                    row.context_menu(move |menu, _, _| {
                        let (view, file) = (view.clone(), file.clone());
                        menu.item(PopupMenuItem::new(rollback.clone()).on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| this.ask_rollback(file.clone(), cx));
                        }))
                    })
                    .into_any_element(),
                )
            })
            .collect()
    }

    fn render_diff(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let line_height = crate::fonts::code_line_height(cx);
        let theme = cx.theme();
        range
            .filter_map(|index| {
                let row = self.diff.get(index)?;
                let (colour, tint) = match row.kind {
                    LineKind::Meta => (theme.muted_foreground, None),
                    LineKind::Hunk => (theme.primary, None),
                    LineKind::Context => (theme.foreground, None),
                    LineKind::Added => (theme.success, Some(theme.success.opacity(0.12))),
                    LineKind::Removed => (theme.danger, Some(theme.danger.opacity(0.12))),
                };
                Some(
                    div()
                        .h(line_height)
                        .w_full()
                        .px_3()
                        .whitespace_nowrap()
                        .when_some(tint, |row, tint| row.bg(tint))
                        .text_color(colour)
                        .child(row.text.clone())
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn notice(&self, text: impl Into<SharedString>, cx: &mut Context<Self>) -> AnyElement {
        div().flex_1().p_4().text_sm().text_color(cx.theme().muted_foreground).child(text.into()).into_any_element()
    }
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.clear_message) {
            self.message.update(cx, |state, cx| state.set_value("", window, cx));
        }
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let header = h_flex()
            .flex_none()
            .h_9()
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().text_sm().font_weight(FontWeight::MEDIUM).child(format!(
                "{} · {}",
                t("Folder.auxPanel.tabs.changes"),
                self.changes.len()
            )))
            .child(
                div().id("changes-refresh").test_support().child(
                    Button::new("changes-refresh-button")
                        .ghost()
                        .xsmall()
                        .label(t("Folder.gitChangesTab.actions.refresh"))
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                ),
            );
        let body = match &self.state {
            State::Empty => self.notice(t("Folder.terminal.openFolderFirst"), cx),
            State::Loading => self.notice(t("SystemSettings.loading"), cx),
            State::NotARepository => self.notice(t("Folder.gitChangesTab.notAGitRepoTitle"), cx),
            State::Failed(error) => self.notice(error.clone(), cx),
            State::Ready if self.changes.is_empty() => self.notice(t("Folder.gitChangesTab.noChanges"), cx),
            State::Ready => {
                // The files take what they need, up to a third; the change gets the rest.
                let files_height = px((self.changes.len() as f32 * 26.).min(220.));
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list("changed-files", self.changes.len(), cx.processor(Self::render_files))
                            .track_scroll(&self.files_scroll)
                            .flex_none()
                            .h(files_height)
                            .border_b_1()
                            .border_color(cx.theme().border),
                    )
                    .child(
                        uniform_list("change", self.diff.len(), cx.processor(Self::render_diff))
                            .track_scroll(&self.diff_scroll)
                            .flex_1()
                            .min_h_0()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(cx.theme().mono_font_size),
                    )
                    // What to call the commit, and the button that makes it.
                    .child(
                        v_flex()
                            .flex_none()
                            .gap_2()
                            .p_2()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(div().id("commit-message").test_support().child(Textarea::new(&self.message)))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .children(self.outcome.clone().map(|(fine, text)| {
                                        let colour = if fine { cx.theme().success } else { cx.theme().danger };
                                        div().flex_1().min_w_0().truncate().text_xs().text_color(colour).child(text)
                                    }))
                                    .when(self.outcome.is_none(), |row| row.child(div().flex_1()))
                                    .child(
                                        div().id("commit-button").test_support().flex_none().child(
                                            Button::new("commit")
                                                .primary()
                                                .small()
                                                .loading(self.committing)
                                                .label(format!(
                                                    "{} · {}",
                                                    t("Folder.gitChangesTab.actions.commitCode"),
                                                    self.files_to_commit().len()
                                                ))
                                                .on_click(cx.listener(|this, _, _, cx| this.commit(cx))),
                                        ),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
        };
        // In a repository: its branch, and what can be done with its remote.
        // (Also while git is being asked again, or it would come and go under the pointer.)
        let known = self.branch.is_some() || !self.branches.is_empty();
        let branch_bar = (known && !matches!(self.state, State::NotARepository | State::Empty)).then(|| self.render_branch_bar(cx));
        v_flex().size_full().border_l_1().border_color(cx.theme().border).child(header).children(branch_bar).child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{new_file_rows, parse_diff, LineKind};

    #[test]
    fn a_diff_is_read_line_by_line_and_file_names_are_not_changes() {
        let text = "\
diff --git a/src/main.rs b/src/main.rs
index 3b18e51..b1f4a2c 100644
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,4 +1,5 @@
 fn main() {
-    println!(\"hi\");
+    println!(\"你好\");
+    done();
 }
diff --git a/notes.txt b/notes.txt
--- a/notes.txt
+++ b/notes.txt
@@ -1 +1 @@
--- a line that starts with dashes
+++ and its replacement";
        let kinds: Vec<LineKind> = parse_diff(text).iter().map(|row| row.kind).collect();
        use LineKind::{Added, Context, Hunk, Meta, Removed};
        assert_eq!(
            kinds,
            [
                Meta, Meta, Meta, Meta, Hunk, Context, Removed, Added, Added, Context,
                // The second file's own `---` and `+++` are names again …
                Meta, Meta, Meta, Hunk,
                // … but inside its hunk, lines that start so are changes.
                Removed, Added,
            ]
        );
        assert!(parse_diff("").is_empty());
    }

    #[test]
    fn a_file_new_to_git_is_all_additions() {
        let rows = new_file_rows("第一行\nsecond\n");
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.kind == LineKind::Added));
        assert_eq!(rows[0].text.as_ref(), "+第一行");
    }
}
