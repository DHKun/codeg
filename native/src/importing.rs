//! Bringing in the sessions the agents keep on this machine: every agent's
//! own session files are looked through, what is found is listed by the
//! folder it was worked in, and the ones ticked are brought in.
//!
//! The list is of the user's own conversations, so nothing of it is logged
//! but counts.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::{Core, ImportSummary};
use crate::i18n::{Arg, Catalog};

const ROW_HEIGHT: f32 = 28.0;

/// Where a session found on disk stands against what Codeg has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Not brought in yet.
    New,
    Imported,
    /// Brought in once and deleted since: bringing it in again restores it.
    Deleted,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub agent: AgentType,
    /// The agent's own id for the session.
    pub id: String,
    pub title: Option<String>,
    pub messages: u32,
    pub started: chrono::DateTime<chrono::Utc>,
    pub standing: Standing,
}

/// The sessions that were worked in one directory.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundFolder {
    pub path: String,
    pub name: String,
    /// Codeg has this folder already.
    pub known: bool,
    pub sessions: Vec<Found>,
}

/// One line of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Folder(usize),
    Session(usize, usize),
}

/// The lines to draw: each folder, and its sessions unless it is folded.
pub fn lines(folders: &[FoundFolder], folded: &HashSet<String>) -> Vec<Line> {
    let mut lines = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        lines.push(Line::Folder(index));
        if !folded.contains(&folder.path) {
            lines.extend((0..folder.sessions.len()).map(|session| Line::Session(index, session)));
        }
    }
    lines
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Scanning,
    Failed(String),
    Ready,
}

pub enum ImportEvent {
    /// Sessions were brought in: the list of conversations has more in it.
    Imported,
    Closed,
}

impl EventEmitter<ImportEvent> for ImportView {}

pub struct ImportView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    state: State,
    folders: Vec<FoundFolder>,
    /// Sessions with no directory to their name, which cannot be brought in.
    homeless: u32,
    /// What is ticked: `(agent, the agent's id for the session)`.
    picked: HashSet<(AgentType, String)>,
    folded: HashSet<String>,
    importing: bool,
    done: Option<Result<ImportSummary, String>>,
    asked: u64,
    scroll: UniformListScrollHandle,
}

impl ImportView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            core,
            catalog,
            state: State::Scanning,
            folders: Vec::new(),
            homeless: 0,
            picked: HashSet::new(),
            folded: HashSet::new(),
            importing: false,
            done: None,
            asked: 0,
            scroll: UniformListScrollHandle::new(),
        };
        view.scan(cx);
        view
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_scanning(&self) -> bool {
        self.state == State::Scanning
    }

    pub fn folders(&self) -> &[FoundFolder] {
        &self.folders
    }

    /// How many sessions are ticked.
    pub fn picked(&self) -> usize {
        self.picked.len()
    }

    /// How the last bringing-in went, once one has been done.
    pub fn outcome(&self) -> Option<&Result<ImportSummary, String>> {
        self.done.as_ref()
    }

    /// Look through the agents' session files again.
    pub fn scan(&mut self, cx: &mut Context<Self>) {
        self.state = State::Scanning;
        self.asked += 1;
        let (asked, core) = (self.asked, self.core.clone());
        cx.spawn(async move |this, cx| {
            let scanned = core.spawn({
                let core = core.clone();
                async move { core.scan_local_sessions().await }
            });
            let result = scanned.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                match result {
                    Ok((folders, homeless)) => {
                        let sessions: usize = folders.iter().map(|folder| folder.sessions.len()).sum();
                        tracing::info!("[native] import scan folders={} sessions={sessions}", folders.len());
                        this.folders = folders;
                        this.homeless = homeless;
                        // What is no longer there, or no longer new, is no longer ticked.
                        let still: HashSet<(AgentType, String)> = this.importable().collect();
                        this.picked.retain(|key| still.contains(key));
                        this.state = State::Ready;
                    }
                    Err(error) => this.state = State::Failed(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Every session that can be ticked without being asked for by name:
    /// the ones not brought in yet. (A deleted one is restored only when
    /// its own line is ticked.)
    fn importable(&self) -> impl Iterator<Item = (AgentType, String)> + '_ {
        self.folders
            .iter()
            .flat_map(|folder| &folder.sessions)
            .filter(|session| session.standing == Standing::New)
            .map(|session| (session.agent, session.id.clone()))
    }

    /// Tick every session that is not brought in yet, or untick everything.
    pub fn pick_all(&mut self, on: bool, cx: &mut Context<Self>) {
        self.picked = if on { self.importable().collect() } else { HashSet::new() };
        cx.notify();
    }

    /// Tick or untick one session. One that is brought in already stays as it is.
    pub fn toggle_session(&mut self, folder: usize, session: usize, cx: &mut Context<Self>) {
        let Some(found) = self.folders.get(folder).and_then(|folder| folder.sessions.get(session)) else { return };
        if found.standing == Standing::Imported {
            return;
        }
        let key = (found.agent, found.id.clone());
        if !self.picked.remove(&key) {
            self.picked.insert(key);
        }
        cx.notify();
    }

    /// Tick all of a folder's new sessions; or, when they all are, untick them.
    pub fn toggle_folder(&mut self, folder: usize, cx: &mut Context<Self>) {
        let Some(found) = self.folders.get(folder) else { return };
        let new: Vec<(AgentType, String)> =
            found.sessions.iter().filter(|session| session.standing == Standing::New).map(|session| (session.agent, session.id.clone())).collect();
        let all = !new.is_empty() && new.iter().all(|key| self.picked.contains(key));
        for key in new {
            match all {
                true => self.picked.remove(&key),
                false => self.picked.insert(key),
            };
        }
        cx.notify();
    }

    /// Show or hide a folder's sessions.
    pub fn fold(&mut self, folder: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.folders.get(folder).map(|folder| folder.path.clone()) {
            if !self.folded.remove(&path) {
                self.folded.insert(path);
            }
            cx.notify();
        }
    }

    /// Bring in what is ticked, and look again.
    pub fn import(&mut self, cx: &mut Context<Self>) {
        if self.importing || self.picked.is_empty() {
            return;
        }
        self.importing = true;
        let (core, picked): (_, Vec<(AgentType, String)>) = (self.core.clone(), self.picked.iter().cloned().collect());
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let core = core.clone();
                async move { core.import_sessions(picked).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.importing = false;
                if let Ok(summary) = &result {
                    tracing::info!("[native] import imported={} skipped={} failed={}", summary.imported, summary.skipped, summary.failed);
                    this.picked.clear();
                    cx.emit(ImportEvent::Imported);
                }
                this.done = Some(result);
                this.scan(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn render_lines(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lines = lines(&self.folders, &self.folded);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let tick = |on: bool| if on { "☑" } else { "☐" };
        range
            .filter_map(|index| {
                Some(match *lines.get(index)? {
                    Line::Folder(at) => {
                        let folder = self.folders.get(at)?;
                        let new: Vec<&Found> = folder.sessions.iter().filter(|session| session.standing == Standing::New).collect();
                        let ticked = !new.is_empty() && new.iter().all(|session| self.picked.contains(&(session.agent, session.id.clone())));
                        let counts = self.catalog.tf(
                            "ImportSessions.folderCounts",
                            &[("importable", Arg::Number(new.len() as f64)), ("total", Arg::Number(folder.sessions.len() as f64))],
                        );
                        h_flex()
                            .h(rems(ROW_HEIGHT / 16.))
                            .w_full()
                            .px_3()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .bg(theme.muted.opacity(0.4))
                            .child(
                                div()
                                    .id(("import-folder-tick", at))
                                    .test_support()
                                    .flex_none()
                                    .cursor_pointer()
                                    .when(new.is_empty(), |tick| tick.text_color(muted))
                                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_folder(at, cx)))
                                    .child(tick(ticked)),
                            )
                            .child(
                                h_flex()
                                    .id(("import-folder", at))
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| this.fold(at, cx)))
                                    .child(div().flex_none().text_color(muted).child(if self.folded.contains(&folder.path) { "▸" } else { "▾" }))
                                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(folder.name.clone()))
                                    .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(folder.path.clone())),
                            )
                            .when(!folder.known, |line| {
                                line.child(div().flex_none().text_xs().text_color(theme.primary).child(self.catalog.t("ImportSessions.folderNew")))
                            })
                            .child(div().flex_none().text_xs().text_color(muted).child(counts))
                            .into_any_element()
                    }
                    Line::Session(at, session_at) => {
                        let session = self.folders.get(at)?.sessions.get(session_at)?;
                        let ticked = self.picked.contains(&(session.agent, session.id.clone()));
                        let imported = session.standing == Standing::Imported;
                        let title = session.title.clone().filter(|title| !title.trim().is_empty()).unwrap_or_else(|| self.catalog.t("ImportSessions.untitled"));
                        let badge = match session.standing {
                            Standing::New => None,
                            Standing::Imported => Some(self.catalog.t("ImportSessions.statusImported")),
                            Standing::Deleted => Some(self.catalog.t("ImportSessions.statusDeleted")),
                        };
                        let messages = self.catalog.tf("ImportSessions.messageCount", &[("count", Arg::Number(session.messages as f64))]);
                        h_flex()
                            .id(("import-session", index))
                            .test_support()
                            .h(rems(ROW_HEIGHT / 16.))
                            .w_full()
                            .pl_8()
                            .pr_3()
                            .gap_2()
                            .items_center()
                            .text_sm()
                            .when(!imported, |line| line.cursor_pointer().hover(|line| line.bg(theme.accent)))
                            .when(imported, |line| line.text_color(muted))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_session(at, session_at, cx)))
                            .child(div().flex_none().child(if imported { "·" } else { tick(ticked) }))
                            .child(div().flex_1().min_w_0().truncate().child(title))
                            .children(badge.map(|badge| div().flex_none().text_xs().text_color(muted).child(badge)))
                            .child(div().flex_none().text_xs().text_color(muted).child(session.agent.to_string()))
                            .child(div().flex_none().text_xs().text_color(muted).child(messages))
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(session.started.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()),
                            )
                            .into_any_element()
                    }
                })
            })
            .collect()
    }
}

impl Render for ImportView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("ImportSessions.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let number = |count: usize| Arg::Number(count as f64);
        let total: usize = self.folders.iter().map(|folder| folder.sessions.len()).sum();
        let importable = self.importable().count();
        let button = |id: &'static str, label: SharedString| Button::new(id).ghost().xsmall().label(label);
        let header = h_flex()
            .flex_none()
            .h_10()
            .px_6()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(t("title")))
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(match self.state {
                State::Ready => self
                    .catalog
                    .tf("ImportSessions.summaryCounts", &[("total", number(total)), ("importable", number(importable)), ("folders", number(self.folders.len()))]),
                _ => String::new(),
            }))
            .child(div().id("import-all").test_support().child(button("import-all-button", t("selectAll")).on_click(cx.listener(|this, _, _, cx| this.pick_all(true, cx)))))
            .child(div().id("import-none").test_support().child(button("import-none-button", t("clearSelection")).on_click(cx.listener(|this, _, _, cx| this.pick_all(false, cx)))))
            .child(div().id("import-rescan").test_support().child(button("import-rescan-button", t("rescan")).on_click(cx.listener(|this, _, _, cx| this.scan(cx)))))
            .child(
                div().id("import-go").test_support().child(
                    Button::new("import-go-button")
                        .primary()
                        .xsmall()
                        .label(format!("{} · {}", t("importSelected"), self.picked.len()))
                        .loading(self.importing)
                        .disabled(self.picked.is_empty() || self.importing)
                        .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
                ),
            )
            .child(div().id("import-close").test_support().child(button("import-close-button", t("close")).on_click(cx.listener(|_, _, _, cx| cx.emit(ImportEvent::Closed)))));
        let note = |text: SharedString| div().flex_1().p_6().text_sm().text_color(muted).child(text).into_any_element();
        let body = match &self.state {
            State::Scanning if self.folders.is_empty() => {
                v_flex().flex_1().p_6().gap_1().child(div().text_sm().child(t("scanningTitle"))).child(div().text_xs().text_color(muted).child(t("scanningHint"))).into_any_element()
            }
            State::Failed(error) => note(format!("{}: {error}", t("scanFailed")).into()),
            _ if self.folders.is_empty() => note(format!("{} {}", t("empty"), t("emptyHint")).into()),
            _ => {
                let count = lines(&self.folders, &self.folded).len();
                uniform_list("import-lines", count, cx.processor(Self::render_lines)).track_scroll(&self.scroll).flex_1().min_h_0().into_any_element()
            }
        };
        // How the last one went, and what could not be offered at all.
        let done = self.done.as_ref().map(|done| match done {
            Ok(summary) => (
                format!(
                    "{}：{} {} · {} {} · {} {} · {} {}",
                    t("doneTitle"),
                    t("doneImported"),
                    summary.imported,
                    t("doneSkipped"),
                    summary.skipped,
                    t("doneFailed"),
                    summary.failed,
                    t("doneCreatedFolders"),
                    summary.new_folders
                ),
                false,
            ),
            Err(error) => (self.catalog.tf("ImportSessions.toasts.importFailed", &[("message", error.as_str().into())]), true),
        });
        let homeless = (self.homeless > 0).then(|| self.catalog.tf("ImportSessions.noFolderSkipped", &[("count", Arg::Number(self.homeless as f64))]));
        v_flex()
            .size_full()
            .child(header)
            .children(done.map(|(said, grave)| {
                div().flex_none().px_6().py_1().text_xs().text_color(if grave { cx.theme().danger } else { muted }).child(said)
            }))
            .child(body)
            .children(homeless.map(|said| div().flex_none().px_6().py_1().text_xs().text_color(muted).child(said)))
    }
}

#[cfg(test)]
mod tests {
    use super::{lines, Found, FoundFolder, Line, Standing};
    use codeg_lib::models::AgentType;
    use std::collections::HashSet;

    #[test]
    fn a_folded_folder_keeps_its_line_and_hides_its_sessions() {
        let session = |id: &str| Found {
            agent: AgentType::ClaudeCode,
            id: id.into(),
            title: None,
            messages: 1,
            started: chrono::Utc::now(),
            standing: Standing::New,
        };
        let folder = |path: &str, count: usize| FoundFolder {
            path: path.into(),
            name: path.trim_start_matches('/').into(),
            known: false,
            sessions: (0..count).map(|index| session(&format!("{path}-{index}"))).collect(),
        };
        let folders = [folder("/a", 2), folder("/b", 0), folder("/c", 1)];
        let all = lines(&folders, &HashSet::new());
        assert_eq!(all, [Line::Folder(0), Line::Session(0, 0), Line::Session(0, 1), Line::Folder(1), Line::Folder(2), Line::Session(2, 0)]);
        let folded: HashSet<String> = ["/a".to_string()].into();
        assert_eq!(lines(&folders, &folded), [Line::Folder(0), Line::Folder(1), Line::Folder(2), Line::Session(2, 0)]);
    }
}
