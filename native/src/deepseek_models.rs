//! DeepSeek's list of models, under its form on the config page.
//!
//! What a DeepSeek session can switch to is the `llm-deepseek.models` list
//! of the harness's settings document (`$DSH_HOME/settings.yaml`, by default
//! `~/.dsh/settings.yaml`), read when the agent starts: a save reaches the
//! sessions started after it. With no list stored, the agent's own is used,
//! and that is what is shown; saving it pins it. The list is advisory: a
//! request naming another model still goes out.
//!
//! The core reads and writes it (`deepseek_settings`, already public): it
//! leaves the rest of the document and its comments alone, checks the list
//! by the agent's own rules, and takes the key out for an empty list, which
//! is how the agent's own list is used again. A document it cannot read is
//! not written from here. A stored list the agent refuses is said, and
//! can be mended and saved: until it is, sessions use the agent's own list.
//!
//! Each row is a model: its id, the name the picker shows, its context
//! window, and under "more" its description, its output cap, and whether it
//! takes images, with the two limits on them. An empty number is the agent's
//! default. What the form does not show of a model (how its system prompt is
//! sent) is kept as it was read.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::commands::deepseek_settings::{DeepSeekCatalogModel, DeepSeekImagePixelBudget, DeepSeekModelCatalog};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::agent_forms::Saved;
use crate::core::Core;
use crate::i18n::{Arg, Catalog};

/// What a session starts on when its environment names none.
pub const DEFAULT_LAUNCH_MODEL: &str = "deepseek-flash";
/// What names another one.
pub const LAUNCH_MODEL_ENV: &str = "DEEPSEEK_ACP_MODEL";
/// The agent checks its numbers as JavaScript's safe integers.
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const LOW: &str = "low";

/// A row as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typed {
    pub id: String,
    pub name: String,
    pub context: String,
    pub description: String,
    pub max_tokens: String,
    pub images: bool,
    /// The low-detail tier, rather than a number of pixels.
    pub low: bool,
    pub pixels: String,
    pub bytes: String,
}

/// What a stored model shows as.
pub fn typed_of(model: &DeepSeekCatalogModel) -> Typed {
    let number = |number: Option<u64>| number.map(|number| number.to_string()).unwrap_or_default();
    let images = model.input_modalities.as_deref().is_some_and(|modalities| modalities.iter().any(|modality| modality == "image"));
    Typed {
        id: model.id.clone(),
        name: model.name.clone().unwrap_or_default(),
        context: number(model.context_window),
        description: model.description.clone().unwrap_or_default(),
        max_tokens: number(model.max_tokens),
        images,
        low: matches!(&model.image_pixel_budget, Some(DeepSeekImagePixelBudget::Named(name)) if name == LOW),
        pixels: match &model.image_pixel_budget {
            Some(DeepSeekImagePixelBudget::Pixels(pixels)) => pixels.to_string(),
            _ => String::new(),
        },
        bytes: number(model.image_max_bytes),
    }
}

/// A number as typed: `Some(None)` for empty, the agent's default; else it
/// must be a whole number above nought that the agent can hold, and is
/// `None` when it is not.
pub fn count(typed: &str) -> Option<Option<u64>> {
    match typed.trim() {
        "" => Some(None),
        typed => typed.parse::<u64>().ok().filter(|number| (1..=MAX_SAFE_INTEGER).contains(number)).map(Some),
    }
}

/// What is wrong with a list: the first thing, as the web front end says
/// it; a row half typed would otherwise be said six times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Issue {
    MissingId(usize),
    DuplicateId(usize, String),
    BadContextWindow(usize, String),
    BadMaxTokens(usize, String),
    BadImageLimit(usize, String),
}

impl Issue {
    /// The catalog's key for it, under `DeepSeekModelEditor`, and the id it names.
    pub fn words(&self) -> (&'static str, Option<&str>) {
        match self {
            Issue::MissingId(_) => ("errorMissingId", None),
            Issue::DuplicateId(_, id) => ("errorDuplicateId", Some(id)),
            Issue::BadContextWindow(_, id) => ("errorBadContextWindow", Some(id)),
            Issue::BadMaxTokens(_, id) => ("errorBadMaxTokens", Some(id)),
            Issue::BadImageLimit(_, id) => ("errorBadImageLimit", Some(id)),
        }
    }
}

pub fn issue_of(rows: &[Typed]) -> Option<Issue> {
    let mut seen = std::collections::HashSet::new();
    for (index, row) in rows.iter().enumerate() {
        let id = row.id.trim().to_string();
        if id.is_empty() {
            return Some(Issue::MissingId(index));
        }
        if !seen.insert(id.clone()) {
            return Some(Issue::DuplicateId(index, id));
        }
        if count(&row.context).is_none() {
            return Some(Issue::BadContextWindow(index, id));
        }
        if count(&row.max_tokens).is_none() {
            return Some(Issue::BadMaxTokens(index, id));
        }
        // The image limits count only where the model takes images: they are dropped otherwise.
        if row.images && ((!row.low && count(&row.pixels).is_none()) || count(&row.bytes).is_none()) {
            return Some(Issue::BadImageLimit(index, id));
        }
    }
    None
}

/// The model a row makes, as the web front end stores it: trimmed, with
/// what is empty left out, and the image limits only on a model that takes
/// images. What the form does not show is kept from the model it was read as.
pub fn model_of(row: &Typed, kept: Option<&DeepSeekCatalogModel>) -> DeepSeekCatalogModel {
    let text = |typed: &str| Some(typed.trim().to_string()).filter(|typed| !typed.is_empty());
    let number = |typed: &str| count(typed).flatten();
    // A model read as taking images alone keeps that; text-only is said by saying nothing.
    let image_only = kept.and_then(|kept| kept.input_modalities.as_ref()).is_some_and(|modalities| !modalities.iter().any(|modality| modality == "text"));
    DeepSeekCatalogModel {
        id: row.id.trim().to_string(),
        name: text(&row.name),
        description: text(&row.description),
        context_window: number(&row.context),
        max_tokens: number(&row.max_tokens),
        input_modalities: row.images.then(|| if image_only { vec!["image".to_string()] } else { vec!["text".to_string(), "image".to_string()] }),
        image_pixel_budget: row.images.then(|| if row.low { Some(DeepSeekImagePixelBudget::Named(LOW.to_string())) } else { number(&row.pixels).map(DeepSeekImagePixelBudget::Pixels) }).flatten(),
        image_max_bytes: row.images.then(|| number(&row.bytes)).flatten(),
        system_prompt_update: kept.and_then(|kept| kept.system_prompt_update.clone()),
        image_detail: None,
    }
}

/// Whether what is shown would store something other than what is stored.
pub fn changed(rows: &[(Typed, Option<DeepSeekCatalogModel>)], stored: &[DeepSeekCatalogModel]) -> bool {
    let now: Vec<_> = rows.iter().map(|(row, kept)| model_of(row, kept.as_ref())).collect();
    let before: Vec<_> = stored.iter().map(|model| model_of(&typed_of(model), Some(model))).collect();
    now != before
}

/// What is said under the list, when nothing is wrong with it: that one
/// model leaves no picker, and that the model sessions start on is missing.
pub fn notes(ids: &[String], launch: &str) -> (bool, bool) {
    (ids.len() == 1, !ids.is_empty() && !ids.iter().any(|id| id.trim() == launch))
}

struct Row {
    id: Entity<InputState>,
    name: Entity<InputState>,
    context: Entity<InputState>,
    description: Entity<InputState>,
    max_tokens: Entity<InputState>,
    pixels: Entity<InputState>,
    bytes: Entity<InputState>,
    images: bool,
    low: bool,
    /// The model it was read as, for what the form does not show.
    kept: Option<DeepSeekCatalogModel>,
    /// Whether its "more" is open.
    open: bool,
}

pub struct DeepSeekModels {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    read: Option<DeepSeekModelCatalog>,
    rows: Vec<Row>,
    /// The model new sessions start on.
    launch: String,
    busy: bool,
    said: Option<(SharedString, bool)>,
}

impl EventEmitter<Saved> for DeepSeekModels {}

impl DeepSeekModels {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>) -> Self {
        Self { core, catalog, read: None, rows: Vec::new(), launch: DEFAULT_LAUNCH_MODEL.to_string(), busy: false, said: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    fn t(&self, key: &str) -> SharedString {
        self.catalog.t(&format!("DeepSeekModelEditor.{key}")).into()
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(said, failed)| (*failed, said.to_string()))
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn read(&self) -> Option<&DeepSeekModelCatalog> {
        self.read.as_ref()
    }

    /// Show the list as the core read it, and the model sessions start on
    /// (what DeepSeek's environment names, or its own).
    pub fn set(&mut self, read: &DeepSeekModelCatalog, launch: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.rows = read.models.iter().map(|model| self.row(Some(model), window, cx)).collect();
        self.read = Some(read.clone());
        self.launch = launch.map(str::trim).filter(|launch| !launch.is_empty()).unwrap_or(DEFAULT_LAUNCH_MODEL).to_string();
        cx.notify();
    }

    fn row(&self, model: Option<&DeepSeekCatalogModel>, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let typed = model.map(typed_of).unwrap_or_default();
        let inherit = self.t("placeholderInherit");
        let mut input = |value: &str, placeholder: SharedString, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(value.to_string(), window, cx);
                state
            })
        };
        Row {
            id: input(&typed.id, self.t("placeholderId"), cx),
            name: input(&typed.name, self.t("placeholderName"), cx),
            context: input(&typed.context, self.t("fieldContextWindow"), cx),
            description: input(&typed.description, SharedString::default(), cx),
            max_tokens: input(&typed.max_tokens, inherit.clone(), cx),
            pixels: input(&typed.pixels, inherit.clone(), cx),
            bytes: input(&typed.bytes, inherit, cx),
            images: typed.images,
            low: typed.low,
            kept: model.cloned(),
            open: false,
        }
    }

    /// The rows as typed, with the models they were read as.
    pub fn typed(&self, cx: &App) -> Vec<(Typed, Option<DeepSeekCatalogModel>)> {
        let value = |input: &Entity<InputState>| input.read(cx).value().to_string();
        self.rows
            .iter()
            .map(|row| {
                let typed = Typed {
                    id: value(&row.id),
                    name: value(&row.name),
                    context: value(&row.context),
                    description: value(&row.description),
                    max_tokens: value(&row.max_tokens),
                    images: row.images,
                    low: row.low,
                    pixels: value(&row.pixels),
                    bytes: value(&row.bytes),
                };
                (typed, row.kept.clone())
            })
            .collect()
    }

    /// Whether a save is offered: the document is one the core can read and
    /// the list has nothing wrong with it; and it would change something, or
    /// pin the agent's own list, or mend a stored one the agent refuses.
    pub fn can_save(&self, cx: &App) -> bool {
        let Some(read) = &self.read else { return false };
        let typed = self.typed(cx);
        let rows: Vec<Typed> = typed.iter().map(|(row, _)| row.clone()).collect();
        read.error.is_none() && issue_of(&rows).is_none() && !self.busy && (changed(&typed, &read.models) || !read.configured || read.invalid.is_some())
    }

    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.row(None, window, cx);
        self.rows.push(row);
        cx.notify();
    }

    pub fn remove(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.rows.len() {
            self.rows.remove(at);
            cx.notify();
        }
    }

    pub fn toggle_open(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(at) {
            row.open = !row.open;
            cx.notify();
        }
    }

    /// Images on or off. Off, its limits go: the agent refuses them on a model that takes no images.
    pub fn set_images(&mut self, at: usize, images: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get_mut(at) else { return };
        row.images = images;
        if !images {
            row.low = false;
            for input in [&row.pixels, &row.bytes] {
                input.update(cx, |state, cx| state.set_value("", window, cx));
            }
        }
        cx.notify();
    }

    /// The low-detail tier, or a number of pixels: back to a number, the box is empty, the agent's default.
    pub fn set_low(&mut self, at: usize, low: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get_mut(at) else { return };
        row.low = low;
        row.pixels.update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    /// Store the list as shown. An empty one is the agent's own again.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        let models: Vec<DeepSeekCatalogModel> = self.typed(cx).iter().map(|(row, kept)| model_of(row, kept.as_ref())).collect();
        self.write(Some(models), "toastSaved", cx);
    }

    /// Take the stored list out: the agent's own is used again.
    pub fn restore(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.write(None, "toastRestored", cx);
        }
    }

    fn write(&mut self, models: Option<Vec<DeepSeekCatalogModel>>, done: &'static str, cx: &mut Context<Self>) {
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        let written = self.core.spawn(async move { core.set_deepseek_models(models).await });
        cx.spawn(async move |this, cx| {
            let written = written.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match written {
                    Ok(()) => (this.t(done), false),
                    Err(error) => (format!("{}: {error}", this.t("toastSaveFailed")).into(), true),
                });
                cx.emit(Saved);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for DeepSeekModels {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning, danger, success, mono, border) = (theme.muted_foreground, theme.warning, theme.danger, theme.success, theme.mono_font_family.clone(), theme.border);
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let head = v_flex()
            .pt_2()
            .gap_1()
            .child(h_flex().gap_2().items_center().child(div().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("title"))).when(self.read.as_ref().is_some_and(|read| !read.configured && read.error.is_none()), |line| {
                line.child(div().px_2().rounded_full().border_1().border_color(border).text_xs().text_color(muted).child(self.t("inheritedBadge")))
            }))
            .child(label(self.t("description")));
        let Some(read) = self.read.clone() else {
            return v_flex().gap_2().child(head).child(label(self.t("loading"))).into_any_element();
        };
        // A document the core cannot read is not written from here.
        if let Some(error) = &read.error {
            return v_flex()
                .gap_2()
                .child(head)
                .child(
                    v_flex()
                        .id("deepseek-models-unreadable")
                        .test_support()
                        .gap_1()
                        .text_xs()
                        .text_color(warning)
                        .child(self.t("unreadable"))
                        .child(div().font_family(mono.clone()).child(SharedString::from(error.clone())))
                        .child(div().font_family(mono).child(SharedString::from(read.path.clone()))),
                )
                .into_any_element();
        }
        let typed = self.typed(cx);
        let rows: Vec<Typed> = typed.iter().map(|(row, _)| row.clone()).collect();
        let issue = issue_of(&rows);
        let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        let (single, launch_missing) = notes(&ids, &self.launch);
        let can_save = self.can_save(cx);
        let chip = |id: (&'static str, usize), on: bool, name: SharedString| Button::new(id).xsmall().selected(on).when(on, |button| button.outline()).when(!on, |button| button.ghost()).label(name).disabled(self.busy);
        let row_views: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let field = |id: &'static str, name: SharedString, input: &Entity<InputState>| v_flex().gap_1().flex_1().child(label(name)).child(div().id((id, index)).test_support().child(Input::new(input).xsmall()));
                let more = v_flex()
                    .gap_2()
                    .child(field("deepseek-model-description", self.t("fieldDescription"), &row.description))
                    .child(field("deepseek-model-max-tokens", self.t("fieldMaxTokens"), &row.max_tokens))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(label(self.t("fieldAcceptsImages")))
                            .child(div().id(("deepseek-model-images", index)).test_support().child(chip(("deepseek-model-images-button", index), row.images, SharedString::from(if row.images { "☑" } else { "☐" })).on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let images = !this.rows.get(index).is_some_and(|row| row.images);
                                    this.set_images(index, images, window, cx)
                                },
                            )))),
                    )
                    .when(row.images, |more| {
                        more.child(
                            v_flex()
                                .gap_1()
                                .child(label(self.t("fieldImagePixelBudget")))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child(div().id(("deepseek-model-pixels-count", index)).test_support().child(chip(("deepseek-model-pixels-count-button", index), !row.low, self.t("imageBudgetPixels")).on_click(cx.listener(move |this, _, window, cx| this.set_low(index, false, window, cx)))))
                                        .child(div().id(("deepseek-model-pixels-low", index)).test_support().child(chip(("deepseek-model-pixels-low-button", index), row.low, self.t("imageBudgetLow")).on_click(cx.listener(move |this, _, window, cx| this.set_low(index, true, window, cx))))),
                                )
                                .when(!row.low, |budget| budget.child(div().id(("deepseek-model-pixels", index)).test_support().child(Input::new(&row.pixels).xsmall()))),
                        )
                        .child(field("deepseek-model-bytes", self.t("fieldImageMaxBytes"), &row.bytes))
                    });
                v_flex()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_end()
                            .child(field("deepseek-model-id", self.t("fieldId"), &row.id))
                            .child(field("deepseek-model-name", self.t("fieldName"), &row.name))
                            .child(div().w_32().child(field("deepseek-model-context", self.t("fieldContextWindow"), &row.context)))
                            .child(div().id(("deepseek-model-remove", index)).test_support().child(
                                Button::new(("deepseek-model-remove-button", index)).ghost().xsmall().label(self.t("remove")).disabled(self.busy).on_click(cx.listener(move |this, _, _, cx| this.remove(index, cx))),
                            )),
                    )
                    .child(h_flex().child(div().id(("deepseek-model-more", index)).test_support().child(
                        Button::new(("deepseek-model-more-button", index)).ghost().xsmall().label(SharedString::from(format!("{} {}", if row.open { "▾" } else { "▸" }, self.t("advanced")))).on_click(cx.listener(move |this, _, _, cx| this.toggle_open(index, cx))),
                    )))
                    .when(row.open, |view| view.child(more))
                    .into_any_element()
            })
            .collect();
        let words = issue.as_ref().map(|issue| {
            let (key, id) = issue.words();
            let key = format!("DeepSeekModelEditor.{key}");
            SharedString::from(match id {
                Some(id) => self.catalog.tf(&key, &[("id", Arg::from(id))]),
                None => self.catalog.t(&key),
            })
        });
        let launch_words = self.catalog.tf("DeepSeekModelEditor.warnLaunchModelMissing", &[("model", Arg::from(self.launch.as_str())), ("variable", Arg::from(LAUNCH_MODEL_ENV))]);
        v_flex()
            .gap_2()
            .child(head)
            .children(read.invalid.clone().map(|invalid| {
                v_flex().id("deepseek-models-invalid").test_support().gap_1().text_xs().text_color(warning).child(self.t("invalidStored")).child(div().font_family(mono.clone()).child(SharedString::from(invalid)))
            }))
            .when(self.rows.is_empty(), |list| list.child(label(self.t("empty"))))
            .children(row_views)
            .child(h_flex().child(div().id("deepseek-model-add").test_support().child(
                Button::new("deepseek-model-add-button").outline().xsmall().label(self.t("addModel")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            )))
            .children(words.map(|words| div().id("deepseek-models-issue").test_support().text_xs().text_color(danger).child(words)))
            .when(issue.is_none() && single, |list| list.child(label(self.t("warnSingleModel"))))
            .when(issue.is_none() && launch_missing, |list| list.child(div().id("deepseek-models-launch-missing").test_support().child(label(launch_words.into()))))
            .child(label(SharedString::from(format!("{} {}", self.t(if read.configured { "storedHint" } else { "inheritedHint" }), read.path))))
            .child(
                h_flex()
                    .gap_2()
                    .when(read.configured, |line| {
                        line.child(div().id("deepseek-models-restore").test_support().child(
                            Button::new("deepseek-models-restore-button").outline().small().label(self.t("restoreDefaults")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.restore(cx))),
                        ))
                    })
                    .child(div().id("deepseek-models-save").test_support().child(
                        Button::new("deepseek-models-save-button").primary().small().label(self.t(if self.busy { "saving" } else { "save" })).disabled(!can_save).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )),
            )
            .children(self.said.clone().map(|(said, failed)| div().id("deepseek-models-said").test_support().text_xs().text_color(if failed { danger } else { success }).child(said)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use codeg_lib::commands::deepseek_settings::{default_models, DeepSeekCatalogModel, DeepSeekImagePixelBudget};

    use super::{changed, count, issue_of, model_of, notes, typed_of, Issue, Typed};

    fn typed(id: &str) -> Typed {
        Typed { id: id.into(), ..Default::default() }
    }

    #[test]
    fn a_list_is_judged_by_the_agent_s_rules_first_thing_first() {
        assert_eq!((count(""), count(" 128000 "), count("0"), count("1.5"), count("-3"), count("x")), (Some(None), Some(Some(128_000)), None, None, None, None));
        assert_eq!(count("9007199254740992"), None);
        assert_eq!(issue_of(&[typed("a"), typed(" ")]), Some(Issue::MissingId(1)));
        assert_eq!(issue_of(&[typed("a"), typed(" a ")]), Some(Issue::DuplicateId(1, "a".into())));
        assert_eq!(issue_of(&[Typed { context: "0".into(), ..typed("a") }]), Some(Issue::BadContextWindow(0, "a".into())));
        assert_eq!(issue_of(&[Typed { max_tokens: "lots".into(), ..typed("a") }]), Some(Issue::BadMaxTokens(0, "a".into())));
        // Image limits count only on a model that takes images, and a pixel count only off the low tier.
        assert_eq!(issue_of(&[Typed { bytes: "0".into(), ..typed("a") }]), None);
        assert_eq!(issue_of(&[Typed { images: true, bytes: "0".into(), ..typed("a") }]), Some(Issue::BadImageLimit(0, "a".into())));
        assert_eq!(issue_of(&[Typed { images: true, low: true, pixels: "x".into(), ..typed("a") }]), None);
        assert_eq!(issue_of(&[]), None);
    }

    #[test]
    fn a_row_is_stored_trimmed_with_what_is_not_shown_kept() {
        let flash = &default_models()[0];
        let round = model_of(&typed_of(flash), Some(flash));
        assert_eq!(&round, flash, "read and stored again, the agent's own model is unchanged");
        assert!(!changed(&default_models().iter().map(|model| (typed_of(model), Some(model.clone()))).collect::<Vec<_>>(), &default_models()));
        // Images off: the limits go, and the way its system prompt is sent stays.
        let off = model_of(&Typed { images: false, ..typed_of(flash) }, Some(flash));
        assert_eq!((off.input_modalities, off.image_pixel_budget, off.image_max_bytes, off.system_prompt_update.as_deref()), (None, None, None, Some("in-history")));
        let low = model_of(&Typed { low: true, ..typed_of(flash) }, Some(flash));
        assert_eq!(low.image_pixel_budget, Some(DeepSeekImagePixelBudget::Named("low".into())));
        let new = model_of(&Typed { id: " my-model ".into(), name: "  ".into(), context: "128000".into(), images: true, ..Default::default() }, None);
        assert_eq!(new, DeepSeekCatalogModel { id: "my-model".into(), name: None, description: None, context_window: Some(128_000), max_tokens: None, input_modalities: Some(vec!["text".into(), "image".into()]), image_pixel_budget: None, image_max_bytes: None, system_prompt_update: None, image_detail: None });
        assert!(changed(&[(typed("my-model"), None)], &default_models()));
        assert_eq!(typed_of(&low).pixels, "");
    }

    #[test]
    fn what_is_said_under_the_list() {
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(notes(&ids(&["deepseek-flash"]), "deepseek-flash"), (true, false));
        assert_eq!(notes(&ids(&["a", "b"]), "deepseek-flash"), (false, true));
        assert_eq!(notes(&[], "deepseek-flash"), (false, false));
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for key in [
            "title", "description", "inheritedBadge", "inheritedHint", "storedHint", "unreadable", "invalidStored", "loading", "empty", "addModel", "remove", "advanced", "save", "saving", "restoreDefaults", "fieldId", "fieldName",
            "fieldContextWindow", "fieldDescription", "fieldMaxTokens", "fieldAcceptsImages", "fieldImagePixelBudget", "imageBudgetPixels", "imageBudgetLow", "fieldImageMaxBytes", "placeholderId", "placeholderName",
            "placeholderInherit", "errorMissingId", "errorDuplicateId", "errorBadContextWindow", "errorBadMaxTokens", "errorBadImageLimit", "warnSingleModel", "warnLaunchModelMissing", "toastSaved", "toastRestored", "toastSaveFailed",
        ] {
            assert!(catalog.has(&format!("DeepSeekModelEditor.{key}")), "{key}");
        }
    }
}
