//! What has changed in a folder's working tree since its last commit: the
//! list of files as git reports them, and the change to the one picked.
//!
//! This is for looking at what an agent did. Nothing here changes the
//! repository: staging, rolling back and committing come later.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::{Core, GitError};
use crate::i18n::Catalog;

const ROW_HEIGHT: f32 = 18.0;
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
    state: State,
    changes: Vec<Change>,
    selected: Option<usize>,
    diff: Vec<DiffRow>,
    /// Counts the loads asked for, so that an answer that comes back after
    /// a later one was asked for is dropped.
    asked: u64,
    files_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
}

impl ChangesView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>) -> Self {
        Self {
            core,
            catalog,
            root: None,
            state: State::Empty,
            changes: Vec::new(),
            selected: None,
            diff: Vec::new(),
            asked: 0,
            files_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    /// Look at another folder (or none).
    pub fn set_root(&mut self, root: Option<String>, cx: &mut Context<Self>) {
        if self.root != root {
            self.root = root;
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
                async move { core.git_changes(root).await }
            });
            let result = match listed.await {
                Ok(result) => result,
                Err(error) => Err(GitError::Other(error.to_string())),
            };
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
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
                Some(
                    h_flex()
                        .id(("change", index))
                        .test_support()
                        .h(px(26.))
                        .w_full()
                        .px_3()
                        .gap_2()
                        .items_center()
                        .text_sm()
                        .cursor_pointer()
                        .when(self.selected == Some(index), |row| row.bg(theme.accent))
                        .hover(|style| style.bg(theme.accent))
                        .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx)))
                        .child(div().flex_none().w_5().font_family(theme.mono_font_family.clone()).text_xs().text_color(colour).child(change.status.clone()))
                        .child(div().flex_none().child(name))
                        .children(folder.map(|folder| {
                            div().flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(folder)
                        }))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_diff(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                        .h(px(ROW_HEIGHT))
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                    Button::new("changes-refresh")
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
                            .text_xs(),
                    )
                    .into_any_element()
            }
        };
        v_flex().size_full().border_l_1().border_color(cx.theme().border).child(header).child(body)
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
