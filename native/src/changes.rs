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

use crate::core::{Core, GitError, Underway};
use crate::credentials::{Credentials, CredentialsEvent, CredentialsView, Refused};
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

/// One line of a diff as drawn: coloured by what it is, never wrapped.
pub fn diff_row(row: &DiffRow, line_height: Pixels, theme: &gpui_kit::component::Theme) -> AnyElement {
    let (colour, tint) = match row.kind {
        LineKind::Meta => (theme.muted_foreground, None),
        LineKind::Hunk => (theme.primary, None),
        LineKind::Context => (theme.foreground, None),
        LineKind::Added => (theme.success, Some(theme.success.opacity(0.12))),
        LineKind::Removed => (theme.danger, Some(theme.danger.opacity(0.12))),
    };
    div()
        .h(line_height)
        .w_full()
        .px_3()
        .whitespace_nowrap()
        .when_some(tint, |row, tint| row.bg(tint))
        .text_color(colour)
        .child(row.text.clone())
        .into_any_element()
}

/// Whether a file still has the marks git leaves around the two sides of
/// a conflict: a line that starts one side, and the line that ends the other.
pub fn has_conflict_marks(content: &str) -> bool {
    let mut opened = false;
    for line in content.lines() {
        if line.starts_with("<<<<<<< ") {
            opened = true;
        } else if opened && line.starts_with(">>>>>>> ") {
            return true;
        }
    }
    false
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
    /// The same change set side by side, for when it is shown that way.
    paired: Vec<crate::diff::Paired>,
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
    /// The window this panel is in: a form made later needs one to be made in.
    window: AnyWindowHandle,
    /// The form asking who is at the keyboard, for the thing the server
    /// refused to do without knowing.
    asking: Option<(Remote, Entity<CredentialsView>)>,
    _asking: Option<Subscription>,
    /// How the last thing done to a branch or a remote went.
    said: Option<(bool, SharedString)>,
    /// The box a new branch is named in, and whether it is shown.
    branch_name: Entity<InputState>,
    naming_branch: bool,
    /// What is put by: `(its name to git, what it says)`, the last first.
    stashes: Vec<(String, String)>,
    /// The files a merge left in conflict: while there are any, the merge
    /// is under way and has to be given up or concluded.
    conflicts: Vec<String>,
    /// What it is that stopped on them: a merge, or a rebase.
    underway: Option<Underway>,
    /// The branch the checked-out one is asked to be replayed onto, while
    /// that is still a question.
    rebase_onto: Option<String>,
    /// A branch git would not delete because its commits are nowhere
    /// else: asked whether to delete it all the same.
    force_delete: Option<String>,
    /// The repository's remotes, while they are being managed:
    /// `(name, where it fetches from)`.
    remotes: Option<Vec<(String, String)>>,
    remote_name: Entity<InputState>,
    remote_url: Entity<InputState>,
}

/// A remote's address as it may be shown: a password written into it
/// (`https://name:secret@host/…`) is left out, and so is a lone name before
/// the host of an `http(s)` address, which is how a token is written
/// there. The name in an `ssh://` address is no secret and stays.
pub fn shown_address(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let (authority, path) = rest.split_once('/').map_or((rest, String::new()), |(authority, path)| (authority, format!("/{path}")));
    let Some((user, host)) = authority.rsplit_once('@') else { return url.to_string() };
    match user.split_once(':') {
        Some((name, _)) => format!("{scheme}://{name}:•••@{host}{path}"),
        None if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") => format!("{scheme}://•••@{host}{path}"),
        None => url.to_string(),
    }
}

/// Something done with the repository's remote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remote {
    Fetch,
    Pull,
    Push,
}

/// How one of them went, when it went through.
enum Went {
    Fetched,
    /// How many files changed, and the files left in conflict.
    Pulled(usize, Vec<String>),
    /// How many commits went, and whether the branch's tracking was set up.
    Pushed(usize, bool),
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
        let remote_name = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Folder.branchDropdown.dialogs.remoteNamePlaceholder")));
        let remote_url = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Folder.branchDropdown.dialogs.remoteUrlPlaceholder")));
        cx.subscribe_in(&remote_url, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.add_remote(window, cx);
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
            paired: Vec::new(),
            asked: 0,
            left_out: HashSet::new(),
            message,
            committing: false,
            outcome: None,
            branch: None,
            branches: Vec::new(),
            remote: None,
            window: window.window_handle(),
            asking: None,
            _asking: None,
            said: None,
            branch_name,
            naming_branch: false,
            stashes: Vec::new(),
            conflicts: Vec::new(),
            underway: None,
            rebase_onto: None,
            force_delete: None,
            remotes: None,
            remote_name,
            remote_url,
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
            self.asking = None;
            self._asking = None;
            self.branch = None;
            self.branches.clear();
            self.naming_branch = false;
            self.remotes = None;
            self.rolling_back = None;
            self.selected = None;
            self.diff.clear();
            self.paired.clear();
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
                        Ok(_) => core.git_branches(root.clone()).await.ok(),
                        Err(_) => None,
                    };
                    // And what is put by, and what a merge left unsettled.
                    let put_by = match &changes {
                        Ok(_) => core.git_put_by(root).await,
                        Err(_) => Default::default(),
                    };
                    (changes, branches, put_by)
                }
            });
            let (result, branches, (stashes, conflicts, underway)) = match listed.await {
                Ok(listed) => listed,
                Err(error) => (Err(GitError::Other(error.to_string())), None, Default::default()),
            };
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                if let Some((branch, all)) = branches {
                    this.branch = branch;
                    this.branches = all;
                }
                this.stashes = stashes;
                this.conflicts = conflicts;
                this.underway = underway;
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
                    this.paired = crate::diff::side_by_side(&rows);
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

    /// What is put by, the last first: what each says.
    pub fn stashes(&self) -> Vec<String> {
        self.stashes.iter().map(|(_, says)| says.clone()).collect()
    }

    /// The files a merge left in conflict.
    pub fn conflicts(&self) -> &[String] {
        &self.conflicts
    }

    /// The branch that is asked about being deleted all the same.
    pub fn asks_to_force_delete(&self) -> Option<&str> {
        self.force_delete.as_deref()
    }

    /// Put the changes by: the files go back to what the last commit has.
    pub fn stash(&mut self, cx: &mut Context<Self>) {
        let done = self.catalog.t("Folder.branchDropdown.stashDialog.success");
        self.act(cx, None, move |core, root| async move { core.git_stash(root).await.map(|_| Some(done)) });
    }

    /// Bring back what was put by at `index` (the last is the first):
    /// taken off the pile, or with `keep` left on it.
    pub fn unstash(&mut self, index: usize, keep: bool, cx: &mut Context<Self>) {
        let Some((name, _)) = self.stashes.get(index).cloned() else { return };
        let done = self.catalog.t("Folder.branchDropdown.unstashDialog.applySuccess");
        self.act(cx, None, move |core, root| async move { core.git_unstash(root, name, keep, false).await.map(|_| Some(done)) });
    }

    /// Throw away what was put by at `index`, unused.
    pub fn drop_stash(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((name, _)) = self.stashes.get(index).cloned() else { return };
        let done = self.catalog.t("Folder.branchDropdown.unstashDialog.dropSuccess");
        self.act(cx, None, move |core, root| async move { core.git_unstash(root, name, false, true).await.map(|_| Some(done)) });
    }

    /// Merge a branch into the one checked out. Files left in conflict are
    /// listed, for the merge to be given up or, once they are settled,
    /// concluded.
    pub fn merge(&mut self, branch: String, cx: &mut Context<Self>) {
        let (catalog, name) = (self.catalog.clone(), branch.clone());
        // The catalog is not for another thread: the words are made back here.
        let Some(root) = self.root.clone() else { return };
        if self.remote.is_some() {
            return;
        }
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let core = core.clone();
                async move { core.git_merge(root, branch).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.said = match result {
                    Ok((_, conflicts)) if !conflicts.is_empty() => None,
                    Ok((0, _)) => Some((true, catalog.tf("Folder.branchDropdown.toasts.mergeNoNewCommits", &[("branchName", name.as_str().into())]).into())),
                    Ok((commits, _)) => Some((true, catalog.tf("Folder.branchDropdown.toasts.mergedCommits", &[("count", commits.into())]).into())),
                    Err(error) => Some((false, error.into())),
                };
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Give up what stopped on conflicts (a merge, or a rebase); or with
    /// `finish`, carry it through.
    pub fn end_merge(&mut self, finish: bool, cx: &mut Context<Self>) {
        // Read as a merge where nothing says which: that is what the panel itself starts.
        let what = self.underway.unwrap_or(Underway::Merge);
        let done = self.catalog.t(match (what, finish) {
            (Underway::Merge, true) => "Folder.branchDropdown.conflict.completeSuccess",
            (Underway::Merge, false) => "Folder.branchDropdown.conflict.abortSuccess",
            (Underway::Rebase, true) => "Native.git.rebaseContinued",
            (Underway::Rebase, false) => "Native.git.rebaseAborted",
        });
        self.act(cx, None, move |core, root| async move { core.git_end(root, what, finish).await.map(|_| Some(done)) });
    }

    /// What it is that stopped on the files in conflict.
    pub fn underway(&self) -> Option<Underway> {
        self.underway
    }

    /// The branch a rebase onto is being asked about.
    pub fn asks_to_rebase_onto(&self) -> Option<&str> {
        self.rebase_onto.as_deref()
    }

    /// Ask whether the checked-out branch is really to be replayed onto
    /// `branch`: it rewrites the branch's commits.
    pub fn ask_to_rebase(&mut self, branch: String, cx: &mut Context<Self>) {
        self.rebase_onto = Some(branch);
        self.said = None;
        cx.notify();
    }

    /// Replay the checked-out branch's own commits on top of the branch
    /// that was asked about. Stopped on conflicts, it lists them like a merge's.
    pub fn rebase(&mut self, cx: &mut Context<Self>) {
        let Some(branch) = self.rebase_onto.take() else { return };
        let done = self.catalog.tf("Native.git.rebased", &[("branchName", branch.as_str().into())]);
        self.act(cx, None, move |core, root| async move {
            // With files in conflict there is nothing to say yet: the list says it.
            core.git_rebase(root, branch).await.map(|conflicts| conflicts.is_empty().then_some(done))
        });
    }

    /// Settle a file in conflict with one of its two sides: what the
    /// checked-out side has (`ours`), or what is coming in.
    pub fn take_side(&mut self, file: String, ours: bool, cx: &mut Context<Self>) {
        let done = self.catalog.t("MergePage.fileResolved");
        self.act(cx, None, move |core, root| async move {
            let (local, remote) = core.git_conflict_sides(root.clone(), file.clone()).await?;
            core.git_resolve(root, file, if ours { local } else { remote }).await.map(|()| Some(done))
        });
    }

    /// Settle a file in conflict as it now stands on disk, after it was
    /// put right by hand. Not while it still has git's marks in it.
    pub fn mark_resolved(&mut self, file: String, cx: &mut Context<Self>) {
        let (done, unsettled) = (self.catalog.t("MergePage.fileResolved"), self.catalog.t("MergePage.unresolvedConflicts"));
        self.act(cx, None, move |core, root| async move {
            let content = std::fs::read_to_string(std::path::Path::new(&root).join(&file)).map_err(|error| error.to_string())?;
            if has_conflict_marks(&content) {
                return Err(unsettled);
            }
            core.git_resolve(root, file, content).await.map(|()| Some(done))
        });
    }

    /// Delete a local branch. One whose commits are nowhere else is not
    /// deleted without `force`: that is asked about first.
    pub fn delete_branch(&mut self, branch: String, force: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        self.force_delete = None;
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let (core, branch) = (core.clone(), branch.clone());
                async move { core.git_delete_branch(root, branch, force).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {}
                    // git's own way of saying it, whatever language it speaks in.
                    Err(error) if !force && (error.contains("not fully merged") || error.contains("branch -D")) => this.force_delete = Some(branch),
                    Err(error) => this.said = Some((false, error.into())),
                }
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Show the box a new branch is named in, or put it away.
    pub fn name_branch(&mut self, naming: bool, cx: &mut Context<Self>) {
        self.naming_branch = naming;
        cx.notify();
    }

    // ---- the repository's remotes -------------------------------------------

    /// The remotes, while they are being managed: `(name, address)`.
    pub fn remotes(&self) -> Option<&[(String, String)]> {
        self.remotes.as_deref()
    }

    /// Show the repository's remotes for managing, or put them away.
    pub fn manage_remotes(&mut self, managing: bool, cx: &mut Context<Self>) {
        if !managing {
            self.remotes = None;
            cx.notify();
            return;
        }
        self.remotes = Some(Vec::new());
        self.read_remotes(cx);
        cx.notify();
    }

    fn read_remotes(&mut self, cx: &mut Context<Self>) {
        let (Some(root), true) = (self.root.clone(), self.remotes.is_some()) else { return };
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let (core, root) = (core.clone(), root.clone());
                async move { core.git_remotes(root).await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                // Another folder came in front meanwhile: not its remotes.
                if this.root.as_deref() != Some(root.as_str()) || this.remotes.is_none() {
                    return;
                }
                match result {
                    Ok(remotes) => this.remotes = Some(remotes),
                    Err(error) => this.said = Some((false, error.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Point the remote named in the boxes at the address beside it: a new
    /// remote, or a new address for one there is.
    pub fn add_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (name, url) = (self.remote_name.read(cx).value().trim().to_string(), self.remote_url.read(cx).value().trim().to_string());
        if name.is_empty() || url.is_empty() {
            return;
        }
        self.remote_name.update(cx, |state, cx| state.set_value("", window, cx));
        self.remote_url.update(cx, |state, cx| state.set_value("", window, cx));
        self.set_remote(name, url, cx);
    }

    pub fn set_remote(&mut self, name: String, url: String, cx: &mut Context<Self>) {
        self.change_remotes(cx, move |core, root| async move { core.git_set_remote(root, name, url).await });
    }

    pub fn remove_remote(&mut self, name: String, cx: &mut Context<Self>) {
        self.change_remotes(cx, move |core, root| async move { core.git_remove_remote(root, name).await });
    }

    fn change_remotes<F>(&mut self, cx: &mut Context<Self>, run: impl FnOnce(Arc<Core>, String) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let Some(root) = self.root.clone() else { return };
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn(run(core.clone(), root));
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    // git's own words: what it would have printed.
                    this.said = Some((false, error.into()));
                }
                this.read_remotes(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Under the branch bar while the remotes are managed: each with a way
    /// to take it out, and the boxes one is added (or re-pointed) through.
    fn render_remotes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let remotes = self.remotes.as_ref()?;
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Folder.branchDropdown.dialogs.{key}")).into() };
        let theme = cx.theme();
        let lines = remotes.iter().enumerate().map(|(index, (name, url))| {
            let to_remove = name.clone();
            h_flex()
                .gap_2()
                .items_center()
                .text_xs()
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(name.clone()))
                .child(div().flex_1().min_w_0().truncate().font_family(theme.mono_font_family.clone()).text_color(theme.muted_foreground).child(shown_address(url)))
                .child(
                    div().id(("remote-remove", index)).test_support().flex_none().child(
                        Button::new(("remote-remove-button", index))
                            .ghost()
                            .xsmall()
                            .label(self.catalog.t("Folder.conversationCard.delete"))
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_remote(to_remove.clone(), cx))),
                    ),
                )
        });
        Some(
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().text_xs().font_weight(FontWeight::MEDIUM).child(t("manageRemotesTitle")))
                        .child(
                            div().id("remotes-close").test_support().child(
                                Button::new("remotes-close-button")
                                    .ghost()
                                    .xsmall()
                                    .label(self.catalog.t("Folder.common.close"))
                                    .on_click(cx.listener(|this, _, _, cx| this.manage_remotes(false, cx))),
                            ),
                        ),
                )
                .when(remotes.is_empty(), |part| part.child(div().text_xs().text_color(theme.muted_foreground).child(t("manageRemotesEmpty"))))
                .children(lines)
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().id("remote-name").test_support().w(px(110.)).child(Input::new(&self.remote_name).small()))
                        .child(div().id("remote-url").test_support().flex_1().min_w_0().child(Input::new(&self.remote_url).small()))
                        .child(
                            div().id("remote-add").test_support().flex_none().child(
                                Button::new("remote-add-button")
                                    .xsmall()
                                    .label(t("addRemote"))
                                    .on_click(cx.listener(|this, _, window, cx| this.add_remote(window, cx))),
                            ),
                        ),
                )
                .into_any_element(),
        )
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
        self.with_remote(Remote::Fetch, None, false, cx);
    }

    /// Bring the branch up to what it tracks.
    pub fn pull(&mut self, cx: &mut Context<Self>) {
        self.with_remote(Remote::Pull, None, false, cx);
    }

    /// Push the branch to what it tracks, setting that up on a first push.
    pub fn push(&mut self, cx: &mut Context<Self>) {
        self.with_remote(Remote::Push, None, false, cx);
    }

    /// The form asking who is at the keyboard, while one is up.
    pub fn asking(&self) -> Option<Entity<CredentialsView>> {
        self.asking.as_ref().map(|(_, form)| form.clone())
    }

    /// Fetch, pull or push, and say how it went. With `credentials` those
    /// are used for this once, and kept as an account afterwards if `keep`
    /// is set and the server took them.
    ///
    /// A server that will not go on without knowing who is asking is not a
    /// failure to report: a form comes up for it (see `credentials.rs`), and
    /// what it gives comes back through here. Refused again, the form says
    /// so and stays.
    fn with_remote(&mut self, what: Remote, credentials: Option<Credentials>, keep: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else { return };
        if self.remote.is_some() {
            return;
        }
        self.remote = Some(what);
        self.said = None;
        let (core, folder, window, catalog) = (self.core.clone(), self.folder_id, self.window, self.catalog.clone());
        let tried = credentials.is_some() || self.asking.is_some();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let (core, root, credentials) = (core.clone(), root.clone(), credentials.clone());
                async move {
                    // What there is to say of each when it has gone through.
                    Ok::<_, Refused>(match what {
                        Remote::Fetch => core.git_fetch(root, credentials).await.map(|()| Went::Fetched)?,
                        Remote::Pull => core.git_pull(root, credentials).await.map(|(files, conflicts)| Went::Pulled(files, conflicts))?,
                        Remote::Push => core.git_push(root, folder, credentials).await.map(|(commits, tracked)| Went::Pushed(commits, tracked))?,
                    })
                }
            });
            let result = done.await.unwrap_or_else(|error| Err(Refused::plainly(error.to_string())));
            // Who to ask as, when it is credentials that are wanting and nobody has been asked yet.
            let server = match &result {
                Err(refused) if refused.wants_credentials && !tried => {
                    let (core, root) = (core.clone(), root.clone());
                    core.spawn({
                        let core = core.clone();
                        async move { core.remote_server(root).await }
                    })
                    .await
                    .ok()
                    .flatten()
                }
                _ => None,
            };
            if let Some(server) = server {
                let _ = window.update(cx, |_, window, cx| {
                    let form = cx.new(|cx| CredentialsView::new(core.clone(), catalog.clone(), server, window, cx));
                    let _ = this.update(cx, |this, cx| {
                        this.remote = None;
                        this._asking = Some(cx.subscribe(&form, move |this, form, event: &CredentialsEvent, cx| match event {
                            CredentialsEvent::Entered { credentials, keep } => {
                                form.update(cx, |form, cx| form.wait(cx));
                                this.with_remote(what, credentials.clone(), *keep, cx);
                            }
                            CredentialsEvent::Cancelled => {
                                this.asking = None;
                                this._asking = None;
                                cx.notify();
                            }
                        }));
                        this.asking = Some((what, form));
                        tracing::info!("[native] credentials asked for");
                        cx.notify();
                    });
                });
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.remote = None;
                let count = |commits: usize| [("count", crate::i18n::Arg::from(commits))];
                match result {
                    // Still not who the server wants: the form says so, and stays for another try.
                    Err(refused) if refused.wants_credentials && this.asking.is_some() => {
                        if let Some((_, form)) = &this.asking {
                            form.update(cx, |form, cx| form.refuse(cx));
                        }
                        cx.notify();
                        return;
                    }
                    Err(refused) => this.said = Some((false, refused.said.into())),
                    Ok(Went::Fetched) => this.said = None,
                    Ok(Went::Pulled(files, conflicts)) => {
                        this.said = Some(match conflicts.is_empty() {
                            true => (true, this.catalog.tf("Folder.branchDropdown.toasts.updatedFiles", &[("count", files.into())]).into()),
                            // Left for the user to settle: say which files.
                            false => (false, conflicts.join(", ").into()),
                        })
                    }
                    Ok(Went::Pushed(0, false)) => this.said = Some((true, this.catalog.t("Folder.branchDropdown.toasts.noCommitsToPush").into())),
                    Ok(Went::Pushed(0, true)) => this.said = Some((true, this.catalog.t("Folder.branchDropdown.toasts.upstreamSet").into())),
                    Ok(Went::Pushed(commits, true)) => this.said = Some((true, this.catalog.tf("Folder.branchDropdown.toasts.upstreamSetAndPushed", &count(commits)).into())),
                    Ok(Went::Pushed(commits, false)) => this.said = Some((true, this.catalog.tf("Folder.branchDropdown.toasts.pushedCommits", &count(commits)).into())),
                }
                // Whatever was asked has been settled: the form goes.
                if let Some((_, form)) = this.asking.take() {
                    this._asking = None;
                    // The name and password worked and are to be kept: as an
                    // account for that server, from which later calls take them.
                    if let (true, Some(given), true) = (keep, credentials, this.said.as_ref().is_none_or(|(fine, _)| *fine)) {
                        let (core, server) = (this.core.clone(), form.read(cx).server().to_string());
                        drop(this.core.spawn(async move {
                            let kept = core.add_account(crate::accounts::Kind::Plain, server, given.username, given.password).await;
                            tracing::info!("[native] credentials kept as an account: {}", kept.is_ok());
                        }));
                    }
                }
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The line under the header: the branch, and what can be done with the remote.
    fn render_branch_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let remotes = self.render_remotes(cx);
        let theme = cx.theme();
        let view = cx.entity().downgrade();
        let (current, branches) = (self.branch.clone(), self.branches.clone());
        let new_branch = t("Folder.branchDropdown.newBranch");
        let manage_remotes = t("Folder.branchDropdown.manageRemotes");
        let label: SharedString = match &self.branch {
            Some(branch) => format!("⎇ {branch}").into(),
            None => t("Folder.branchDropdown.noBranch"),
        };
        let (merge_into, delete) = (
            match &self.branch {
                Some(branch) => self.catalog.tf("Folder.branchDropdown.confirm.mergeTitle", &[]) + " → " + branch,
                None => self.catalog.t("Folder.branchDropdown.confirm.mergeTitle"),
            },
            self.catalog.t("Folder.branchDropdown.deleteBranch"),
        );
        let rebase_onto = self.catalog.t("Folder.branchDropdown.confirm.rebaseTitle");
        let stash_view = view.clone();
        let branch = Button::new("branch-button").ghost().xsmall().label(label).dropdown_menu(move |mut menu, window, cx| {
            for name in &branches {
                let (view, branch) = (view.clone(), name.clone());
                menu = menu.item(PopupMenuItem::new(name.clone()).checked(current.as_deref() == Some(name.as_str())).on_click(
                    move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.checkout(branch.clone(), cx));
                    },
                ));
            }
            let named = view.clone();
            menu = menu.separator().item(PopupMenuItem::new(new_branch.clone()).on_click(move |_, _, cx| {
                let _ = named.update(cx, |this, cx| this.name_branch(true, cx));
            }));
            let managed = view.clone();
            menu = menu.item(PopupMenuItem::new(manage_remotes.clone()).on_click(move |_, _, cx| {
                let _ = managed.update(cx, |this, cx| this.manage_remotes(true, cx));
            }));
            // The other branches: merged into this one, or deleted.
            let others: Vec<String> = branches.iter().filter(|name| current.as_deref() != Some(name.as_str())).cloned().collect();
            if !others.is_empty() {
                let (merged, deleted, to_merge, to_delete) = (view.clone(), view.clone(), others.clone(), others.clone());
                let (rebased, to_rebase) = (view.clone(), others);
                menu = menu
                    .submenu(merge_into.clone(), window, cx, move |mut menu, _, _| {
                        for name in &to_merge {
                            let (view, branch) = (merged.clone(), name.clone());
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| this.merge(branch.clone(), cx));
                            }));
                        }
                        menu
                    })
                    // The checked-out branch's own commits, replayed on top of another: asked about first.
                    .submenu(rebase_onto.clone(), window, cx, move |mut menu, _, _| {
                        for name in &to_rebase {
                            let (view, branch) = (rebased.clone(), name.clone());
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| this.ask_to_rebase(branch.clone(), cx));
                            }));
                        }
                        menu
                    })
                    .submenu(delete.clone(), window, cx, move |mut menu, _, _| {
                        for name in &to_delete {
                            let (view, branch) = (deleted.clone(), name.clone());
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| this.delete_branch(branch.clone(), false, cx));
                            }));
                        }
                        menu
                    });
            }
            menu.max_h(px(420.)).scrollable(true)
        });
        // What is put by: put the changes by, or bring some back.
        let (put_by, take, keep, throw) = (
            t("Folder.branchDropdown.tasks.stashChanges"),
            t("Folder.branchDropdown.tasks.stashPop"),
            t("Folder.branchDropdown.unstashDialog.apply"),
            t("Folder.branchDropdown.unstashDialog.drop"),
        );
        let (stashes, nothing_changed) = (self.stashes.clone(), self.changes.is_empty());
        let stash_label: SharedString = match self.stashes.len() {
            0 => t("Folder.branchDropdown.stashDialog.stash"),
            count => format!("{} · {count}", t("Folder.branchDropdown.stashDialog.stash")).into(),
        };
        let stash = Button::new("git-stash-button").ghost().xsmall().label(stash_label).dropdown_menu(move |mut menu, window, cx| {
            let view = stash_view.clone();
            menu = menu.item(PopupMenuItem::new(put_by.clone()).disabled(nothing_changed).on_click({
                let view = view.clone();
                move |_, _, cx| {
                    let _ = view.update(cx, |this, cx| this.stash(cx));
                }
            }));
            if !stashes.is_empty() {
                menu = menu.separator();
            }
            for (index, (_, says)) in stashes.iter().enumerate() {
                let (view, take, keep, throw) = (view.clone(), take.clone(), keep.clone(), throw.clone());
                menu = menu.submenu(crate::conversation::clip(says, 1), window, cx, move |menu, _, _| {
                    let (taken, kept, thrown) = (view.clone(), view.clone(), view.clone());
                    menu.item(PopupMenuItem::new(take.clone()).on_click(move |_, _, cx| {
                        let _ = taken.update(cx, |this, cx| this.unstash(index, false, cx));
                    }))
                    .item(PopupMenuItem::new(keep.clone()).on_click(move |_, _, cx| {
                        let _ = kept.update(cx, |this, cx| this.unstash(index, true, cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new(throw.clone()).on_click(move |_, _, cx| {
                        let _ = thrown.update(cx, |this, cx| this.drop_stash(index, cx));
                    }))
                });
            }
            menu.max_h(px(420.)).scrollable(true)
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
                    .child(div().id("git-stash").test_support().child(stash))
                    .child(div().flex_1())
                    .child(remote("git-fetch", Remote::Fetch, t("Folder.branchDropdown.fetchRemoteBranches")).on_click(cx.listener(|this, _, _, cx| this.fetch(cx))))
                    .child(remote("git-pull", Remote::Pull, t("Folder.branchDropdown.pullCode")).on_click(cx.listener(|this, _, _, cx| this.pull(cx))))
                    .child(remote("git-push", Remote::Push, t("Folder.branchDropdown.pushBranch")).on_click(cx.listener(|this, _, _, cx| this.push(cx)))),
            )
            .children(naming)
            .children(remotes)
            // Whether the checked-out branch is really to be replayed onto another.
            .children(self.rebase_onto.clone().map(|onto| {
                let asks = self.catalog.tf(
                    "Folder.branchDropdown.confirm.rebaseDescription",
                    &[("currentBranch", self.branch.clone().unwrap_or_default().as_str().into()), ("branchName", onto.as_str().into())],
                );
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .child(div().flex_1().min_w_0().text_color(theme.warning).child(asks))
                    .child(div().id("rebase-confirm").test_support().flex_none().child(
                        Button::new("rebase-confirm-button")
                            .outline()
                            .xsmall()
                            .label(t("Folder.branchDropdown.confirm.rebaseTitle"))
                            .on_click(cx.listener(|this, _, _, cx| this.rebase(cx))),
                    ))
                    .child(Button::new("rebase-cancel").ghost().xsmall().label(t("AcpAgentSettings.actions.cancel")).on_click(cx.listener(|this, _, _, cx| {
                        this.rebase_onto = None;
                        cx.notify();
                    })))
            }))
            // A merge or a rebase stopped with files in conflict, or stopped
            // and has them all settled: each file with the ways to settle
            // it, and the two ways out of the whole.
            .when(!self.conflicts.is_empty() || self.underway.is_some(), |bar| {
                let rebasing = self.underway == Some(Underway::Rebase);
                let files = self.conflicts.iter().enumerate().map(|(index, file)| {
                    let (ours, theirs, settled) = (file.clone(), file.clone(), file.clone());
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().min_w_0().truncate().pl_2().font_family(theme.mono_font_family.clone()).child(file.clone()))
                        .child(div().id(("conflict-local", index)).test_support().flex_none().child(
                            Button::new(("conflict-local-button", index)).ghost().xsmall().label(t("MergePage.acceptLocal")).on_click(cx.listener(move |this, _, _, cx| this.take_side(ours.clone(), true, cx))),
                        ))
                        .child(div().id(("conflict-remote", index)).test_support().flex_none().child(
                            Button::new(("conflict-remote-button", index)).ghost().xsmall().label(t("MergePage.acceptRemote")).on_click(cx.listener(move |this, _, _, cx| this.take_side(theirs.clone(), false, cx))),
                        ))
                        .child(div().id(("conflict-resolved", index)).test_support().flex_none().child(
                            Button::new(("conflict-resolved-button", index)).ghost().xsmall().label(t("MergePage.markResolved")).on_click(cx.listener(move |this, _, _, cx| this.mark_resolved(settled.clone(), cx))),
                        ))
                });
                let title: SharedString = match (rebasing, self.conflicts.is_empty()) {
                    (_, true) => t("MergePage.allResolved"),
                    (true, false) => format!("{} · {}", t("Native.git.rebaseConflictTitle"), t("Folder.branchDropdown.conflict.description")).into(),
                    (false, false) => format!("{} · {}", t("Folder.branchDropdown.conflict.title"), t("Folder.branchDropdown.conflict.description")).into(),
                };
                bar.child(
                    v_flex()
                        .gap_1()
                        .text_xs()
                        .child(div().text_color(theme.warning).child(title))
                        .children(files)
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    div().id("merge-abort").test_support().child(
                                        Button::new("merge-abort-button")
                                            .outline()
                                            .xsmall()
                                            .label(t(if rebasing { "Native.git.abortRebase" } else { "Folder.branchDropdown.conflict.abort" }))
                                            .on_click(cx.listener(|this, _, _, cx| this.end_merge(false, cx))),
                                    ),
                                )
                                .child(
                                    div().id("merge-finish").test_support().child(
                                        Button::new("merge-finish-button")
                                            .ghost()
                                            .xsmall()
                                            .label(t(if rebasing { "Native.git.continueRebase" } else { "Folder.branchDropdown.conflict.completeMerge" }))
                                            .on_click(cx.listener(|this, _, _, cx| this.end_merge(true, cx))),
                                    ),
                                ),
                        ),
                )
            })
            // A branch git would not delete: asked whether to all the same.
            .children(self.force_delete.clone().map(|branch| {
                let asks = self.catalog.tf("Folder.branchDropdown.confirm.forceDeleteDescription", &[("branchName", branch.as_str().into())]);
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .child(div().flex_1().min_w_0().text_color(theme.warning).child(asks))
                    .child(
                        div().id("branch-force-delete").test_support().flex_none().child(
                            Button::new("branch-force-delete-button")
                                .danger()
                                .xsmall()
                                .label(t("Folder.branchDropdown.confirm.forceDeleteTitle"))
                                .on_click(cx.listener(move |this, _, _, cx| this.delete_branch(branch.clone(), true, cx))),
                        ),
                    )
                    .child(Button::new("branch-force-delete-cancel").ghost().xsmall().label(t("AcpAgentSettings.actions.cancel")).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.force_delete = None;
                            cx.notify();
                        }),
                    ))
            }))
            .children(self.asking.as_ref().map(|(_, form)| form.clone()))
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
        range.filter_map(|index| Some(diff_row(self.diff.get(index)?, line_height, theme))).collect()
    }

    fn render_paired(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let line_height = crate::fonts::code_line_height(cx);
        let theme = cx.theme();
        range.filter_map(|index| Some(crate::diff::paired_row(self.paired.get(index)?, line_height, theme))).collect()
    }

    /// The change that is shown, set side by side.
    pub fn paired(&self) -> &[crate::diff::Paired] {
        &self.paired
    }

    /// Show changes side by side, or as one column: here and wherever else
    /// a change is shown, and from now on.
    pub fn set_side_by_side(&mut self, side_by_side: bool, cx: &mut Context<Self>) {
        crate::diff::SideBySide::set(side_by_side, cx);
        let core = self.core.clone();
        drop(self.core.in_order(async move { core.set_diff_side_by_side(side_by_side).await }));
        self.diff_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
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
            .child({
                // The other way of showing a change: side by side, or as one column.
                let side_by_side = crate::diff::SideBySide::get(cx);
                div().id("changes-layout").test_support().child(
                    Button::new("changes-layout-button")
                        .ghost()
                        .xsmall()
                        .label(if side_by_side { "≡" } else { "◫" })
                        .tooltip(t(if side_by_side { "Folder.diffPreview.viewMode.unified" } else { "Folder.diffPreview.viewMode.split" }))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_side_by_side(!side_by_side, cx))),
                )
            })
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
                        match crate::diff::SideBySide::get(cx) {
                            true => uniform_list("change-paired", self.paired.len(), cx.processor(Self::render_paired)),
                            false => uniform_list("change", self.diff.len(), cx.processor(Self::render_diff)),
                        }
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

    /// A file is still in conflict while it has both of git's marks in
    /// it, in their order; a line of equals signs or a lone mark is not one.
    #[test]
    fn gits_marks_are_told_from_what_only_looks_like_them() {
        let unsettled = "fn main() {\n<<<<<<< HEAD\n    ours();\n=======\n    theirs();\n>>>>>>> feature\n}\n";
        assert!(super::has_conflict_marks(unsettled));
        for settled in [
            "fn main() { ours(); }\n",
            "=======\nA heading\n=======\n",
            ">>>>>>> quoted, with nothing opened before it\n",
            "<<<<<<< opened, and never closed\n",
            "    <<<<<<< not at the start of a line\n    >>>>>>> nor this\n",
            "",
        ] {
            assert!(!super::has_conflict_marks(settled), "{settled}");
        }
    }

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
    fn a_password_in_a_remotes_address_is_not_shown() {
        use super::shown_address;
        assert_eq!(shown_address("https://someone:hunter2@git.example.com/a/b.git"), "https://someone:•••@git.example.com/a/b.git");
        assert_eq!(shown_address("https://u:p@host"), "https://u:•••@host");
        // A token written as the name, with nothing after it.
        assert_eq!(shown_address("https://ghp_abc@github.com/a/b.git"), "https://•••@github.com/a/b.git");
        // Nothing to leave out: no name at all, or the name ssh logs in under.
        for plain in ["https://github.com/a/b.git", "git@github.com:a/b.git", "/srv/git/b.git", "ssh://git@host/a/b.git", "ssh://git@host:2222/a/b.git"] {
            assert_eq!(shown_address(plain), plain);
        }
    }

    #[test]
    fn a_file_new_to_git_is_all_additions() {
        let rows = new_file_rows("第一行\nsecond\n");
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.kind == LineKind::Added));
        assert_eq!(rows[0].text.as_ref(), "+第一行");
    }
}
