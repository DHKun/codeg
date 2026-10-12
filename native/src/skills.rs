//! The agents' skills, on the settings page: what each agent has been
//! taught, to be read, changed, added to and removed.
//!
//! A skill is a file of instructions (`SKILL.md` in a directory of its
//! own, or for some agents a lone Markdown file) kept where the agent looks
//! for such things: under the home directory for the ones it has
//! everywhere, inside a folder for the ones it has only there. Which
//! directories those are, for which agent, is the core's knowledge
//! (`commands::acp::skill_storage_spec`); so are the rules for a skill's
//! name and the refusal to touch the ones an agent ships with. This is the
//! page over the core's four calls.
//!
//! Nothing is read until this part of the page is shown: the directories
//! are the agents' own, on whoever's machine this is.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::acp::types::{AgentSkillItem, AgentSkillScope};
use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// A skill's text, apart: the YAML that heads it (between two `---` lines)
/// and the Markdown below. Shown apart, because a Markdown reader takes the
/// head for a rule and a heading.
pub fn parts(text: &str) -> (Option<&str>, &str) {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return (None, text) };
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return (Some(rest[..at].trim_end()), rest[at + line.len()..].trim_start_matches(['\n', '\r']));
        }
        at += line.len();
    }
    (None, text)
}

/// Whether a skill is among those a search for `query` finds: by its name,
/// its id, what it says of itself, or where it is.
pub fn found(skill: &AgentSkillItem, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || [Some(&skill.name), Some(&skill.id), skill.description.as_ref(), Some(&skill.path)].into_iter().flatten().any(|field| field.to_lowercase().contains(&query))
}

/// The catalog's example of a skill for an agent: what a new one starts as.
fn template_key(agent: AgentType) -> &'static str {
    match agent {
        AgentType::Gemini => "SkillsSettings.templates.gemini",
        AgentType::OpenCode => "SkillsSettings.templates.openCode",
        AgentType::OpenClaw => "SkillsSettings.templates.openClaw",
        _ => "SkillsSettings.templates.default",
    }
}

/// What the right-hand side is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Nothing chosen.
    Idle,
    /// A skill is shown.
    Reading,
    /// The skill that is shown is being changed.
    Editing,
    /// A new one is being written.
    Drafting,
}

pub struct SkillsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The agents offered, with the names they are shown under.
    agents: Vec<(AgentType, SharedString)>,
    /// The folders that are open: their paths, and their names.
    folders: Vec<(String, SharedString)>,
    agent: Option<AgentType>,
    /// Whether the skills shown are those kept in a folder, not the agent's own.
    in_folder: bool,
    folder: Option<String>,
    /// Whether the agent's skills can be managed here at all; `None` until asked.
    supported: Option<bool>,
    /// Where the agent's skills of the kind shown are kept: the first is
    /// where a new one goes.
    directories: Vec<String>,
    skills: Vec<AgentSkillItem>,
    loading: bool,
    failure: Option<SharedString>,
    search: Entity<InputState>,
    selected: Option<(AgentSkillScope, String)>,
    /// The chosen skill's text, as it is stored.
    content: Option<String>,
    mode: Mode,
    id: Entity<InputState>,
    text: Entity<TextareaState>,
    /// The chosen skill's line asks whether it is really to be removed.
    removing: bool,
    busy: bool,
    said: Option<(SharedString, bool)>,
    /// Each reading of the list, so that an older one that ends later does
    /// not write over a newer.
    loads: usize,
    _search: Subscription,
}

impl SkillsView {
    pub fn new(
        core: Arc<Core>,
        catalog: Rc<Catalog>,
        agents: Vec<(AgentType, SharedString)>,
        folders: Vec<(String, SharedString)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("SkillsSettings.searchPlaceholder")));
        let id = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("SkillsSettings.skillIdPlaceholder")));
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(12, 28).placeholder(catalog.t("SkillsSettings.contentPlaceholder")));
        let _search = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            core,
            catalog,
            agents,
            folders,
            agent: None,
            in_folder: false,
            folder: None,
            supported: None,
            directories: Vec::new(),
            skills: Vec::new(),
            loading: false,
            failure: None,
            search,
            selected: None,
            content: None,
            mode: Mode::Idle,
            id,
            text,
            removing: false,
            busy: false,
            said: None,
            loads: 0,
            _search,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    /// The agents and folders there are to choose among have changed.
    pub fn set_choices(&mut self, agents: Vec<(AgentType, SharedString)>, folders: Vec<(String, SharedString)>, cx: &mut Context<Self>) {
        self.agents = agents;
        self.folders = folders;
        cx.notify();
    }

    pub fn agent(&self) -> Option<AgentType> {
        self.agent
    }

    pub fn is_settled(&self) -> bool {
        !self.loading && !self.busy
    }

    pub fn supported(&self) -> Option<bool> {
        self.supported
    }

    /// Why the list could not be read.
    pub fn failure(&self) -> Option<String> {
        self.failure.as_ref().map(|why| why.to_string())
    }

    /// The agents offered.
    pub fn agents(&self) -> Vec<AgentType> {
        self.agents.iter().map(|(agent, _)| *agent).collect()
    }

    /// Where the skills shown are kept.
    pub fn directories(&self) -> &[String] {
        &self.directories
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn content(&self) -> Option<&str> {
        self.content.as_deref()
    }

    pub fn asks_to_remove(&self) -> bool {
        self.removing
    }

    /// The skills that are listed: those of the kind shown that the search finds.
    pub fn listed(&self, cx: &App) -> Vec<&AgentSkillItem> {
        let query = self.search.read(cx).value().to_string();
        self.skills.iter().filter(|skill| found(skill, &query)).collect()
    }

    fn scope(&self) -> AgentSkillScope {
        if self.in_folder {
            AgentSkillScope::Project
        } else {
            AgentSkillScope::Global
        }
    }

    fn workspace(&self) -> Option<String> {
        self.in_folder.then(|| self.folder.clone()).flatten()
    }

    fn chosen(&self) -> Option<&AgentSkillItem> {
        let (scope, id) = self.selected.as_ref()?;
        self.skills.iter().find(|skill| skill.scope == *scope && skill.id == *id)
    }

    /// This part of the page has come up: read the first agent's skills,
    /// or again those of the one chosen.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        if self.agent.is_none() {
            self.agent = self.agents.first().map(|(agent, _)| *agent);
        }
        self.reload(cx);
    }

    pub fn choose_agent(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        if self.agent == Some(agent) {
            return;
        }
        self.agent = Some(agent);
        self.forget_choice();
        self.reload(cx);
    }

    /// Show the agent's own skills, or those kept in a folder.
    pub fn choose_scope(&mut self, in_folder: bool, cx: &mut Context<Self>) {
        if self.in_folder == in_folder {
            return;
        }
        self.in_folder = in_folder;
        if in_folder && self.folder.is_none() {
            self.folder = self.folders.first().map(|(path, _)| path.clone());
        }
        self.forget_choice();
        self.reload(cx);
    }

    pub fn choose_folder(&mut self, path: String, cx: &mut Context<Self>) {
        if self.folder.as_deref() == Some(path.as_str()) {
            return;
        }
        self.folder = Some(path);
        self.forget_choice();
        self.reload(cx);
    }

    fn forget_choice(&mut self) {
        self.selected = None;
        self.content = None;
        self.mode = Mode::Idle;
        self.removing = false;
        self.said = None;
    }

    /// Read the list again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = self.agent else { return };
        self.loads += 1;
        let load = self.loads;
        // In a folder, but there is none to look in: nothing to read.
        if self.in_folder && self.folder.is_none() {
            self.skills.clear();
            self.directories.clear();
            self.loading = false;
            cx.notify();
            return;
        }
        self.loading = true;
        self.failure = None;
        let (core, workspace, scope) = (self.core.clone(), self.workspace(), self.scope());
        let read = self.core.spawn(async move { core.agent_skills(agent, workspace).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.loads != load {
                    return;
                }
                this.loading = false;
                match read {
                    Ok(listed) => {
                        this.supported = Some(listed.supported);
                        this.directories = listed.locations.into_iter().filter(|location| location.scope == scope).map(|location| location.path).collect();
                        this.skills = listed.skills.into_iter().filter(|skill| skill.scope == scope).collect();
                        tracing::info!("[native] skills agent={agent} listed={}", this.skills.len());
                        // The one that was chosen has gone: nothing is chosen.
                        if this.selected.is_some() && this.chosen().is_none() && this.mode != Mode::Drafting {
                            this.forget_choice();
                        }
                    }
                    Err(error) => {
                        this.skills.clear();
                        this.failure = Some(format!("{}: {error}", this.catalog.t("SkillsSettings.toasts.loadFailed")).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Show a skill: read its text.
    pub fn select(&mut self, scope: AgentSkillScope, id: String, cx: &mut Context<Self>) {
        let Some(agent) = self.agent else { return };
        self.selected = Some((scope, id.clone()));
        self.content = None;
        self.mode = Mode::Reading;
        self.removing = false;
        self.said = None;
        let (core, workspace, wanted) = (self.core.clone(), self.workspace(), (scope, id.clone()));
        let read = self.core.spawn(async move { core.read_agent_skill(agent, scope, id, workspace).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                // Another was chosen while this one was being read.
                if this.selected.as_ref() != Some(&wanted) {
                    return;
                }
                match read {
                    Ok(read) => this.content = Some(read.content),
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t("SkillsSettings.toasts.loadFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Change the skill that is shown.
    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(content), Some(skill)) = (self.content.clone(), self.chosen()) else { return };
        if skill.read_only {
            return;
        }
        self.text.update(cx, |state, cx| state.set_value(content, window, cx));
        self.mode = Mode::Editing;
        self.removing = false;
        self.said = None;
        cx.notify();
    }

    /// Start a new skill, from the catalog's example for the agent.
    pub fn draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(agent) = self.agent else { return };
        let template = self.catalog.t(template_key(agent));
        self.id.update(cx, |state, cx| state.set_value("", window, cx));
        self.text.update(cx, |state, cx| state.set_value(template, window, cx));
        self.selected = None;
        self.content = None;
        self.mode = Mode::Drafting;
        self.removing = false;
        self.said = None;
        cx.notify();
    }

    /// Leave the editor without storing anything.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.mode = if self.selected.is_some() { Mode::Reading } else { Mode::Idle };
        self.said = None;
        cx.notify();
    }

    /// Store what the editor holds: over the skill that is shown, or as a new one.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = self.agent else { return };
        if self.busy {
            return;
        }
        let (scope, id, created) = match (self.mode, self.selected.clone()) {
            (Mode::Editing, Some((scope, id))) => (scope, id, false),
            (Mode::Drafting, _) => {
                let id = self.id.read(cx).value().trim().to_string();
                if id.is_empty() {
                    self.said = Some((self.catalog.t("SkillsSettings.toasts.nameRequired").into(), true));
                    cx.notify();
                    return;
                }
                if self.directories.is_empty() {
                    self.said = Some((self.catalog.t("SkillsSettings.toasts.noSkillDirectory").into(), true));
                    cx.notify();
                    return;
                }
                (self.scope(), id, true)
            }
            _ => return,
        };
        let content = self.text.read(cx).value().to_string();
        self.busy = true;
        self.said = None;
        let (core, workspace, stored) = (self.core.clone(), self.workspace(), content.clone());
        let saved = self.core.spawn(async move { core.save_agent_skill(agent, scope, id, stored, workspace).await });
        cx.spawn(async move |this, cx| {
            let saved = saved.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match saved {
                    Ok(skill) => {
                        this.selected = Some((skill.scope, skill.id));
                        this.content = Some(content);
                        this.mode = Mode::Reading;
                        let key = if created { "SkillsSettings.toasts.created" } else { "SkillsSettings.toasts.updated" };
                        this.said = Some((this.catalog.t(key).into(), false));
                        this.reload(cx);
                    }
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t("SkillsSettings.toasts.saveFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask whether the skill that is shown is really to be removed.
    pub fn ask_to_remove(&mut self, cx: &mut Context<Self>) {
        if self.chosen().is_some_and(|skill| !skill.read_only) {
            self.removing = true;
            cx.notify();
        }
    }

    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.removing = false;
        cx.notify();
    }

    /// Remove the skill that is shown. It was asked about first.
    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let (Some(agent), Some((scope, id)), true, false) = (self.agent, self.selected.clone(), self.removing, self.busy) else { return };
        self.busy = true;
        self.removing = false;
        let (core, workspace) = (self.core.clone(), self.workspace());
        let removed = self.core.spawn(async move { core.delete_agent_skill(agent, scope, id, workspace).await });
        cx.spawn(async move |this, cx| {
            let removed = removed.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match removed {
                    Ok(()) => {
                        this.forget_choice();
                        this.said = Some((this.catalog.t("SkillsSettings.toasts.deleted").into(), false));
                        this.reload(cx);
                    }
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t("SkillsSettings.toasts.deleteFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("SkillsSettings.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let listed = self.listed(cx);
        let rows: Vec<AnyElement> = listed
            .iter()
            .enumerate()
            .map(|(index, skill)| {
                let (scope, id) = (skill.scope, skill.id.clone());
                let chosen = self.selected.as_ref().is_some_and(|(at, name)| *at == scope && *name == skill.id);
                v_flex()
                    .id(("skill-row", index))
                    .test_support()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(theme.accent))
                    .hover(|row| row.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(scope, id.clone(), cx)))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().min_w_0().truncate().text_sm().child(SharedString::from(skill.name.clone())))
                            .when(skill.read_only, |row| row.child(div().flex_none().px_1().rounded_sm().bg(theme.muted).text_xs().text_color(muted).child(t("systemBadge")))),
                    )
                    .children(skill.description.clone().map(|says| div().w_full().truncate().text_xs().text_color(muted).child(SharedString::from(says))))
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        v_flex()
            .flex_none()
            .w(px(300.))
            .gap_2()
            .child(div().id("skills-search").test_support().child(Input::new(&self.search).small()))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().text_xs().text_color(muted).child(format!("{} · {}", t("skillsList"), listed.len())))
                    .child(div().id("skills-refresh").test_support().child(
                        Button::new("skills-refresh-button").ghost().xsmall().label(t("actions.refresh")).disabled(self.loading).on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    ))
                    .child(div().id("skills-new").test_support().child(
                        Button::new("skills-new-button")
                            .outline()
                            .xsmall()
                            .label(t("actions.newSkill"))
                            .disabled(self.supported != Some(true) || (self.in_folder && self.folder.is_none()))
                            .on_click(cx.listener(|this, _, window, cx| this.draft(window, cx))),
                    )),
            )
            .when(self.loading && empty, |list| list.child(div().text_xs().text_color(muted).child(t("loadingSkills"))))
            .when(!self.loading && empty && self.supported == Some(true) && self.failure.is_none(), |list| list.child(div().text_xs().text_color(muted).child(t("emptySkills"))))
            .children(rows)
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("SkillsSettings.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let heading = |text: SharedString| div().text_sm().font_weight(FontWeight::SEMIBOLD).child(text);
        let said = self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { theme.danger } else { theme.success }).child(said));
        let detail = v_flex().flex_1().min_w_0().gap_2();
        let editor_buttons = h_flex()
            .gap_2()
            .child(div().id("skill-save").test_support().child(
                Button::new("skill-save-button")
                    .primary()
                    .small()
                    .label(if self.busy { t("actions.saving") } else { t("actions.save") })
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
            ))
            .child(div().id("skill-cancel").test_support().child(
                Button::new("skill-cancel-button").ghost().small().label(t("actions.cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            ));
        let editor = div().id("skill-text").test_support().font_family(mono.clone()).child(Textarea::new(&self.text));
        match self.mode {
            Mode::Idle => detail.child(div().text_sm().text_color(muted).child(t("noSelectionHint"))).children(said),
            Mode::Drafting => {
                let typed = self.id.read(cx).value().trim().to_string();
                let goes = match (self.directories.first(), typed.is_empty()) {
                    (Some(directory), false) => self.catalog.tf("SkillsSettings.skillsDirectoryWithPath", &[("path", format!("{directory}/{typed}").into())]),
                    _ => self.catalog.t("SkillsSettings.skillsDirectoryNeedId"),
                };
                detail
                    .child(heading(t("newSkillTitle")))
                    .child(div().id("skill-id").test_support().child(Input::new(&self.id).small()))
                    .child(div().text_xs().text_color(muted).child(goes))
                    .child(editor)
                    .child(editor_buttons)
                    .children(said)
            }
            Mode::Reading | Mode::Editing => {
                let Some(skill) = self.chosen() else { return detail.child(div().text_sm().text_color(muted).child(t("loadingSkill"))).children(said) };
                let head = h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().child(heading(SharedString::from(skill.name.clone()))))
                    .when(skill.read_only, |head| head.child(div().flex_none().text_xs().text_color(muted).child(t("systemHint"))))
                    .when(!skill.read_only && self.mode == Mode::Reading && !self.removing, |head| {
                        head.child(div().id("skill-edit").test_support().child(
                            Button::new("skill-edit-button")
                                .outline()
                                .xsmall()
                                .label(t("actions.edit"))
                                .disabled(self.content.is_none() || self.busy)
                                .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
                        ))
                        .child(div().id("skill-remove").test_support().child(
                            Button::new("skill-remove-button").ghost().xsmall().label(t("actions.delete")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.ask_to_remove(cx))),
                        ))
                    })
                    .when(self.removing, |head| {
                        head.child(div().flex_none().text_xs().text_color(theme.danger).child(t("deleteDialog.confirm")))
                            .child(div().id("skill-remove-confirm").test_support().child(
                                Button::new("skill-remove-confirm-button").danger().xsmall().label(t("actions.delete")).on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
                            ))
                            .child(Button::new("skill-keep-button").ghost().xsmall().label(t("actions.cancel")).on_click(cx.listener(|this, _, _, cx| this.keep(cx))))
                    });
                let detail = detail.child(head).child(div().w_full().truncate().text_xs().text_color(muted).font_family(mono.clone()).child(SharedString::from(skill.path.clone())));
                if self.mode == Mode::Editing {
                    return detail.child(editor).child(editor_buttons).children(said);
                }
                let Some(content) = self.content.as_deref() else { return detail.child(div().text_sm().text_color(muted).child(t("loadingSkill"))).children(said) };
                let (head, body) = parts(content);
                detail
                    .children(head.map(|head| {
                        v_flex().gap_1().child(div().text_xs().text_color(muted).child(t("metadataTitle"))).child(
                            div().p_2().rounded_md().bg(theme.muted).text_xs().font_family(mono.clone()).child(SharedString::from(head.to_string())),
                        )
                    }))
                    .child(match (body.trim().is_empty(), head.is_some()) {
                        (true, true) => div().text_xs().text_color(muted).child(t("onlyYamlMetadata")).into_any_element(),
                        (true, false) => div().text_xs().text_color(muted).child(t("emptyContentHint")).into_any_element(),
                        (false, _) => div().w_full().text_sm().child(TextView::markdown("skill-preview", body.to_string()).selectable(true)).into_any_element(),
                    })
                    .children(said)
            }
        }
    }
}

impl Render for SkillsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("SkillsSettings.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let choice = |id: SharedString, chosen: bool, label: SharedString| Button::new(id).xsmall().selected(chosen).when(chosen, |button| button.outline()).when(!chosen, |button| button.ghost()).label(label);
        let agents = self.agents.iter().enumerate().map(|(index, (agent, name))| {
            let to = *agent;
            div().id(("skills-agent", index)).test_support().child(
                choice(format!("skills-agent-button-{index}").into(), self.agent == Some(to), name.clone()).on_click(cx.listener(move |this, _, _, cx| this.choose_agent(to, cx))),
            )
        });
        let scopes = [(false, "skills-scope-global", "scope.global"), (true, "skills-scope-folder", "scope.folder")].map(|(in_folder, id, key)| {
            div().id(id).test_support().child(
                choice(format!("{id}-button").into(), self.in_folder == in_folder, t(key)).on_click(cx.listener(move |this, _, _, cx| this.choose_scope(in_folder, cx))),
            )
        });
        let folders = self.in_folder.then(|| {
            let folders = self.folders.iter().enumerate().map(|(index, (path, name))| {
                let to = path.clone();
                div().id(("skills-folder", index)).test_support().child(
                    choice(format!("skills-folder-button-{index}").into(), self.folder.as_deref() == Some(path.as_str()), name.clone())
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_folder(to.clone(), cx))),
                )
            });
            match self.folders.is_empty() {
                true => div().text_xs().text_color(muted).child(t("scope.noFolders")).into_any_element(),
                false => h_flex().flex_wrap().gap_1().children(folders).into_any_element(),
            }
        });
        let directories = self.directories.iter().map(|directory| div().text_xs().text_color(muted).font_family(cx.theme().mono_font_family.clone()).child(SharedString::from(directory.clone())));
        let page = v_flex()
            .w_full()
            .gap_3()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("title")))
            .child(div().text_xs().text_color(muted).child(t("description")));
        if self.agents.is_empty() {
            return page.child(div().text_sm().text_color(muted).child(t("emptyNoManageableAgents")));
        }
        let page = page
            .child(h_flex().gap_2().items_start().child(div().flex_none().w_20().pt_1().text_xs().text_color(muted).child(t("managedTarget"))).child(h_flex().flex_1().flex_wrap().gap_1().children(agents)))
            .child(h_flex().gap_1().children(scopes))
            .children(folders)
            .children(directories)
            .children(self.failure.clone().map(|why| div().text_xs().text_color(cx.theme().danger).child(why)));
        if self.supported == Some(false) {
            return page.child(div().text_sm().text_color(muted).child(t("agentNotSupported")));
        }
        let list = self.render_list(cx).into_any_element();
        let detail = self.render_detail(cx).into_any_element();
        page.child(h_flex().w_full().gap_4().items_start().child(list).child(detail))
    }
}

#[cfg(test)]
mod tests {
    use super::{found, parts, template_key};
    use codeg_lib::acp::types::{AgentSkillItem, AgentSkillLayout, AgentSkillScope};
    use codeg_lib::models::AgentType;

    #[test]
    fn the_head_of_a_skill_is_told_from_its_text() {
        let whole = "---\nname: review\ndescription: Read a change.\n---\n\n# Review\n\nRead it twice.\n";
        assert_eq!(parts(whole), (Some("name: review\ndescription: Read a change."), "# Review\n\nRead it twice.\n"));
        // Only a head.
        assert_eq!(parts("---\nname: bare\n---\n"), (Some("name: bare"), ""));
        // No head: all of it is the text, also when a rule comes later in it.
        assert_eq!(parts("# Notes\n\n---\n\nmore"), (None, "# Notes\n\n---\n\nmore"));
        // A head that never closes is not one.
        assert_eq!(parts("---\nname: open\n# Text"), (None, "---\nname: open\n# Text"));
        assert_eq!(parts("---\r\nname: dos\r\n---\r\nText"), (Some("name: dos"), "Text"));
        assert_eq!(parts(""), (None, ""));
    }

    #[test]
    fn a_search_looks_at_the_name_the_id_the_description_and_the_place() {
        let skill = AgentSkillItem {
            id: "code-review".into(),
            name: "Review".into(),
            scope: AgentSkillScope::Global,
            layout: AgentSkillLayout::SkillDirectory,
            path: "/home/u/.claude/skills/code-review".into(),
            description: Some("Read a change before it lands".into()),
            read_only: false,
        };
        for query in ["", "  ", "review", "REVIEW", "code-", "lands", ".claude"] {
            assert!(found(&skill, query), "{query:?}");
        }
        assert!(!found(&skill, "deploy"));
    }

    #[test]
    fn a_new_skill_starts_from_the_example_for_its_agent() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::En);
        for agent in [AgentType::ClaudeCode, AgentType::Gemini, AgentType::OpenCode, AgentType::OpenClaw] {
            let example = catalog.t(template_key(agent));
            assert!(example.starts_with("---\nname: "), "{agent}: {example}");
            assert!(parts(&example).0.is_some());
        }
    }
}
