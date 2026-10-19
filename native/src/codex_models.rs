//! Codex's models, as a model provider for Codex keeps them.
//!
//! Codex offers the models of its own catalog. Through a provider it can be
//! offered others besides, and fewer of its own: what is stored is only
//! what differs from that catalog (models of the user's making, and the
//! official ones taken out), in the compact form the web front end stores
//! it in (`CodexModelConfig`, the core's type). The core expands it into a
//! whole catalog for Codex when the provider is used. A model of the user's
//! making is made on the pattern of an official one (its `base`), whose
//! long fields (instructions, tools, limits) it takes; what it changes of
//! them are its `overrides`.
//!
//! The official models are the core's: those the installed Codex printed
//! when last asked (kept under the application's home), else the list the
//! application comes with. Asking the installed Codex again runs it, so only
//! the program does that.
//!
//! Once anything differs, the application writes Codex's whole model table,
//! and models Codex adds later are not offered until the list is read again
//! and saved: the page says so, as the web front end does.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::acp::codex_model_catalog::{CodexCustomEntry, CodexModelConfig};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Map, Value};

use crate::core::Core;
use crate::i18n::Catalog;

/// The overrides that make a model cloned from a GPT one speak plain OpenAI
/// Responses, which is all a gateway of somebody else's serves: no code-mode
/// tools, no multi-agent dialect, no responses-lite, no freeform patch tool.
pub fn compat_overrides() -> [(&'static str, Value); 5] {
    [
        ("tool_mode", Value::Null),
        ("multi_agent_version", Value::Null),
        ("use_responses_lite", Value::Bool(false)),
        ("apply_patch_tool_type", Value::Null),
        ("supports_image_detail_original", Value::Bool(false)),
    ]
}

/// An official model, as the editor lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Official {
    pub slug: String,
    pub name: String,
    pub context: Option<u64>,
}

fn slug_of(model: &Value) -> Option<&str> {
    model.get("slug").and_then(Value::as_str).filter(|slug| !slug.is_empty())
}

/// Whether Codex offers a model in its picker: retired ones are kept, hidden.
fn listable(model: &Value) -> bool {
    model.get("visibility").and_then(Value::as_str).is_none_or(|visibility| visibility == "list")
}

/// The official models Codex offers, in the catalog's order.
pub fn officials(catalog: &[Value]) -> Vec<Official> {
    catalog
        .iter()
        .filter(|model| listable(model))
        .filter_map(|model| {
            let slug = slug_of(model)?.to_string();
            let name = model.get("display_name").and_then(Value::as_str).filter(|name| !name.trim().is_empty()).unwrap_or(&slug).to_string();
            Some(Official { name, context: model.get("context_window").and_then(Value::as_u64), slug })
        })
        .collect()
}

/// Keys of a JSON value in order, at every depth: what is stored compares
/// equal to what was read whenever nothing was changed.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|key| (key.clone(), sorted(&map[key]))).collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// What is stored: the models of the user's making with a name, the
/// official ones taken out (each once, in order), and the default as it was
/// chosen. Nothing at all when nothing differs from Codex's own catalog,
/// which hands the catalog back to Codex. The same text the web front end
/// stores for the same list.
pub fn stored(config: &CodexModelConfig) -> Option<String> {
    let customs: Vec<CodexCustomEntry> = config
        .customs
        .iter()
        .filter(|custom| !custom.slug.trim().is_empty())
        .map(|custom| {
            let slug = custom.slug.trim().to_string();
            let overrides = match sorted(&Value::Object(custom.overrides.clone())) {
                Value::Object(map) => map,
                _ => Map::new(),
            };
            CodexCustomEntry {
                display_name: custom.display_name.as_deref().map(str::trim).filter(|name| !name.is_empty()).map(str::to_string),
                context_window: custom.context_window,
                base: Some(custom.base.trim()).filter(|base| !base.is_empty()).unwrap_or(&slug).to_string(),
                slug,
                overrides,
            }
        })
        .collect();
    let mut excluded: Vec<String> = config.excluded_officials.iter().map(|slug| slug.trim().to_string()).filter(|slug| !slug.is_empty()).collect();
    excluded.sort();
    excluded.dedup();
    if customs.is_empty() && excluded.is_empty() {
        return None;
    }
    let default = config.default.as_deref().map(str::trim).filter(|slug| !slug.is_empty()).map(str::to_string);
    serde_json::to_string(&CodexModelConfig { customs, excluded_officials: excluded, default }).ok()
}

/// The list with removals that name no model Codex still offers taken out:
/// Codex retires a model by hiding it, and a removal of one would keep the
/// application writing Codex's whole table for nothing. With no catalog to
/// tell by, nothing is taken out.
pub fn pruned(config: &CodexModelConfig, catalog: &[Value]) -> CodexModelConfig {
    let offered: Vec<&str> = catalog.iter().filter(|model| listable(model)).filter_map(slug_of).collect();
    let mut pruned = config.clone();
    if !offered.is_empty() {
        pruned.excluded_officials.retain(|slug| offered.contains(&slug.as_str()));
    }
    pruned
}

/// Whether the list differs from Codex's own catalog in a way that counts.
pub fn customized(config: &CodexModelConfig, catalog: &[Value]) -> bool {
    !config.customs.is_empty() || !pruned(config, catalog).excluded_officials.is_empty()
}

/// The model that is the default: the one chosen where it is offered, else
/// the first of the user's, else the first official one that is offered.
pub fn effective_default(config: &CodexModelConfig, catalog: &[Value]) -> Option<String> {
    let shown: Vec<String> = officials(catalog).into_iter().map(|official| official.slug).filter(|slug| !config.excluded_officials.contains(slug)).collect();
    let offered = |slug: &str| config.customs.iter().any(|custom| custom.slug == slug) || shown.iter().any(|shown| shown == slug);
    config
        .default
        .clone()
        .filter(|slug| offered(slug))
        .or_else(|| config.customs.first().map(|custom| custom.slug.clone()).filter(|slug| !slug.is_empty()))
        .or_else(|| shown.first().cloned())
}

/// A model's overrides with the compatible set put in (`on`) or taken out.
/// A value the base already has is no override: what is stored stays as
/// small as it can be.
pub fn with_compat(overrides: &Map<String, Value>, base: &Value, on: bool) -> Map<String, Value> {
    let mut overrides = overrides.clone();
    for (key, value) in compat_overrides() {
        match on && base.get(key) != Some(&value) && !(value.is_null() && base.get(key).is_none()) {
            true => {
                overrides.insert(key.to_string(), value);
            }
            false => {
                overrides.remove(key);
            }
        }
    }
    overrides
}

/// Whether a model speaks plain OpenAI Responses: what it overrides, else
/// what its base has, is the compatible set for every key of it.
pub fn is_compat(overrides: &Map<String, Value>, base: &Value) -> bool {
    compat_overrides().into_iter().all(|(key, value)| overrides.get(key).or_else(|| base.get(key)).unwrap_or(&Value::Null) == &value)
}

/// One model of the user's making, as the editor holds it.
struct Row {
    slug: Entity<InputState>,
    name: Entity<InputState>,
    context: Entity<InputState>,
    base: String,
    overrides: Map<String, Value>,
}

pub struct CodexModelsEditor {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// Codex's own catalog: every model of it, the hidden ones too (a base can be one).
    models: Vec<Value>,
    loaded: bool,
    refreshing: bool,
    rows: Vec<Row>,
    excluded: Vec<String>,
    default: Option<String>,
    failure: Option<SharedString>,
}

impl CodexModelsEditor {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>) -> Self {
        Self { core, catalog, models: Vec::new(), loaded: false, refreshing: false, rows: Vec::new(), excluded: Vec::new(), default: None, failure: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    fn t(&self, key: &str) -> SharedString {
        self.catalog.t(&format!("CodexModelEditor.{key}")).into()
    }

    /// Show what a provider stores: its text, read the way the core reads it.
    pub fn set(&mut self, stored: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let config = codeg_lib::acp::codex_model_catalog::parse_model_config(stored);
        self.rows = config.customs.iter().map(|custom| self.row(custom, window, cx)).collect();
        self.excluded = config.excluded_officials;
        self.default = config.default;
        self.read(false, cx);
        cx.notify();
    }

    fn row(&self, custom: &CodexCustomEntry, window: &mut Window, cx: &mut Context<Self>) -> Row {
        let mut input = |value: String, placeholder: SharedString, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                state.set_value(value, window, cx);
                state
            })
        };
        Row {
            slug: input(custom.slug.clone(), self.t("slugPlaceholder"), cx),
            name: input(custom.display_name.clone().unwrap_or_default(), self.t("displayNamePlaceholder"), cx),
            context: input(custom.context_window.map(|context| context.to_string()).unwrap_or_default(), self.t("contextWindow"), cx),
            base: custom.base.clone(),
            overrides: custom.overrides.clone(),
        }
    }

    /// The list as it is now, in the core's form.
    pub fn config(&self, cx: &App) -> CodexModelConfig {
        let customs = self
            .rows
            .iter()
            .map(|row| {
                let typed = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
                CodexCustomEntry {
                    slug: typed(&row.slug),
                    display_name: Some(typed(&row.name)).filter(|name| !name.is_empty()),
                    context_window: typed(&row.context).parse().ok().filter(|context| *context > 0),
                    base: row.base.clone(),
                    overrides: row.overrides.clone(),
                }
            })
            .collect();
        pruned(&CodexModelConfig { customs, excluded_officials: self.excluded.clone(), default: self.default.clone() }, &self.models)
    }

    /// What the provider is to store: nothing when nothing differs from Codex's own catalog.
    pub fn stored(&self, cx: &App) -> Option<String> {
        stored(&self.config(cx))
    }

    pub fn models(&self) -> &[Value] {
        &self.models
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded && !self.refreshing
    }

    pub fn failure(&self) -> Option<String> {
        self.failure.as_ref().map(|why| why.to_string())
    }

    /// Read Codex's catalog; with `again`, from the installed Codex.
    fn read(&mut self, again: bool, cx: &mut Context<Self>) {
        self.refreshing = again;
        self.failure = None;
        let core = self.core.clone();
        let read = self.core.spawn(async move { core.codex_models(again).await });
        cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.loaded = true;
                this.refreshing = false;
                match read {
                    Ok(models) => {
                        tracing::info!("[native] codex models in the catalog={}", models.len());
                        this.models = models;
                    }
                    Err(error) => this.failure = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask the installed Codex for its catalog again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.refreshing {
            self.read(true, cx);
        }
    }

    /// Take an official model out of what Codex offers.
    pub fn exclude(&mut self, slug: String, cx: &mut Context<Self>) {
        if self.default.as_deref() == Some(slug.as_str()) {
            self.default = None;
        }
        if !self.excluded.contains(&slug) {
            self.excluded.push(slug);
        }
        cx.notify();
    }

    /// Offer an official model that was taken out again.
    pub fn readd(&mut self, slug: &str, cx: &mut Context<Self>) {
        self.excluded.retain(|excluded| excluded != slug);
        cx.notify();
    }

    pub fn set_default(&mut self, slug: String, cx: &mut Context<Self>) {
        self.default = Some(slug);
        cx.notify();
    }

    /// A new model of the user's making, on the pattern of the first of
    /// Codex's; `compat` speaks plain OpenAI Responses.
    pub fn add(&mut self, compat: bool, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.models.first().and_then(slug_of).unwrap_or_default().to_string();
        let pattern = self.base_model(&base);
        let overrides = if compat { with_compat(&Map::new(), &pattern, true) } else { Map::new() };
        let custom = CodexCustomEntry { slug: String::new(), display_name: None, context_window: None, base, overrides };
        let row = self.row(&custom, window, cx);
        self.rows.push(row);
        cx.notify();
    }

    pub fn remove(&mut self, at: usize, cx: &mut Context<Self>) {
        if at < self.rows.len() {
            let removed = self.rows.remove(at);
            if self.default.as_deref() == Some(removed.slug.read(cx).value().trim()) {
                self.default = None;
            }
            cx.notify();
        }
    }

    fn base_model(&self, slug: &str) -> Value {
        self.models.iter().find(|model| slug_of(model) == Some(slug)).cloned().unwrap_or(Value::Null)
    }

    /// The model a custom one is made on the pattern of. Whether it speaks
    /// plain OpenAI Responses stays as it was.
    pub fn set_base(&mut self, at: usize, base: String, cx: &mut Context<Self>) {
        let pattern = self.base_model(&base);
        let Some(row) = self.rows.get(at) else { return };
        let compat = is_compat(&row.overrides, &self.base_model(&row.base));
        let row = &mut self.rows[at];
        row.overrides = with_compat(&row.overrides, &pattern, compat);
        row.base = base;
        cx.notify();
    }

    /// Make a custom model speak plain OpenAI Responses, or the GPT dialect of its base.
    pub fn toggle_compat(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(pattern) = self.rows.get(at).map(|row| self.base_model(&row.base)) else { return };
        let row = &mut self.rows[at];
        let on = !is_compat(&row.overrides, &pattern);
        row.overrides = with_compat(&row.overrides, &pattern, on);
        cx.notify();
    }
}

impl Render for CodexModelsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let config = self.config(cx);
        let default = effective_default(&config, &self.models);
        let notice = customized(&config, &self.models);
        let all = officials(&self.models);
        let (shown, removed): (Vec<&Official>, Vec<&Official>) = all.iter().partition(|official| !self.excluded.contains(&official.slug));
        let view = cx.entity().downgrade();
        let bases: Vec<(String, SharedString)> = self.models.iter().filter_map(slug_of).map(|slug| (slug.to_string(), SharedString::from(slug.to_string()))).collect();
        let theme = cx.theme();
        let (muted, warning, danger, mono, border) = (theme.muted_foreground, theme.warning, theme.danger, theme.mono_font_family.clone(), theme.border);
        let default_mark = |slug: &str, index: usize, (id, button): (&'static str, &'static str), cx: &mut Context<Self>| -> AnyElement {
            let slug = slug.to_string();
            match default.as_deref() == Some(slug.as_str()) {
                true => div().flex_none().text_xs().text_color(muted).child(self.t("defaultHint")).into_any_element(),
                false => div()
                    .id((id, index))
                    .test_support()
                    .child(Button::new((button, index)).ghost().xsmall().label(self.t("makeDefault")).on_click(cx.listener(move |this, _, _, cx| this.set_default(slug.clone(), cx))))
                    .into_any_element(),
            }
        };
        let official_rows: Vec<AnyElement> = shown
            .iter()
            .enumerate()
            .map(|(index, official)| {
                let slug = official.slug.clone();
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .child(div().flex_none().font_family(mono.clone()).child(SharedString::from(official.slug.clone())))
                    .child(div().flex_1().min_w_0().truncate().text_color(muted).child(SharedString::from(official.name.clone())))
                    .children(official.context.map(|context| div().flex_none().text_color(muted).child(SharedString::from(format!("{}K", context / 1000)))))
                    .child(default_mark(&official.slug, index, ("codex-official-default", "codex-official-default-button"), cx))
                    .child(div().id(("codex-official-remove", index)).test_support().child(
                        Button::new(("codex-official-remove-button", index)).ghost().xsmall().label(self.t("remove")).on_click(cx.listener(move |this, _, _, cx| this.exclude(slug.clone(), cx))),
                    ))
                    .into_any_element()
            })
            .collect();
        let readd = (!removed.is_empty()).then(|| {
            let names: Vec<String> = removed.iter().map(|official| official.slug.clone()).collect();
            let view = view.clone();
            div().id("codex-official-readd").test_support().child(Button::new("codex-official-readd-button").ghost().xsmall().label(self.t("readdOfficial")).dropdown_menu(move |mut menu, _, _| {
                for slug in &names {
                    let (view, slug) = (view.clone(), slug.clone());
                    menu = menu.item(PopupMenuItem::new(slug.clone()).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| this.readd(&slug, cx));
                    }));
                }
                menu
            }))
        });
        let custom_rows: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let slug = row.slug.read(cx).value().trim().to_string();
                let compat = is_compat(&row.overrides, &self.base_model(&row.base));
                let (view, bases, chosen) = (view.clone(), bases.clone(), row.base.clone());
                let base = Button::new(("codex-custom-base-button", index)).ghost().xsmall().label(SharedString::from(format!("{}: {}", self.t("baseTemplate"), row.base))).dropdown_menu(move |mut menu, _, _| {
                    for (slug, label) in &bases {
                        let (view, slug) = (view.clone(), slug.clone());
                        menu = menu.item(PopupMenuItem::new(label.clone()).checked(slug == chosen).on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| this.set_base(index, slug.clone(), cx));
                        }));
                    }
                    menu
                });
                v_flex()
                    .gap_1()
                    .p_2()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().id(("codex-custom-slug", index)).test_support().flex_1().child(Input::new(&row.slug).xsmall()))
                            .child(div().id(("codex-custom-name", index)).test_support().flex_1().child(Input::new(&row.name).xsmall()))
                            .child(div().id(("codex-custom-context", index)).test_support().w_24().child(Input::new(&row.context).xsmall()))
                            .when(!slug.is_empty(), |line| line.child(default_mark(&slug, index, ("codex-custom-default", "codex-custom-default-button"), cx)))
                            .child(div().id(("codex-custom-remove", index)).test_support().child(
                                Button::new(("codex-custom-remove-button", index)).ghost().xsmall().label(self.t("remove")).on_click(cx.listener(move |this, _, _, cx| this.remove(index, cx))),
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_xs()
                            .child(div().id(("codex-custom-base", index)).test_support().child(base))
                            .child(div().text_color(muted).child(self.t("presetLabel")))
                            .child(div().id(("codex-custom-compat", index)).test_support().child(
                                Button::new(("codex-custom-compat-button", index))
                                    .xsmall()
                                    .selected(compat)
                                    .when(compat, |button| button.outline())
                                    .when(!compat, |button| button.ghost())
                                    .label(self.t(if compat { "presetCompat" } else { "presetGpt" }))
                                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_compat(index, cx))),
                            )),
                    )
                    .into_any_element()
            })
            .collect();
        let theme = cx.theme();
        v_flex()
            .w_full()
            .gap_2()
            .when(notice, |editor| editor.child(div().text_xs().text_color(warning).child(self.t("customizedNotice"))))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("officialsTitle")))
                    .children(readd)
                    .child(div().id("codex-models-refresh").test_support().child(
                        Button::new("codex-models-refresh-button").ghost().xsmall().label(self.t("refresh")).disabled(self.refreshing).on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )),
            )
            .child(div().text_xs().text_color(muted).child(self.t("officialsHint")))
            .children(self.failure.clone().map(|why| div().text_xs().text_color(danger).child(why)))
            .when(self.loaded && shown.is_empty(), |editor| editor.child(div().text_xs().text_color(muted).child(self.t("officialsEmpty"))))
            .children(official_rows)
            .child(
                h_flex()
                    .pt_1()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().text_xs().font_weight(FontWeight::MEDIUM).child(self.t("customsTitle")))
                    .child(div().id("codex-custom-add").test_support().child(
                        Button::new("codex-custom-add-button").outline().xsmall().label(self.t("addCustomGpt")).on_click(cx.listener(|this, _, window, cx| this.add(false, window, cx))),
                    ))
                    .child(div().id("codex-custom-add-compat").test_support().child(
                        Button::new("codex-custom-add-compat-button").outline().xsmall().label(self.t("addCustomCompat")).on_click(cx.listener(|this, _, window, cx| this.add(true, window, cx))),
                    )),
            )
            .when(self.rows.is_empty(), |editor| editor.child(div().text_xs().text_color(theme.muted_foreground).child(self.t("customsEmpty"))))
            .children(custom_rows)
            .child(div().text_xs().text_color(theme.muted_foreground).child(self.t("presetHint")))
    }
}

#[cfg(test)]
mod tests {
    use codeg_lib::acp::codex_model_catalog::{parse_model_config, CodexCustomEntry, CodexModelConfig};
    use serde_json::{json, Map, Value};

    use super::{customized, effective_default, is_compat, officials, pruned, stored, with_compat};

    fn catalog() -> Vec<Value> {
        vec![
            json!({ "slug": "gpt-6", "display_name": "GPT-6", "context_window": 400000, "tool_mode": "code_mode", "use_responses_lite": true }),
            json!({ "slug": "gpt-6-mini", "display_name": "GPT-6 mini", "use_responses_lite": false }),
            json!({ "slug": "gpt-5", "visibility": "hide" }),
        ]
    }

    #[test]
    fn what_is_stored_is_what_the_web_front_end_stores() {
        // Nothing differs: nothing is stored, which hands the catalog back to Codex.
        assert_eq!(stored(&CodexModelConfig::default()), None);
        assert_eq!(stored(&CodexModelConfig { default: Some("gpt-6".into()), ..Default::default() }), None);
        // The canonical form: customs in order with sorted overrides, removals sorted once, the default as chosen.
        let mut overrides = Map::new();
        overrides.insert("use_responses_lite".into(), json!(false));
        overrides.insert("tool_mode".into(), Value::Null);
        let config = CodexModelConfig {
            customs: vec![
                CodexCustomEntry { slug: " my-model ".into(), display_name: Some(" Mine ".into()), context_window: Some(128000), base: "gpt-6".into(), overrides },
                CodexCustomEntry { slug: "  ".into(), display_name: None, context_window: None, base: "gpt-6".into(), overrides: Map::new() },
                CodexCustomEntry { slug: "bare".into(), display_name: Some("".into()), context_window: None, base: "".into(), overrides: Map::new() },
            ],
            excluded_officials: vec!["gpt-6-mini".into(), "gpt-6".into(), "gpt-6-mini".into()],
            default: Some("my-model".into()),
        };
        let text = stored(&config).unwrap();
        assert_eq!(
            text,
            r#"{"customs":[{"slug":"my-model","displayName":"Mine","contextWindow":128000,"base":"gpt-6","overrides":{"tool_mode":null,"use_responses_lite":false}},{"slug":"bare","base":"bare"}],"excludedOfficials":["gpt-6","gpt-6-mini"],"default":"my-model"}"#
        );
        // Read back by the core, stored again: the same text.
        assert_eq!(stored(&parse_model_config(Some(&text))).as_deref(), Some(text.as_str()));
        // A bare slug, as the old form stored it, is one model of the user's own.
        assert_eq!(stored(&parse_model_config(Some("gpt-6-luna"))).unwrap(), r#"{"customs":[{"slug":"gpt-6-luna","base":"gpt-6-luna"}],"default":"gpt-6-luna"}"#);
    }

    #[test]
    fn the_official_models_and_the_default() {
        let catalog = catalog();
        let listed: Vec<String> = officials(&catalog).into_iter().map(|official| official.slug).collect();
        assert_eq!(listed, ["gpt-6", "gpt-6-mini"]);
        assert_eq!(officials(&catalog)[0].context, Some(400000));
        // A removal of a model Codex retired is no customization, and goes when stored.
        let ghost = CodexModelConfig { excluded_officials: vec!["gpt-5".into()], ..Default::default() };
        assert!(!customized(&ghost, &catalog));
        assert!(pruned(&ghost, &catalog).excluded_officials.is_empty());
        // With no catalog to tell by, a removal is kept.
        assert_eq!(pruned(&ghost, &[]).excluded_officials, ["gpt-5"]);
        let removed = CodexModelConfig { excluded_officials: vec!["gpt-6".into()], ..Default::default() };
        assert!(customized(&removed, &catalog));
        // The default: as chosen where it is offered, else the first of the user's, else the first official one offered.
        assert_eq!(effective_default(&removed, &catalog).as_deref(), Some("gpt-6-mini"));
        let chosen = CodexModelConfig { default: Some("gpt-6".into()), ..removed.clone() };
        assert_eq!(effective_default(&chosen, &catalog).as_deref(), Some("gpt-6-mini"));
        let mine = CodexModelConfig { customs: vec![CodexCustomEntry { slug: "mine".into(), display_name: None, context_window: None, base: "gpt-6".into(), overrides: Map::new() }], ..removed };
        assert_eq!(effective_default(&mine, &catalog).as_deref(), Some("mine"));
    }

    #[test]
    fn a_model_is_made_to_speak_plain_responses_and_back() {
        let catalog = catalog();
        let (gpt6, mini) = (&catalog[0], &catalog[1]);
        let on = with_compat(&Map::new(), gpt6, true);
        assert!(is_compat(&on, gpt6));
        // Only what the base does not have already is an override.
        assert_eq!(on.get("tool_mode"), Some(&Value::Null));
        assert_eq!(on.get("use_responses_lite"), Some(&json!(false)));
        let on_mini = with_compat(&Map::new(), mini, true);
        assert!(!on_mini.contains_key("use_responses_lite") && !on_mini.contains_key("tool_mode"));
        assert!(is_compat(&on_mini, mini));
        // Off: the set goes, what else was overridden stays.
        let mut more = on.clone();
        more.insert("default_verbosity".into(), json!("low"));
        let off = with_compat(&more, gpt6, false);
        assert_eq!(off.len(), 1);
        assert!(!is_compat(&off, gpt6));
    }

    #[test]
    fn the_words_are_there() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for key in [
            "customizedNotice", "officialsTitle", "officialsHint", "officialsEmpty", "refresh", "readdOfficial", "customsTitle", "customsEmpty", "addCustomGpt", "addCustomCompat", "slugPlaceholder",
            "displayNamePlaceholder", "contextWindow", "makeDefault", "defaultHint", "remove", "presetLabel", "presetGpt", "presetCompat", "presetHint", "baseTemplate",
        ] {
            assert!(catalog.has(&format!("CodexModelEditor.{key}")), "{key}");
        }
    }
}
