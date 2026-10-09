//! The agents the user registers by hand, on the settings page: any program
//! that speaks the Agent Client Protocol, named with how it is got and
//! started.
//!
//! A definition is what the public ACP registry would say of the agent: an
//! id, a name, a version, and a `distribution` object with one of three
//! channels (an npm package run through `npx`, a Python package run through
//! `uvx`, or an archive to download per platform). The core stores it,
//! checks it and makes the agent startable at once; this is the form.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::models::AgentType;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::core::Core;
use crate::i18n::Catalog;

/// The channel an agent is got and started through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Npx,
    Uvx,
    Binary,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Npx, Kind::Uvx, Kind::Binary];

    /// The core's name for it, and the key of its part of the definition.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Npx => "npx",
            Kind::Uvx => "uvx",
            Kind::Binary => "binary",
        }
    }

    pub fn parse(key: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// A definition to start from, for the platform the core names `platform`.
    pub fn template(self, platform: &str) -> Value {
        match self {
            Kind::Npx => json!({ "npx": { "package": "@scope/agent@1.0.0", "args": ["--acp"] } }),
            Kind::Uvx => json!({ "uvx": { "package": "agent==1.0.0", "args": [] } }),
            Kind::Binary => json!({ "binary": { platform: { "archive": "https://example.com/agent.tar.gz", "cmd": "./agent", "args": [] } } }),
        }
    }
}

/// A registered agent, as the form holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Custom {
    /// Its id in the registry's manner (`my-agent`); never changed once given.
    pub id: String,
    pub agent: AgentType,
    pub name: String,
    pub version: String,
    pub kind: Kind,
    /// The `distribution` object.
    pub spec: Value,
    /// Whether it is handed the companion program with each session.
    pub mcp: bool,
    /// The command that says what version is installed, when not the default.
    pub probe: Option<String>,
    /// Why it cannot be started here, when it cannot.
    pub problem: Option<String>,
}

/// What is wrong with what a form holds, before the core is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrong {
    NoId,
    NoName,
    /// The definition is not JSON: what the parser said.
    NotJson(String),
    /// It is JSON, but has no part for the channel chosen.
    NoChannel(Kind),
}

/// Read a definition as typed. A whole registry entry can be pasted: its
/// `distribution` object is taken.
pub fn read_spec(typed: &str, kind: Kind) -> Result<Value, Wrong> {
    let parsed: Value = serde_json::from_str(typed.trim()).map_err(|error| Wrong::NotJson(error.to_string()))?;
    let spec = match parsed.get("distribution") {
        Some(inner @ Value::Object(_)) => inner.clone(),
        _ => parsed,
    };
    match spec.get(kind.key()) {
        Some(Value::Object(part)) if !part.is_empty() => Ok(spec),
        _ => Err(Wrong::NoChannel(kind)),
    }
}

/// The form: on a registered agent, to change it, or for a new one.
struct Form {
    of: Option<String>,
    kind: Kind,
    mcp: bool,
}

pub struct CustomAgentsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    listed: Vec<Custom>,
    loaded: bool,
    form: Option<Form>,
    id: Entity<InputState>,
    name: Entity<InputState>,
    version: Entity<InputState>,
    spec: Entity<TextareaState>,
    probe: Entity<InputState>,
    /// The agent whose line asks whether it is really to be removed.
    removing: Option<String>,
    /// What the last thing done came to: `(it failed, the words)`.
    said: Option<(bool, SharedString)>,
}

impl CustomAgentsView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = cx.new(|cx| InputState::new(window, cx).placeholder("my-agent"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("My agent"));
        let version = cx.new(|cx| InputState::new(window, cx).placeholder("1.0.0"));
        let probe = cx.new(|cx| InputState::new(window, cx).placeholder("agent --version"));
        let spec = cx.new(|cx| TextareaState::new(window, cx).auto_grow(5, 16));
        Self { core, catalog, listed: Vec::new(), loaded: false, form: None, id, name, version, spec, probe, removing: None, said: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn listed(&self) -> &[Custom] {
        &self.listed
    }

    /// What the last thing done came to: `(it failed, the words)`.
    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(failed, words)| (*failed, words.to_string()))
    }

    /// The agent the form is open on: `Some(None)` for a new one.
    pub fn form_of(&self) -> Option<Option<&str>> {
        self.form.as_ref().map(|form| form.of.as_deref())
    }

    pub fn form_kind(&self) -> Option<Kind> {
        self.form.as_ref().map(|form| form.kind)
    }

    pub fn asks_to_remove(&self) -> Option<&str> {
        self.removing.as_deref()
    }

    /// This part of the settings came up: read the list if it has not been.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        if !self.loaded {
            self.reload(cx);
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.custom_agents().await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(listed) => {
                        tracing::info!("[native] custom agents={}", listed.len());
                        this.listed = listed;
                        this.loaded = true;
                    }
                    Err(error) => this.said = Some((true, error.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the form: on a registered agent, to change it, or empty for a
    /// new one.
    pub fn open_form(&mut self, of: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let stored = of.and_then(|id| self.listed.iter().find(|custom| custom.id == id)).cloned();
        let kind = stored.as_ref().map_or(Kind::Npx, |custom| custom.kind);
        let spec = match &stored {
            Some(custom) => custom.spec.clone(),
            None => kind.template(&self.core.platform()),
        };
        let fill = |input: &Entity<InputState>, text: String, window: &mut Window, cx: &mut Context<Self>| {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        };
        fill(&self.id, stored.as_ref().map(|custom| custom.id.clone()).unwrap_or_default(), window, cx);
        fill(&self.name, stored.as_ref().map(|custom| custom.name.clone()).unwrap_or_default(), window, cx);
        fill(&self.version, stored.as_ref().map(|custom| custom.version.clone()).unwrap_or_default(), window, cx);
        fill(&self.probe, stored.as_ref().and_then(|custom| custom.probe.clone()).unwrap_or_default(), window, cx);
        let spec = serde_json::to_string_pretty(&spec).unwrap_or_default();
        self.spec.update(cx, |state, cx| state.set_value(spec, window, cx));
        self.form = Some(Form { of: stored.as_ref().map(|custom| custom.id.clone()), kind, mcp: stored.is_none_or(|custom| custom.mcp) });
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    pub fn close_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    /// In the form: another channel. A definition that is still one of the
    /// templates is replaced by the template of the channel chosen; one the
    /// user has written is left alone.
    pub fn choose_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else { return };
        let platform = self.core.platform();
        let typed: Option<Value> = serde_json::from_str(self.spec.read(cx).value().trim()).ok();
        let untouched = typed.is_none_or(|typed| Kind::ALL.iter().any(|kind| kind.template(&platform) == typed));
        form.kind = kind;
        if untouched {
            let template = serde_json::to_string_pretty(&kind.template(&platform)).unwrap_or_default();
            self.spec.update(cx, |state, cx| state.set_value(template, window, cx));
        }
        cx.notify();
    }

    /// In the form: whether the agent is handed the companion program.
    pub fn toggle_mcp(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            form.mcp = !form.mcp;
            cx.notify();
        }
    }

    /// Store what the form holds. What is wrong with it is said, by this
    /// page or by the core, and nothing is written.
    pub fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else { return };
        let t = |key: &str| self.catalog.t(&format!("AcpAgentSettings.{key}"));
        let id = form.of.clone().unwrap_or_else(|| self.id.read(cx).value().trim().to_string());
        let name = self.name.read(cx).value().trim().to_string();
        let wrong = if id.is_empty() {
            Some(Wrong::NoId)
        } else if name.is_empty() {
            Some(Wrong::NoName)
        } else {
            None
        };
        let spec = match wrong.map_or_else(|| read_spec(self.spec.read(cx).value().as_ref(), form.kind), Err) {
            Ok(spec) => spec,
            Err(wrong) => {
                let words = match wrong {
                    Wrong::NoId => t("customAgentIdLabel"),
                    Wrong::NoName => t("customAgentNameLabel"),
                    Wrong::NotJson(why) => format!("{}: {why}", t("customAgentInvalidJson")),
                    Wrong::NoChannel(_) => t("customAgentNoDistribution"),
                };
                self.said = Some((true, words.into()));
                cx.notify();
                return;
            }
        };
        let probe = Some(self.probe.read(cx).value().trim().to_string()).filter(|probe| !probe.is_empty());
        let wanted = Custom {
            agent: AgentType::Custom(""),
            id,
            name: name.clone(),
            version: self.version.read(cx).value().trim().to_string(),
            kind: form.kind,
            spec,
            mcp: form.mcp,
            probe,
            problem: None,
        };
        let done: SharedString = self.catalog.tf("AcpAgentSettings.customAgentSaved", &[("name", name.as_str().into())]).into();
        self.change(cx, done, true, move |core| async move { core.save_custom_agent(wanted).await });
    }

    /// Ask whether an agent is really to be removed, or with `None` take
    /// the question back.
    pub fn ask_remove(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.removing = id.map(str::to_string);
        cx.notify();
    }

    pub fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        let name = self.listed.iter().find(|custom| custom.id == id).map_or_else(|| id.clone(), |custom| custom.name.clone());
        let done: SharedString = self.catalog.tf("AcpAgentSettings.customAgentRemoved", &[("name", name.as_str().into())]).into();
        self.removing = None;
        self.change(cx, done, false, move |core| async move { core.remove_custom_agent(id).await });
    }

    /// Do something to what is stored, say how it went, and read the list
    /// again. The form stays open when what it held was refused.
    fn change<F>(&mut self, cx: &mut Context<Self>, done: SharedString, from_form: bool, run: impl FnOnce(Arc<Core>) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let core = self.core.clone();
        self.said = None;
        cx.spawn(async move |this, cx| {
            let ran = core.in_order(run(core.clone()));
            let result = ran.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        if from_form {
                            this.form = None;
                        }
                        this.said = Some((false, done));
                    }
                    Err(error) => this.said = Some((true, error.into())),
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("AcpAgentSettings.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let label = |text: SharedString| div().text_xs().text_color(muted).child(text);
        let kinds = Kind::ALL.into_iter().map(|kind| {
            let on = form.kind == kind;
            div().id(SharedString::from(format!("custom-kind-{}", kind.key()))).test_support().child(
                Button::new(SharedString::from(format!("custom-kind-button-{}", kind.key())))
                    .xsmall()
                    .when(on, |button| button.outline())
                    .when(!on, |button| button.ghost())
                    .label(kind.key())
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_kind(kind, window, cx))),
            )
        });
        let hint: SharedString = self.catalog.tf("AcpAgentSettings.customAgentSpecHint", &[("platform", self.core.platform().as_str().into())]).into();
        v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(if form.of.is_some() { t("customAgentEdit") } else { t("addCustomAgent") }))
            .child(
                h_flex()
                    .gap_3()
                    .items_end()
                    .child(v_flex().gap_1().w(px(200.)).child(label(t("customAgentIdLabel"))).child(match &form.of {
                        // Never changed once given: conversations are kept under it.
                        Some(id) => div().text_sm().font_family(cx.theme().mono_font_family.clone()).child(id.clone()).into_any_element(),
                        None => div().id("custom-id").test_support().child(Input::new(&self.id).small()).into_any_element(),
                    }))
                    .child(
                        v_flex()
                            .gap_1()
                            .flex_1()
                            .min_w_0()
                            .child(label(t("customAgentNameLabel")))
                            .child(div().id("custom-name").test_support().child(Input::new(&self.name).small())),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .w(px(120.))
                            .child(label(t("customAgentVersionLabel")))
                            .child(div().id("custom-version").test_support().child(Input::new(&self.version).small())),
                    ),
            )
            .child(label(t("customAgentKindLabel")))
            .child(h_flex().gap_1().children(kinds))
            .child(label(t("customAgentSpecLabel")))
            .child(div().id("custom-spec").test_support().font_family(cx.theme().mono_font_family.clone()).child(Textarea::new(&self.spec)))
            .child(div().text_xs().text_color(muted).child(hint))
            .child(label(t("customAgentVersionProbeLabel")))
            .child(div().id("custom-probe").test_support().child(Input::new(&self.probe).small()))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div().id("custom-mcp").test_support().flex_none().child(
                            Button::new("custom-mcp-button")
                                .xsmall()
                                .when(form.mcp, |button| button.outline())
                                .when(!form.mcp, |button| button.ghost())
                                .label(t("customAgentMcpLabel"))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_mcp(cx))),
                        ),
                    )
                    .child(div().flex_1().min_w_0().text_xs().text_color(muted).child(t("customAgentMcpHint"))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().id("custom-save").test_support().child(
                            Button::new("custom-save-button")
                                .primary()
                                .small()
                                .label(if form.of.is_some() { t("customAgentSaveChanges") } else { t("customAgentSave") })
                                .on_click(cx.listener(|this, _, _, cx| this.save_form(cx))),
                        ),
                    )
                    .child(Button::new("custom-form-cancel").ghost().small().label(t("customAgentCancel")).on_click(cx.listener(|this, _, _, cx| this.close_form(cx)))),
            )
            .into_any_element()
    }
}

impl Render for CustomAgentsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("AcpAgentSettings.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let header = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .child(div().flex_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("addCustomAgent")))
            .when(self.form.is_none(), |header| {
                header.child(
                    div().id("custom-add").test_support().child(
                        Button::new("custom-add-button")
                            .small()
                            .label(t("customAgentManual"))
                            .on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx))),
                    ),
                )
            });
        let lines: Vec<AnyElement> = self
            .listed
            .iter()
            .enumerate()
            .map(|(index, custom)| {
                let (id, asked) = (custom.id.clone(), self.removing.as_deref() == Some(custom.id.as_str()));
                let actions: AnyElement = if asked {
                    let (to_remove, question) = (id.clone(), self.catalog.tf("AcpAgentSettings.customAgentRemoveConfirm", &[("name", custom.name.as_str().into())]));
                    h_flex()
                        .flex_none()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(theme.danger).child(question))
                        .child(
                            div().id(("custom-remove-confirm", index)).test_support().child(
                                Button::new(("custom-remove-confirm-button", index))
                                    .danger()
                                    .xsmall()
                                    .label(t("customAgentRemove"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.remove(to_remove.clone(), cx))),
                            ),
                        )
                        .child(
                            Button::new(("custom-remove-cancel", index))
                                .ghost()
                                .xsmall()
                                .label(t("customAgentCancel"))
                                .on_click(cx.listener(|this, _, _, cx| this.ask_remove(None, cx))),
                        )
                        .into_any_element()
                } else {
                    let (to_edit, to_remove) = (id.clone(), id.clone());
                    h_flex()
                        .flex_none()
                        .gap_2()
                        .child(
                            div().id(("custom-edit", index)).test_support().child(
                                Button::new(("custom-edit-button", index))
                                    .ghost()
                                    .xsmall()
                                    .label(t("customAgentEdit"))
                                    .on_click(cx.listener(move |this, _, window, cx| this.open_form(Some(&to_edit), window, cx))),
                            ),
                        )
                        .child(
                            div().id(("custom-remove", index)).test_support().child(
                                Button::new(("custom-remove-button", index))
                                    .ghost()
                                    .xsmall()
                                    .label(t("customAgentRemove"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.ask_remove(Some(&to_remove), cx))),
                            ),
                        )
                        .into_any_element()
                };
                let problem = custom.problem.clone().map(|reason| {
                    let words: SharedString = self.catalog.tf("AcpAgentSettings.customAgentNotLaunchable", &[("reason", reason.as_str().into())]).into();
                    div().w_full().text_xs().text_color(theme.danger).child(words)
                });
                v_flex()
                    .w_full()
                    .py_1()
                    .gap_1()
                    .child(
                        h_flex()
                            .w_full()
                            .gap_3()
                            .items_center()
                            .child(div().flex_none().text_sm().child(custom.name.clone()))
                            .child(div().flex_1().min_w_0().truncate().text_xs().font_family(theme.mono_font_family.clone()).text_color(muted).child(format!(
                                "{} · {} · {}",
                                custom.id,
                                custom.kind.key(),
                                custom.version
                            )))
                            .child(actions),
                    )
                    .children(problem)
                    .into_any_element()
            })
            .collect();
        let form = self.form.as_ref().map(|form| self.render_form(form, cx));
        let said = self.said.clone().map(|(failed, words)| div().text_xs().text_color(if failed { cx.theme().danger } else { cx.theme().success }).child(words));
        v_flex()
            .w_full()
            .gap_2()
            .child(header)
            .child(div().text_xs().text_color(muted).child(t("addCustomAgentHint")))
            .children(lines)
            .children(form)
            .children(said)
    }
}

#[cfg(test)]
mod tests {
    use super::{read_spec, Kind, Wrong};
    use serde_json::json;

    #[test]
    fn a_definition_is_read_as_typed_or_out_of_a_whole_registry_entry() {
        let npx = json!({ "npx": { "package": "@scope/agent@1.0.0" } });
        assert_eq!(read_spec(&npx.to_string(), Kind::Npx), Ok(npx.clone()));
        // The whole entry, as the registry has it: its `distribution` is what counts.
        let entry = json!({ "id": "agent", "name": "Agent", "distribution": npx });
        assert_eq!(read_spec(&entry.to_string(), Kind::Npx), Ok(npx.clone()));
        // No part for the channel chosen, or an empty one.
        assert_eq!(read_spec(&npx.to_string(), Kind::Uvx), Err(Wrong::NoChannel(Kind::Uvx)));
        assert_eq!(read_spec("{\"binary\": {}}", Kind::Binary), Err(Wrong::NoChannel(Kind::Binary)));
        assert!(matches!(read_spec("{ not json", Kind::Npx), Err(Wrong::NotJson(_))));
    }

    #[test]
    fn each_channel_has_a_definition_to_start_from() {
        for kind in Kind::ALL {
            let template = kind.template("linux-x86_64");
            assert_eq!(read_spec(&template.to_string(), kind), Ok(template), "{kind:?}");
            assert_eq!(Kind::parse(kind.key()), Some(kind));
        }
        assert!(Kind::Binary.template("linux-x86_64")["binary"]["linux-x86_64"]["cmd"].is_string());
    }
}
