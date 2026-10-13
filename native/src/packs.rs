//! The packs of skills, on the settings page: skills kept in one store of
//! the application's own (`~/.codeg/skills`) and handed to whichever agents
//! are to have them.
//!
//! Three packs share the store and this page: the experts and the science
//! skills, which the application comes with and writes into the store when
//! it starts, and the user's own, which are made, changed, copied, brought
//! in from a directory and removed here. An agent has a skill of a pack
//! when its own skills directory holds a link into the store: giving and
//! taking away is the core's (`experts.rs` and its fellows), and what the
//! core says stands in the way of a link is shown as it says it.
//!
//! This differs from the page of the agents' own skills (`skills.rs`),
//! which looks into each agent's directory and edits what is there: a skill
//! given from a pack shows up there too, as the link it is.
//!
//! Nothing is read until this part of the page is shown.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// One of the packs that share the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pack {
    /// Ways of working that come with the application.
    Experts,
    /// Skills for scientific work that come with it.
    Science,
    /// The user's own.
    Custom,
}

impl Pack {
    pub const ALL: [Pack; 3] = [Pack::Experts, Pack::Science, Pack::Custom];

    /// Its name in the catalog's list of the packs, and in a test's ids.
    pub fn key(self) -> &'static str {
        match self {
            Pack::Experts => "experts",
            Pack::Science => "science",
            Pack::Custom => "custom",
        }
    }
}

/// A skill of a pack, as it is listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackSkill {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// What kind of work it is for, where the pack sorts its skills.
    pub category: Option<String>,
    /// It is in the store. One the application comes with is listed before
    /// it has been written there, and cannot be given to an agent until it is.
    pub stored: bool,
    /// The copy in the store is not the one the application wrote: it was
    /// changed by hand, and is left alone when the application's is renewed.
    pub changed: bool,
}

/// How a skill stands with an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    /// The agent does not have it.
    Off,
    /// The agent has it: its skills hold a link into the store.
    On,
    /// A link of that name is there, and leads somewhere else.
    Elsewhere,
    /// A real directory of that name is there: a skill of the agent's own.
    Blocked,
    /// A link is there that leads nowhere.
    Broken,
}

impl Link {
    /// Its name in the catalog's list of these states.
    fn key(self) -> &'static str {
        match self {
            Link::Off => "not_linked",
            Link::On => "linked_to_codeg",
            Link::Elsewhere => "linked_elsewhere",
            Link::Blocked => "blocked_by_real_directory",
            Link::Broken => "broken",
        }
    }
}

/// A skill, an agent, and how the one stands with the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackLink {
    pub skill: String,
    pub agent: AgentType,
    pub link: Link,
}

/// Whether a skill is among those a search for `query` finds: by its name,
/// its id, or what it says of itself.
pub fn found(skill: &PackSkill, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || [Some(&skill.name), Some(&skill.id), skill.description.as_ref()].into_iter().flatten().any(|field| field.to_lowercase().contains(&query))
}

/// Whether the store (always `~/.codeg/skills`, whatever `CODEG_HOME` says)
/// is this run's to write the application's own packs into: only when the
/// run's home is `~/.codeg` itself, which is how the installed program is
/// started. A run on some other directory (development, a smoke test)
/// leaves the store as it finds it.
pub fn owns_the_store(codeg_home: Option<&std::path::Path>, home: Option<&std::path::Path>) -> bool {
    matches!((codeg_home, home), (Some(own), Some(home)) if own == home.join(".codeg"))
}

/// What a skill of the user's own starts as.
const NEW_SKILL: &str = "---\nname: my-skill\ndescription: Describe when this skill should be used.\n---\n\n# My skill\n\n";

/// Something the form sets going on the core: it gives the id of a skill
/// that was brought in, where that is what it did.
type Work = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<String>, String>> + Send>>;

/// What the right-hand side is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    /// Showing the chosen skill, or nothing.
    Reading,
    /// Changing the chosen skill of the user's own.
    Editing,
    /// Writing a new one.
    Drafting,
    /// Naming a copy of the chosen one.
    Copying,
    /// Naming a directory to bring one in from.
    Importing,
}

pub struct PacksView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// The agents skills are handed to, with the names they are shown under.
    agents: Vec<(AgentType, SharedString)>,
    pack: Pack,
    skills: Vec<PackSkill>,
    links: Vec<PackLink>,
    loaded: bool,
    failure: Option<SharedString>,
    search: Entity<InputState>,
    selected: Option<String>,
    /// The chosen skill's text, as it is stored.
    text: Option<String>,
    doing: Doing,
    /// A new skill's id, or a copy's.
    name: Entity<InputState>,
    /// The directory a skill is brought in from.
    path: Entity<InputState>,
    window: AnyWindowHandle,
    editor: Entity<TextareaState>,
    /// The chosen skill asks whether it is really to be removed.
    removing: bool,
    busy: bool,
    said: Option<(SharedString, bool)>,
    /// Each reading of the pack, so that an older one that ends later does
    /// not write over a newer.
    loads: usize,
    _search: Subscription,
}

impl PacksView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, agents: Vec<(AgentType, SharedString)>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("SkillMatrix.searchPlaceholder")));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("CustomSkillsSettings.editor.idPlaceholder")));
        let path = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("Native.packs.pathPlaceholder")));
        let editor = cx.new(|cx| TextareaState::new(window, cx).auto_grow(12, 28).placeholder(catalog.t("CustomSkillsSettings.editor.contentPlaceholder")));
        let _search = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            core,
            catalog,
            agents,
            pack: Pack::Experts,
            skills: Vec::new(),
            links: Vec::new(),
            loaded: false,
            failure: None,
            search,
            selected: None,
            text: None,
            doing: Doing::Reading,
            name,
            path,
            window: window.window_handle(),
            editor,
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

    /// The agents there are to hand skills to have changed.
    pub fn set_agents(&mut self, agents: Vec<(AgentType, SharedString)>, cx: &mut Context<Self>) {
        self.agents = agents;
        cx.notify();
    }

    pub fn pack(&self) -> Pack {
        self.pack
    }

    /// The agents skills are handed to, in the order their switches are in.
    pub fn agents(&self) -> Vec<AgentType> {
        self.agents.iter().map(|(agent, _)| *agent).collect()
    }

    pub fn is_settled(&self) -> bool {
        self.loaded && !self.busy
    }

    pub fn failure(&self) -> Option<String> {
        self.failure.as_ref().map(|why| why.to_string())
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn doing(&self) -> Doing {
        self.doing
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub fn asks_to_remove(&self) -> bool {
        self.removing
    }

    /// The skills that are listed: those of the pack that the search finds.
    pub fn listed(&self, cx: &App) -> Vec<&PackSkill> {
        let query = self.search.read(cx).value().to_string();
        self.skills.iter().filter(|skill| found(skill, &query)).collect()
    }

    /// How a skill stands with an agent, where the agent takes skills at all.
    pub fn link(&self, skill: &str, agent: AgentType) -> Option<Link> {
        self.links.iter().find(|link| link.skill == skill && link.agent == agent).map(|link| link.link)
    }

    /// This part of the page has come up: read the pack that is shown.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
    }

    pub fn choose_pack(&mut self, pack: Pack, cx: &mut Context<Self>) {
        if self.pack == pack {
            return;
        }
        self.pack = pack;
        self.skills.clear();
        self.links.clear();
        self.loaded = false;
        self.forget_choice();
        self.reload(cx);
    }

    fn forget_choice(&mut self) {
        self.selected = None;
        self.text = None;
        self.doing = Doing::Reading;
        self.removing = false;
        self.said = None;
    }

    /// Read the pack's skills, and how each stands with each agent.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.loads += 1;
        let (load, pack) = (self.loads, self.pack);
        self.failure = None;
        let (core, language) = (self.core.clone(), self.catalog.locale().code());
        let read = self.core.spawn(async move {
            let skills = core.pack_skills(pack, language).await?;
            Ok::<_, String>((skills, core.pack_links(pack).await?))
        });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.loads != load {
                    return;
                }
                this.loaded = true;
                match read {
                    Ok((skills, links)) => {
                        tracing::info!("[native] pack {} skills={} given={}", pack.key(), skills.len(), links.iter().filter(|link| link.link == Link::On).count());
                        this.skills = skills;
                        this.links = links;
                        // The one that was chosen has gone: nothing is chosen.
                        if this.selected.as_ref().is_some_and(|id| !this.skills.iter().any(|skill| &skill.id == id)) {
                            this.forget_choice();
                        }
                    }
                    Err(error) => {
                        this.skills.clear();
                        this.links.clear();
                        this.failure = Some(format!("{}: {error}", this.catalog.t("SkillMatrix.toasts.loadFailed")).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Show a skill: read its text.
    pub fn select(&mut self, id: String, cx: &mut Context<Self>) {
        self.selected = Some(id.clone());
        self.text = None;
        self.doing = Doing::Reading;
        self.removing = false;
        self.said = None;
        let (core, pack, wanted) = (self.core.clone(), self.pack, id.clone());
        let read = self.core.spawn(async move { core.pack_skill_text(pack, id).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                // Another was chosen while this one was being read.
                if this.selected.as_deref() != Some(wanted.as_str()) {
                    return;
                }
                match read {
                    Ok(text) => this.text = Some(text),
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t("CustomSkillsSettings.toasts.loadFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Give the chosen skill to an agent, or take it away: whichever it is not now.
    pub fn toggle(&mut self, agent: AgentType, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone().filter(|_| !self.busy) else { return };
        let on = self.link(&id, agent) != Some(Link::On);
        // What is not in the store cannot be given: there is nothing to link to.
        if on && !self.skills.iter().any(|skill| skill.id == id && skill.stored) {
            return;
        }
        self.busy = true;
        self.said = None;
        let (core, pack) = (self.core.clone(), self.pack);
        let done = self.core.spawn(async move { core.set_pack_link(pack, id, agent, on).await });
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match done {
                    Ok(()) => (this.catalog.tf(if on { "SkillMatrix.toasts.enabled" } else { "SkillMatrix.toasts.disabled" }, &[("count", 1usize.into())]).into(), false),
                    Err(error) => (format!("{}: {error}", this.catalog.t("SkillMatrix.toasts.applyFailed")).into(), true),
                });
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    // ---- the user's own -------------------------------------------------------

    /// Start a new skill of the user's own.
    pub fn draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin(Doing::Drafting, "", Some(NEW_SKILL.to_string()), window, cx);
    }

    /// Change the chosen skill.
    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.text.clone().filter(|_| self.pack == Pack::Custom) else { return };
        self.begin(Doing::Editing, "", Some(text), window, cx);
    }

    /// Name a copy of the chosen skill.
    pub fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone().filter(|_| self.pack == Pack::Custom) else { return };
        self.begin(Doing::Copying, &format!("{id}-copy"), None, window, cx);
    }

    /// Name a directory to bring a skill in from.
    pub fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin(Doing::Importing, "", None, window, cx);
    }

    fn begin(&mut self, doing: Doing, name: &str, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.pack != Pack::Custom {
            return;
        }
        let name = name.to_string();
        self.name.update(cx, |state, cx| state.set_value(name, window, cx));
        self.path.update(cx, |state, cx| state.set_value("", window, cx));
        if let Some(text) = text {
            self.editor.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        if doing == Doing::Drafting {
            self.selected = None;
            self.text = None;
        }
        self.doing = doing;
        self.removing = false;
        self.said = None;
        cx.notify();
    }

    /// Ask the desktop for the directory a skill is to be brought in from,
    /// and put it in the form.
    pub fn browse(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.path.update(cx, |state, cx| state.set_value(path.to_string_lossy().to_string(), window, cx)));
            });
        })
        .detach();
    }

    /// Leave what was being done without storing anything.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.doing = Doing::Reading;
        self.said = None;
        cx.notify();
    }

    /// Carry out what the form is for: write the skill, copy it, or bring one in.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = match self.doing {
            Doing::Importing => self.path.read(cx).value().trim().to_string(),
            _ => self.name.read(cx).value().trim().to_string(),
        };
        let text = self.editor.read(cx).value().to_string();
        let core = self.core.clone();
        let needs_name = self.catalog.t("CustomSkillsSettings.toasts.idRequired");
        // What is done, what is chosen afterwards, and the words for how it went.
        let (work, chosen, done, failed): (Work, Option<String>, &str, &str) =
            match (self.doing, self.selected.clone()) {
                (Doing::Editing, Some(id)) => {
                    let to = id.clone();
                    (Box::pin(async move { core.write_custom_skill(to, text, true).await.map(|()| None) }), Some(id), "updated", "saveFailed")
                }
                (Doing::Drafting, _) if !name.is_empty() => {
                    let to = name.clone();
                    (Box::pin(async move { core.write_custom_skill(to, text, false).await.map(|()| None) }), Some(name), "created", "saveFailed")
                }
                (Doing::Copying, Some(from)) if !name.is_empty() => {
                    let to = name.clone();
                    (Box::pin(async move { core.duplicate_custom_skill(from, to).await.map(|()| None) }), Some(name), "duplicated", "duplicateFailed")
                }
                (Doing::Importing, _) if !name.is_empty() => (Box::pin(async move { core.import_custom_skill(name).await.map(Some) }), None, "imported", "importFailed"),
                (Doing::Drafting | Doing::Copying | Doing::Importing, _) => {
                    self.said = Some((needs_name.into(), true));
                    cx.notify();
                    return;
                }
                _ => return,
            };
        self.busy = true;
        self.said = None;
        let (done, failed) = (format!("CustomSkillsSettings.toasts.{done}"), format!("CustomSkillsSettings.toasts.{failed}"));
        let worked = self.core.spawn(work);
        cx.spawn(async move |this, cx| {
            let worked = worked.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match worked {
                    Ok(brought_in) => {
                        this.doing = Doing::Reading;
                        this.said = Some((this.catalog.t(&done).into(), false));
                        this.reload(cx);
                        if let Some(id) = brought_in.or(chosen) {
                            this.select(id, cx);
                            // Choosing clears what was said: said again, it stays.
                            this.said = Some((this.catalog.t(&done).into(), false));
                        }
                    }
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t(&failed)).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask whether the chosen skill is really to be removed.
    pub fn ask_to_remove(&mut self, cx: &mut Context<Self>) {
        if self.pack == Pack::Custom && self.selected.is_some() {
            self.removing = true;
            cx.notify();
        }
    }

    pub fn keep(&mut self, cx: &mut Context<Self>) {
        self.removing = false;
        cx.notify();
    }

    /// Remove the chosen skill from the store and from every agent that
    /// had it. It was asked about first.
    pub fn remove(&mut self, cx: &mut Context<Self>) {
        let (Some(id), true, false) = (self.selected.clone(), self.removing, self.busy) else { return };
        self.busy = true;
        self.removing = false;
        let core = self.core.clone();
        let removed = self.core.spawn(async move { core.delete_custom_skill(id).await });
        cx.spawn(async move |this, cx| {
            let removed = removed.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match removed {
                    Ok(()) => {
                        this.forget_choice();
                        this.said = Some((this.catalog.tf("CustomSkillsSettings.toasts.deleted", &[("count", 1usize.into())]).into(), false));
                        this.reload(cx);
                    }
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t("CustomSkillsSettings.toasts.deleteFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let listed = self.listed(cx);
        let rows: Vec<AnyElement> = listed
            .iter()
            .enumerate()
            .map(|(index, skill)| {
                let id = skill.id.clone();
                let chosen = self.selected.as_deref() == Some(skill.id.as_str());
                // How many of the agents have it.
                let given = self.links.iter().filter(|link| link.skill == skill.id && link.link == Link::On).count();
                v_flex()
                    .id(("pack-row", index))
                    .test_support()
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(chosen, |row| row.bg(theme.accent))
                    .hover(|row| row.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.select(id.clone(), cx)))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().min_w_0().truncate().text_sm().child(SharedString::from(skill.name.clone())))
                            .when(given > 0, |row| row.child(div().flex_none().text_xs().text_color(theme.success).child(format!("✓ {given}")))),
                    )
                    .children(skill.description.clone().map(|says| div().w_full().truncate().text_xs().text_color(muted).child(SharedString::from(says))))
                    .into_any_element()
            })
            .collect();
        let empty = rows.is_empty();
        let nothing: SharedString = match (self.loaded, self.skills.is_empty()) {
            (false, _) => self.catalog.t("SkillMatrix.loading").into(),
            (true, true) if self.pack == Pack::Custom => self.catalog.t("Native.packs.noneOfYourOwn").into(),
            (true, true) => self.catalog.t("SkillMatrix.empty").into(),
            (true, false) => self.catalog.t("SkillMatrix.emptySearch").into(),
        };
        v_flex()
            .flex_none()
            .w(px(300.))
            .gap_2()
            .child(div().id("pack-search").test_support().child(Input::new(&self.search).small()))
            .when(empty && self.failure.is_none(), |list| list.child(div().text_xs().text_color(muted).child(nothing)))
            .children(rows)
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let heading = |text: SharedString| div().text_sm().font_weight(FontWeight::SEMIBOLD).child(text);
        let said = self.said.clone().map(|(said, failed)| div().text_xs().text_color(if failed { theme.danger } else { theme.success }).child(said));
        let detail = v_flex().flex_1().min_w_0().gap_2();
        let buttons = |confirm: SharedString| {
            h_flex()
                .gap_2()
                .child(div().id("pack-confirm").test_support().child(
                    Button::new("pack-confirm-button").primary().small().label(confirm).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                ))
                .child(div().id("pack-cancel").test_support().child(
                    Button::new("pack-cancel-button").ghost().small().label(t("CustomSkillsSettings.actions.cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                ))
        };
        let name = || div().id("pack-name").test_support().child(Input::new(&self.name).small());
        let editor = || div().id("pack-text").test_support().font_family(mono.clone()).child(Textarea::new(&self.editor));
        match self.doing {
            Doing::Drafting => {
                return detail
                    .child(heading(t("CustomSkillsSettings.editor.createTitle")))
                    .child(div().text_xs().text_color(muted).child(t("CustomSkillsSettings.editor.description")))
                    .child(name())
                    .child(editor())
                    .child(buttons(t("CustomSkillsSettings.actions.save")))
                    .children(said)
            }
            Doing::Editing => {
                return detail.child(heading(t("CustomSkillsSettings.editor.editTitle"))).child(editor()).child(buttons(t("CustomSkillsSettings.actions.save"))).children(said);
            }
            Doing::Copying => {
                let of = self.catalog.tf("CustomSkillsSettings.duplicate.description", &[("id", self.selected.clone().unwrap_or_default().as_str().into())]);
                return detail
                    .child(heading(t("CustomSkillsSettings.duplicate.title")))
                    .child(div().text_xs().text_color(muted).child(of))
                    .child(name())
                    .child(buttons(t("CustomSkillsSettings.duplicate.confirm")))
                    .children(said);
            }
            Doing::Importing => {
                let from = h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().id("pack-path").test_support().flex_1().child(Input::new(&self.path).small()))
                    .child(Button::new("pack-browse-button").outline().small().label(t("Native.packs.browse")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.browse(cx))));
                return detail
                    .child(heading(t("CustomSkillsSettings.import.title")))
                    .child(div().text_xs().text_color(muted).child(t("Native.packs.importHint")))
                    .child(from)
                    .child(buttons(t("CustomSkillsSettings.actions.import")))
                    .children(said);
            }
            Doing::Reading => {}
        }
        let Some(skill) = self.selected.as_ref().and_then(|id| self.skills.iter().find(|skill| &skill.id == id)) else {
            return detail.child(div().text_sm().text_color(muted).child(t("Native.packs.choose"))).children(said);
        };
        let own = self.pack == Pack::Custom;
        let head = h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().truncate().child(heading(SharedString::from(skill.name.clone()))))
            .when(skill.changed, |head| head.child(div().flex_none().px_1().rounded_sm().bg(theme.muted).text_xs().text_color(muted).child(t("ExpertsSettings.badges.userModified"))))
            .when(own && !self.removing, |head| {
                head.child(div().id("pack-edit").test_support().child(
                    Button::new("pack-edit-button")
                        .outline()
                        .xsmall()
                        .label(t("CustomSkillsSettings.rowMenu.edit"))
                        .disabled(self.text.is_none() || self.busy)
                        .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
                ))
                .child(div().id("pack-copy").test_support().child(
                    Button::new("pack-copy-button").ghost().xsmall().label(t("CustomSkillsSettings.rowMenu.duplicate")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.copy(window, cx))),
                ))
                .child(div().id("pack-remove").test_support().child(
                    Button::new("pack-remove-button").ghost().xsmall().label(t("CustomSkillsSettings.rowMenu.delete")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.ask_to_remove(cx))),
                ))
            })
            .when(self.removing, |head| {
                head.child(div().flex_none().max_w(px(360.)).text_xs().text_color(theme.danger).child(self.catalog.tf("CustomSkillsSettings.delete.body", &[("count", 1usize.into())])))
                    .child(div().id("pack-remove-confirm").test_support().child(
                        Button::new("pack-remove-confirm-button").danger().xsmall().label(t("CustomSkillsSettings.delete.confirm")).on_click(cx.listener(|this, _, _, cx| this.remove(cx))),
                    ))
                    .child(Button::new("pack-keep-button").ghost().xsmall().label(t("CustomSkillsSettings.actions.cancel")).on_click(cx.listener(|this, _, _, cx| this.keep(cx))))
            });
        // One for each agent that takes skills: pressed, the agent has it.
        let (id, stored) = (skill.id.clone(), skill.stored);
        let agents = self.agents.iter().enumerate().filter_map(|(index, (agent, name))| {
            let (agent, link) = (*agent, self.link(&id, *agent)?);
            let in_the_way = matches!(link, Link::Elsewhere | Link::Blocked | Link::Broken);
            Some(
                div().id(("pack-agent", index)).test_support().child(
                    Button::new(("pack-agent-button", index))
                        .xsmall()
                        .selected(link == Link::On)
                        .when(link == Link::On, |button| button.primary())
                        .when(link != Link::On, |button| button.outline())
                        .label(match (link, in_the_way) {
                            (Link::On, _) => SharedString::from(format!("✓ {name}")),
                            (_, true) => SharedString::from(format!("{name} · {}", t(&format!("CustomSkillsSettings.states.{}", link.key())))),
                            _ => name.clone(),
                        })
                        .tooltip(t(&format!("CustomSkillsSettings.states.{}", link.key())))
                        .disabled(self.busy || (!stored && link != Link::On))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(agent, cx))),
                ),
            )
        });
        let detail = detail
            .child(head)
            .child(div().w_full().truncate().text_xs().text_color(muted).font_family(mono.clone()).child(SharedString::from(skill.id.clone())))
            .when(!stored, |detail| detail.child(div().id("pack-not-written").test_support().text_xs().text_color(theme.warning).child(t("Native.packs.notWritten"))))
            .child(div().text_xs().text_color(muted).child(t("SkillMatrix.detail.enableForAgents")))
            .child(h_flex().flex_wrap().gap_1().children(agents))
            .children(said);
        let Some(text) = self.text.as_deref() else { return detail.child(div().text_sm().text_color(muted).child(t("SkillMatrix.detail.loadingContent"))) };
        let (head, body) = crate::skills::parts(text);
        detail
            .child(div().pt_2().text_xs().text_color(muted).child(t("SkillMatrix.detail.preview")))
            .children(head.map(|head| div().p_2().rounded_md().bg(theme.muted).text_xs().font_family(mono.clone()).child(SharedString::from(head.to_string()))))
            .child(match body.trim().is_empty() {
                true => div().text_xs().text_color(muted).child(t("CustomSkillsSettings.editor.emptyBody")).into_any_element(),
                false => div().w_full().text_sm().child(TextView::markdown("pack-preview", body.to_string()).selectable(true)).into_any_element(),
            })
    }
}

impl Render for PacksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let muted = cx.theme().muted_foreground;
        let packs = Pack::ALL.map(|pack| {
            let chosen = self.pack == pack;
            div().id(SharedString::from(format!("pack-{}", pack.key()))).test_support().child(
                Button::new(SharedString::from(format!("pack-button-{}", pack.key())))
                    .xsmall()
                    .selected(chosen)
                    .when(chosen, |button| button.outline())
                    .when(!chosen, |button| button.ghost())
                    .label(t(&format!("SkillPacksSettings.tabs.{}", pack.key())))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_pack(pack, cx))),
            )
        });
        let own = self.pack == Pack::Custom;
        let tools = h_flex()
            .gap_1()
            .children(packs)
            .child(div().flex_1())
            .when(own, |bar| {
                bar.child(div().id("pack-new").test_support().child(
                    Button::new("pack-new-button").outline().xsmall().label(t("CustomSkillsSettings.actions.new")).on_click(cx.listener(|this, _, window, cx| this.draft(window, cx))),
                ))
                .child(div().id("pack-import").test_support().child(
                    Button::new("pack-import-button").ghost().xsmall().label(t("CustomSkillsSettings.actions.import")).on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
                ))
            })
            .child(div().id("pack-refresh").test_support().child(
                Button::new("pack-refresh-button").ghost().xsmall().label(t("SkillPacksSettings.actions.refresh")).on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            ));
        let list = self.render_list(cx).into_any_element();
        let detail = self.render_detail(cx).into_any_element();
        v_flex()
            .w_full()
            .gap_3()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("SkillPacksSettings.title")))
            .child(div().text_xs().text_color(muted).child(t("Native.packs.description")))
            .child(tools)
            .children(self.failure.clone().map(|why| div().text_xs().text_color(cx.theme().danger).child(why)))
            .child(h_flex().w_full().gap_4().items_start().child(list).child(detail))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{found, owns_the_store, Link, Pack, PackSkill};

    #[test]
    fn the_store_is_only_written_by_a_run_whose_home_it_is() {
        let home = Some(Path::new("/home/u"));
        assert!(owns_the_store(Some(Path::new("/home/u/.codeg")), home));
        // Development and smoke runs keep their home with their data.
        for other in ["/data/scratch", "/home/u/.codeg/x", "/home/u", "/home/other/.codeg", ""] {
            assert!(!owns_the_store(Some(Path::new(other)), home), "{other}");
        }
        assert!(!owns_the_store(None, home) && !owns_the_store(Some(Path::new("/home/u/.codeg")), None));
    }

    #[test]
    fn a_search_looks_at_the_name_the_id_and_the_description() {
        let skill = PackSkill { id: "writing-plans".into(), name: "编写计划".into(), description: Some("Turns a spec into steps".into()), category: Some("planning".into()), stored: true, changed: false };
        for query in ["", " ", "计划", "WRITING", "spec"] {
            assert!(found(&skill, query), "{query:?}");
        }
        assert!(!found(&skill, "planning"), "what it is filed under is not what it is called");
    }

    #[test]
    fn every_pack_and_every_state_has_its_words() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for pack in Pack::ALL {
            assert!(catalog.has(&format!("SkillPacksSettings.tabs.{}", pack.key())), "{pack:?}");
        }
        for link in [Link::Off, Link::On, Link::Elsewhere, Link::Blocked, Link::Broken] {
            assert!(catalog.has(&format!("CustomSkillsSettings.states.{}", link.key())), "{link:?}");
        }
        for key in ["description", "importHint", "pathPlaceholder", "browse", "notWritten", "choose", "noneOfYourOwn"] {
            assert!(catalog.has(&format!("Native.packs.{key}")), "{key}");
        }
        assert!(crate::skills::parts(super::NEW_SKILL).0.is_some(), "a new skill starts with a head");
    }
}
