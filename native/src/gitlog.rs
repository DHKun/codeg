//! The commits of the branch a folder has checked out: the list, the files
//! one of them changed, and what it changed in one of those.
//!
//! Read-only. The core asks git; this shows what it says.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::changes::{diff_row, parse_diff, DiffRow, LineKind};
use crate::core::{Core, GitError};
use crate::i18n::Catalog;

/// How many commits are read.
const COMMITS: u32 = 200;
const ROW_HEIGHT: f32 = 44.0;
const FILE_ROW_HEIGHT: f32 = 24.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    /// The short hash, and the whole one.
    pub hash: String,
    pub full: String,
    pub author: String,
    /// As git gives it: `2026-10-08T19:20:30+08:00`.
    pub date: String,
    pub message: String,
    /// Whether the branch it tracks has it; `None` when it tracks none.
    pub pushed: Option<bool>,
}

impl Commit {
    /// The first line of its message.
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or_default()
    }

    /// Its date as shown: the day and the minute, as written where it was made.
    pub fn when(&self) -> String {
        let day = self.date.get(..10).unwrap_or(&self.date);
        match self.date.get(11..16) {
            Some(minute) => format!("{day} {minute}"),
            None => day.to_string(),
        }
    }
}

/// A file a commit changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub status: String,
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Empty,
    Loading,
    NotARepository,
    Failed(String),
    Ready,
}

pub struct LogView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    root: Option<String>,
    state: State,
    commits: Vec<Commit>,
    /// The commit whose files are shown, by its whole hash.
    opened: Option<String>,
    files: Vec<FileChange>,
    /// The file of it whose change is shown.
    picked: Option<String>,
    diff: Vec<DiffRow>,
    /// The same change set side by side, for when it is shown that way.
    paired: Vec<crate::diff::Paired>,
    /// Counts what was asked for, so that an answer that comes back after
    /// a later question is dropped.
    asked: u64,
    commits_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
}

impl LogView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>) -> Self {
        Self {
            core,
            catalog,
            root: None,
            state: State::Empty,
            commits: Vec::new(),
            opened: None,
            files: Vec::new(),
            picked: None,
            diff: Vec::new(),
            paired: Vec::new(),
            asked: 0,
            commits_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn root(&self) -> Option<&str> {
        self.root.as_deref()
    }

    pub fn commits(&self) -> &[Commit] {
        &self.commits
    }

    pub fn files(&self) -> &[FileChange] {
        &self.files
    }

    pub fn diff_rows(&self) -> &[DiffRow] {
        &self.diff
    }

    pub fn is_repository(&self) -> bool {
        self.state != State::NotARepository
    }

    pub fn is_loading(&self) -> bool {
        self.state == State::Loading
    }

    /// Look at another folder (or none).
    pub fn set_root(&mut self, root: Option<String>, cx: &mut Context<Self>) {
        if self.root != root {
            self.root = root;
            self.commits.clear();
            self.close();
            self.refresh(cx);
        }
    }

    fn close(&mut self) {
        self.opened = None;
        self.files.clear();
        self.picked = None;
        self.diff.clear();
        self.paired.clear();
    }

    /// Ask git again. The commit that was open stays open if it is still there.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            self.state = State::Empty;
            cx.notify();
            return;
        };
        if self.commits.is_empty() {
            self.state = State::Loading;
        }
        self.asked += 1;
        let (asked, core) = (self.asked, self.core.clone());
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.git_log(root, COMMITS).await }
            });
            let result = match read.await {
                Ok(result) => result,
                Err(error) => Err(GitError::Other(error.to_string())),
            };
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                match result {
                    Ok(commits) => {
                        tracing::info!("[native] log commits={}", commits.len());
                        this.commits = commits;
                        this.state = State::Ready;
                        if this.opened.as_ref().is_some_and(|open| !this.commits.iter().any(|commit| &commit.full == open)) {
                            this.close();
                        }
                    }
                    Err(GitError::NotARepository) => {
                        this.commits.clear();
                        this.close();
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

    /// Click a commit: its files are shown, or put away if they were.
    pub fn open(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(commit), Some(root)) = (self.commits.get(index).cloned(), self.root.clone()) else { return };
        if self.opened.as_deref() == Some(commit.full.as_str()) {
            self.close();
            cx.notify();
            return;
        }
        self.close();
        self.opened = Some(commit.full.clone());
        self.asked += 1;
        let (asked, core) = (self.asked, self.core.clone());
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.git_commit_files(root, commit.full).await }
            });
            let files = read.await.unwrap_or_else(|error| Err(error.to_string())).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.files = files;
                // The first file's change is shown without being asked for.
                match this.files.first().map(|file| file.path.clone()) {
                    Some(first) => this.pick(first, cx),
                    None => cx.notify(),
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Show what the open commit changed in `file`.
    pub fn pick(&mut self, file: String, cx: &mut Context<Self>) {
        let (Some(commit), Some(root)) = (self.opened.clone(), self.root.clone()) else { return };
        self.picked = Some(file.clone());
        self.asked += 1;
        let (asked, core) = (self.asked, self.core.clone());
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.git_show(root, commit, file).await }
            });
            let rows = match read.await {
                Ok(Ok(text)) => parse_diff(&text),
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

    fn render_commits(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (copy_hash, copy_message, unpushed) = (
            self.catalog.t("Folder.gitLogTab.copyHash"),
            self.catalog.t("Folder.gitLogTab.copyMessage"),
            self.catalog.t("Folder.pushWindow.unpushed"),
        );
        range
            .filter_map(|index| {
                let commit = self.commits.get(index)?;
                let open = self.opened.as_deref() == Some(commit.full.as_str());
                let (full, message) = (commit.full.clone(), commit.message.clone());
                let (copy_hash, copy_message) = (copy_hash.clone(), copy_message.clone());
                Some(
                    v_flex()
                        .id(("commit", index))
                        .test_support()
                        .h(rems(ROW_HEIGHT / 16.))
                        .w_full()
                        .px_3()
                        .justify_center()
                        .cursor_pointer()
                        .when(open, |row| row.bg(theme.accent))
                        .hover(|row| row.bg(theme.accent))
                        .on_click(cx.listener(move |this, _, _, cx| this.open(index, cx)))
                        .child(div().w_full().truncate().text_sm().child(commit.subject().to_string()))
                        .child(
                            h_flex()
                                .gap_2()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(div().flex_none().font_family(theme.mono_font_family.clone()).child(commit.hash.clone()))
                                .child(div().flex_none().child(commit.author.clone()))
                                .child(div().flex_none().child(commit.when()))
                                .when(commit.pushed == Some(false), |line| {
                                    line.child(div().flex_none().text_color(theme.warning).child(unpushed.clone()))
                                }),
                        )
                        .context_menu(move |menu, _, _| {
                            let (full, message) = (full.clone(), message.clone());
                            menu.item(PopupMenuItem::new(copy_hash.clone()).on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(full.clone()));
                            }))
                            .item(PopupMenuItem::new(copy_message.clone()).on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(message.clone()));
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

    /// Under the list: the open commit's whole message, its files, and
    /// what it changed in the one picked.
    fn render_opened(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let commit = self.commits.iter().find(|commit| Some(commit.full.as_str()) == self.opened.as_deref())?;
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let files = self.files.iter().enumerate().map(|(index, file)| {
            let path = file.path.clone();
            h_flex()
                .id(("commit-file", index))
                .test_support()
                .h(rems(FILE_ROW_HEIGHT / 16.))
                .px_3()
                .gap_2()
                .items_center()
                .text_xs()
                .cursor_pointer()
                .when(self.picked.as_deref() == Some(file.path.as_str()), |row| row.bg(theme.accent))
                .hover(|row| row.bg(theme.accent))
                .on_click(cx.listener(move |this, _, _, cx| this.pick(path.clone(), cx)))
                .child(div().flex_none().w_4().font_family(theme.mono_font_family.clone()).text_color(muted).child(file.status.clone()))
                .child(div().flex_1().min_w_0().truncate().child(file.path.clone()))
                .child(div().flex_none().text_color(theme.success).child(format!("+{}", file.added)))
                .child(div().flex_none().text_color(theme.danger).child(format!("−{}", file.removed)))
        });
        Some(
            v_flex()
                .size_full()
                .child(
                    v_flex()
                        .flex_none()
                        .max_h(px(120.))
                        .overflow_hidden()
                        .px_3()
                        .py_2()
                        .gap_1()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(div().text_sm().child(crate::conversation::clip(&commit.message, 5)))
                        .child(div().text_xs().text_color(muted).child(format!("{} · {} · {}", commit.hash, commit.author, commit.when()))),
                )
                .child(
                    v_flex()
                        .id("commit-files")
                        .flex_none()
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .border_b_1()
                        .border_color(theme.border)
                        .children(files),
                )
                .child(
                    // Side by side or as one column: as the changes panel was last set.
                    match crate::diff::SideBySide::get(cx) {
                        true => uniform_list("commit-diff-paired", self.paired.len(), cx.processor(Self::render_paired)),
                        false => uniform_list("commit-diff", self.diff.len(), cx.processor(Self::render_diff)),
                    }
                    .track_scroll(&self.diff_scroll)
                    .flex_1()
                    .min_h_0()
                    .font_family(theme.mono_font_family.clone())
                    .text_size(theme.mono_font_size),
                )
                .into_any_element(),
        )
    }
}

impl Render for LogView {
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
                t("Folder.auxPanel.tabs.commits"),
                self.commits.len()
            )))
            .child(
                div().id("log-refresh").test_support().child(
                    Button::new("log-refresh-button")
                        .ghost()
                        .xsmall()
                        .label(t("Folder.gitChangesTab.actions.refresh"))
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                ),
            );
        let note = |text: SharedString, cx: &mut Context<Self>| {
            div().flex_1().p_4().text_sm().text_color(cx.theme().muted_foreground).child(text).into_any_element()
        };
        let body = match &self.state {
            State::Empty => note(t("Folder.terminal.openFolderFirst"), cx),
            State::Loading => note(t("SystemSettings.loading"), cx),
            State::NotARepository => note(t("Folder.gitLogTab.notAGitRepoTitle"), cx),
            State::Failed(error) => note(error.clone().into(), cx),
            State::Ready if self.commits.is_empty() => note(t("Folder.gitLogTab.noCommitsFound"), cx),
            State::Ready => {
                let list = uniform_list("commits", self.commits.len(), cx.processor(Self::render_commits))
                    .track_scroll(&self.commits_scroll)
                    .size_full();
                match self.render_opened(cx) {
                    Some(opened) => v_resizable("log-split")
                        .child(resizable_panel().size(px(260.)).size_range(px(88.)..px(4000.)).child(list))
                        .child(resizable_panel().child(opened))
                        .into_any_element(),
                    None => list.into_any_element(),
                }
            }
        };
        v_flex()
            .size_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::Commit;

    #[test]
    fn a_commit_shows_its_first_line_and_the_minute_it_was_made() {
        let commit = Commit {
            hash: "1a2b3c4".into(),
            full: "1a2b3c4d5e6f".into(),
            author: "某人".into(),
            date: "2026-10-08T19:20:30+08:00".into(),
            message: "改成中文问候\n\n细节在这里。\n".into(),
            pushed: None,
        };
        assert_eq!((commit.subject(), commit.when().as_str()), ("改成中文问候", "2026-10-08 19:20"));
        let odd = Commit { date: "yesterday".into(), message: String::new(), ..commit };
        assert_eq!((odd.subject(), odd.when().as_str()), ("", "yesterday"));
    }
}
