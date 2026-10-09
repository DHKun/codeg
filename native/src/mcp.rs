//! The MCP servers the agents on this machine are set up with, on the
//! settings page: which there are, which agents have each, and adding,
//! changing and removing them.
//!
//! The servers live in the agents' own configuration files; the core reads
//! and writes those (the Tauri build's "local MCP"). A server's
//! configuration can hold secrets (a token in its environment, a key in
//! its address), so a line of the list says only what kind of server it is
//! and what it starts or where it is; the whole of it is shown only when
//! the user opens it to change it. None of it is logged.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

use crate::core::Core;
use crate::i18n::Catalog;

/// A server, as found in the agents' files.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub id: String,
    pub spec: Value,
    /// The agents that have it, by the names the core gives them.
    pub apps: BTreeSet<String>,
}

/// What a server is, in a few words that give nothing away: its kind, and
/// the program it starts or the host it is at. Arguments and the rest of
/// an address are left out: that is where keys are put.
pub fn summary(spec: &Value) -> (String, String) {
    let text = |key: &str| spec.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty());
    if let Some(command) = text("command") {
        let program = command.rsplit('/').next().unwrap_or(command);
        // The first argument that is neither a switch nor a setting: the package or script.
        let named = spec
            .get("args")
            .and_then(Value::as_array)
            .and_then(|args| args.iter().filter_map(Value::as_str).find(|arg| !arg.starts_with('-') && !arg.contains('=')));
        let what = match named {
            Some(named) => format!("{program} {named}"),
            None => program.to_string(),
        };
        return (text("type").unwrap_or("stdio").to_string(), what);
    }
    if let Some(address) = text("url") {
        let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
        let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        // Without what may stand before the host, too.
        let host = host.rsplit('@').next().unwrap_or(host);
        return (text("type").unwrap_or("http").to_string(), host.to_string());
    }
    (text("type").unwrap_or("?").to_string(), String::new())
}

/// The form a server is made or changed in.
struct Form {
    /// The server being changed; `None` for a new one.
    of: Option<String>,
    apps: BTreeSet<String>,
}

pub struct McpView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    servers: Vec<Server>,
    /// Agents whose file could not be read: `(the agent, why)`.
    unreadable: Vec<(String, String)>,
    /// The agents a server can be given to, by the core's names for them,
    /// with the names they are shown under.
    apps: Vec<(String, SharedString)>,
    loaded: bool,
    busy: bool,
    form: Option<Form>,
    id: Entity<InputState>,
    spec: Entity<TextareaState>,
    /// The server whose line asks whether it is really to be removed.
    removing: Option<String>,
    said: Option<(SharedString, bool)>,
}

impl McpView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = cx.new(|cx| InputState::new(window, cx).placeholder("server-id"));
        let spec = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 18).placeholder("{\n  \"command\": \"npx\",\n  \"args\": [\"-y\", \"…\"]\n}"));
        Self {
            core,
            catalog,
            servers: Vec::new(),
            unreadable: Vec::new(),
            apps: Vec::new(),
            loaded: false,
            busy: false,
            form: None,
            id,
            spec,
            removing: None,
            said: None,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded && !self.busy
    }

    pub fn servers(&self) -> &[Server] {
        &self.servers
    }

    pub fn unreadable(&self) -> &[(String, String)] {
        &self.unreadable
    }

    pub fn said(&self) -> Option<SharedString> {
        self.said.as_ref().map(|(said, _)| said.clone())
    }

    /// Whether the form is up, and for which server (`None` inside for a new one).
    pub fn form_of(&self) -> Option<Option<&str>> {
        self.form.as_ref().map(|form| form.of.as_deref())
    }

    /// This part of the settings came up: read the agents' files if that has not been done.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        if !self.loaded && !self.busy {
            self.reload(cx);
        }
    }

    /// Read the agents' files again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.mcp_servers().await }
            });
            let Ok((servers, unreadable, apps)) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                // How many, not which: what they are stays out of the log.
                tracing::info!("[native] mcp servers={} unreadable={}", servers.len(), unreadable.len());
                this.servers = servers;
                this.unreadable = unreadable;
                this.apps = apps.into_iter().map(|(app, name)| (app, name.into())).collect();
                this.loaded = true;
                this.busy = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Run a change to the agents' files, say how it went, and read them again.
    fn change<F>(&mut self, cx: &mut Context<Self>, done: SharedString, failed: &'static str, run: impl FnOnce(Arc<Core>) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        if self.busy {
            return;
        }
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let ran = core.spawn(run(core.clone()));
            let result = ran.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.said = Some(match result {
                    Ok(()) => (done, false),
                    Err(error) => (this.catalog.tf(&format!("McpSettings.toasts.{failed}"), &[("message", error.as_str().into())]).into(), true),
                });
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Give a server to an agent, or take it from it.
    pub fn toggle_app(&mut self, id: &str, app: &str, cx: &mut Context<Self>) {
        let Some(server) = self.servers.iter().find(|server| server.id == id) else { return };
        let mut apps = server.apps.clone();
        if !apps.remove(app) {
            apps.insert(app.to_string());
        }
        // With no agent left it would be gone altogether: that is removing it, and is asked about.
        if apps.is_empty() {
            self.ask_remove(id, cx);
            return;
        }
        let (id, saved) = (id.to_string(), self.catalog.t("McpSettings.toasts.saveSuccess").into());
        self.change(cx, saved, "saveFailed", move |core| async move { core.mcp_set_apps(id, apps.into_iter().collect()).await });
    }

    /// Have a server's line ask whether it is really to be removed.
    pub fn ask_remove(&mut self, id: &str, cx: &mut Context<Self>) {
        self.removing = Some(id.to_string());
        cx.notify();
    }

    pub fn asks_to_remove(&self) -> Option<&str> {
        self.removing.as_deref()
    }

    /// Take a server out of every agent's file.
    pub fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        self.removing = None;
        let removed = self.catalog.t("McpSettings.toasts.uninstalled").into();
        self.change(cx, removed, "uninstallFailed", move |core| async move { core.mcp_remove(id).await });
    }

    /// Open the form: on a server, to change it, or empty for a new one.
    pub fn open_form(&mut self, of: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let server = of.and_then(|id| self.servers.iter().find(|server| server.id == id)).cloned();
        let (id, spec, apps) = match &server {
            Some(server) => (server.id.clone(), serde_json::to_string_pretty(&server.spec).unwrap_or_default(), server.apps.clone()),
            None => (String::new(), String::new(), BTreeSet::new()),
        };
        self.id.update(cx, |state, cx| state.set_value(id, window, cx));
        self.spec.update(cx, |state, cx| state.set_value(spec, window, cx));
        self.form = Some(Form { of: server.map(|server| server.id), apps });
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    pub fn close_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
    }

    /// In the form: give the server to an agent, or not.
    pub fn toggle_form_app(&mut self, app: &str, cx: &mut Context<Self>) {
        if let Some(form) = self.form.as_mut() {
            if !form.apps.remove(app) {
                form.apps.insert(app.to_string());
            }
            cx.notify();
        }
    }

    /// Store what the form holds. What is wrong with it is said, and
    /// nothing is written.
    pub fn save_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else { return };
        let say = |this: &mut Self, text: String, cx: &mut Context<Self>| {
            this.said = Some((text.into(), true));
            cx.notify();
        };
        let id = self.id.read(cx).value().trim().to_string();
        if id.is_empty() {
            return say(self, self.catalog.t("McpSettings.toasts.serverIdRequired"), cx);
        }
        if form.of.is_none() && self.servers.iter().any(|server| server.id == id) {
            return say(self, self.catalog.tf("McpSettings.toasts.serverIdExists", &[("id", id.as_str().into())]), cx);
        }
        let name = self.catalog.t("McpSettings.jsonNames.localConfig");
        let spec: Value = match serde_json::from_str(self.spec.read(cx).value().trim()) {
            Ok(spec @ Value::Object(_)) => spec,
            Ok(_) => return say(self, self.catalog.t("McpSettings.errors.specMustBeObject"), cx),
            Err(error) => {
                let why = error.to_string();
                return say(self, self.catalog.tf("McpSettings.errors.jsonInvalid", &[("name", name.as_str().into()), ("message", why.as_str().into())]), cx);
            }
        };
        if form.apps.is_empty() {
            return say(self, self.catalog.t("McpSettings.toasts.selectAtLeastOneApp"), cx);
        }
        let apps: Vec<String> = form.apps.iter().cloned().collect();
        let done = self.catalog.t(if form.of.is_some() { "McpSettings.toasts.saveSuccess" } else { "McpSettings.toasts.created" }).into();
        // Renamed in the form: the old name goes, the new one comes.
        let renamed = form.of.clone().filter(|was| *was != id);
        self.form = None;
        self.change(cx, done, "saveFailed", move |core| async move {
            core.mcp_upsert(id, spec, apps).await?;
            match renamed {
                Some(was) => core.mcp_remove(was).await,
                None => Ok(()),
            }
        });
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("McpSettings.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let apps = self.apps.iter().map(|(app, name)| {
            let (on, app) = (form.apps.contains(app), app.clone());
            Button::new(SharedString::from(format!("mcp-form-app-{app}")))
                .xsmall()
                .when(on, |button| button.outline())
                .when(!on, |button| button.ghost())
                .label(name.clone())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_form_app(&app, cx)))
        });
        v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(match &form.of {
                Some(id) => SharedString::from(id.clone()),
                None => t("local.draftTitle"),
            }))
            .child(div().text_xs().text_color(muted).child("Server ID"))
            .child(div().id("mcp-id").test_support().child(Input::new(&self.id).small()))
            .child(div().text_xs().text_color(muted).child(t("local.configJson")))
            .child(div().id("mcp-spec").test_support().font_family(cx.theme().mono_font_family.clone()).child(Textarea::new(&self.spec)))
            .child(div().text_xs().text_color(muted).child(t("local.enabledApps")))
            .child(h_flex().gap_1().flex_wrap().children(apps))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().id("mcp-save").test_support().child(
                        Button::new("mcp-save-button").primary().small().label(t("actions.save")).on_click(cx.listener(|this, _, _, cx| this.save_form(cx))),
                    ))
                    .child(Button::new("mcp-form-cancel").ghost().small().label(t("actions.cancel")).on_click(cx.listener(|this, _, _, cx| this.close_form(cx)))),
            )
            .into_any_element()
    }
}

impl Render for McpView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("McpSettings.{key}")).into() };
        // Made first: it listens to the view, and so wants `cx` to itself.
        let form = self.form.as_ref().map(|form| self.render_form(form, cx));
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows: Vec<AnyElement> = self.servers.iter().enumerate().map(|(index, server)| {
            let (kind, what) = summary(&server.spec);
            let id = server.id.clone();
            // Asked whether to remove it.
            if self.removing.as_deref() == Some(server.id.as_str()) {
                let doomed = id.clone();
                return h_flex()
                    .py_1()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().flex_1().min_w_0().truncate().text_sm().child(server.id.clone()))
                    .child(div().id("mcp-remove-confirm").test_support().child(
                        Button::new(("mcp-remove-confirm-button", index))
                            .danger()
                            .xsmall()
                            .label(t("actions.uninstall"))
                            .on_click(cx.listener(move |this, _, _, cx| this.remove(doomed.clone(), cx))),
                    ))
                    .child(Button::new(("mcp-remove-cancel", index)).ghost().xsmall().label(t("actions.cancel")).on_click(cx.listener(|this, _, _, cx| {
                        this.removing = None;
                        cx.notify();
                    })))
                    .into_any_element();
            }
            let apps = self.apps.iter().map(|(app, name)| {
                let (on, app, id) = (server.apps.contains(app), app.clone(), id.clone());
                div().id(SharedString::from(format!("mcp-app-{index}-{app}"))).test_support().child(
                    Button::new(SharedString::from(format!("mcp-app-button-{index}-{app}")))
                        .xsmall()
                        .when(on, |button| button.outline())
                        .when(!on, |button| button.ghost())
                        .disabled(self.busy)
                        .label(name.clone())
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_app(&id, &app, cx))),
                )
            });
            let (to_change, to_remove) = (id.clone(), id.clone());
            v_flex()
                .py_2()
                .gap_1()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(server.id.clone()))
                        .child(div().flex_none().text_xs().text_color(muted).child(kind))
                        .child(div().flex_1().min_w_0().truncate().text_xs().font_family(theme.mono_font_family.clone()).text_color(muted).child(what))
                        .child(div().id(("mcp-edit", index)).test_support().child(
                            Button::new(("mcp-edit-button", index))
                                .ghost()
                                .xsmall()
                                .label(t("actions.viewDetails"))
                                .on_click(cx.listener(move |this, _, window, cx| this.open_form(Some(&to_change), window, cx))),
                        ))
                        .child(div().id(("mcp-remove", index)).test_support().child(
                            Button::new(("mcp-remove-button", index))
                                .ghost()
                                .xsmall()
                                .label(t("actions.uninstall"))
                                .on_click(cx.listener(move |this, _, _, cx| this.ask_remove(&to_remove, cx))),
                        )),
                )
                .child(h_flex().gap_1().flex_wrap().children(apps))
                .into_any_element()
        }).collect();
        let warnings = self.unreadable.iter().map(|(app, why)| {
            let said = self.catalog.tf("McpSettings.local.sourceUnreadable", &[("app", app.as_str().into()), ("message", why.as_str().into())]);
            div().text_xs().text_color(theme.warning).child(said)
        });
        v_flex()
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("tabs.local")))
                    .child(div().flex_1().text_xs().text_color(muted).child(t("local.description")))
                    .child(div().id("mcp-refresh").test_support().child(
                        Button::new("mcp-refresh-button").ghost().small().label(t("actions.refresh")).loading(self.busy).on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    ))
                    .child(div().id("mcp-new").test_support().child(
                        Button::new("mcp-new-button").outline().small().label(t("actions.newMcp")).on_click(cx.listener(|this, _, window, cx| this.open_form(None, window, cx))),
                    )),
            )
            .children(warnings)
            .children(self.said.clone().map(|(said, grave)| div().text_xs().text_color(if grave { theme.danger } else { muted }).child(said)))
            .children(form)
            .when(self.loaded && self.servers.is_empty(), |page| page.child(div().text_sm().text_color(muted).child(t("local.empty"))))
            .when(!self.loaded, |page| page.child(div().text_sm().text_color(muted).child(t("loading"))))
            .child(v_flex().children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::summary;
    use serde_json::json;

    #[test]
    fn a_line_says_what_a_server_is_and_gives_nothing_away() {
        let said = |spec| {
            let (kind, what) = summary(&spec);
            format!("{kind}: {what}")
        };
        // The package it runs; not its switches, not what is set on its command line, not its environment.
        let stdio = json!({"command": "/usr/bin/npx", "args": ["-y", "--token=abc123", "@x/server-github"], "env": {"GITHUB_TOKEN": "ghp_secret"}});
        assert_eq!(said(stdio), "stdio: npx @x/server-github");
        assert_eq!(said(json!({"command": "uvx", "args": ["--from", "pkg"]})), "stdio: uvx pkg");
        assert_eq!(said(json!({"command": "server"})), "stdio: server");
        // The host it is at; not the path, the query, or who it logs in as.
        let http = json!({"type": "sse", "url": "https://user:pw@mcp.example.com:8443/v1/sse?key=secret#x"});
        assert_eq!(said(http), "sse: mcp.example.com:8443");
        assert_eq!(said(json!({"url": "http://localhost:3000"})), "http: localhost:3000");
        assert_eq!(said(json!({"type": "weird"})), "weird: ");
        assert_eq!(said(json!({})), "?: ");
    }
}
