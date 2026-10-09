//! The accounts git servers are signed in to, on the settings page.
//!
//! An account is a server, a name on it, and a token. With one stored,
//! what the application does with that server's repositories (clone,
//! fetch, pull, push, and the same from an agent's own git) is done as
//! that account, without git asking for a password.
//!
//! The list of accounts is the core's (the Tauri build's "version
//! control" settings); the tokens are kept apart from it, where the build
//! keeps tokens: the desktop's keyring in the build that is installed, a
//! file in the data directory in the others. A token goes in here and is
//! never shown again: nothing hands one back to this page.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// The kind of server an account is on: which says how its token is tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    GitHub,
    GitLab,
    /// Gitea, and Forgejo, which speaks the same.
    Gitea,
    /// Any other git server: a name and a password or token, taken as given.
    Plain,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::GitHub, Kind::GitLab, Kind::Gitea, Kind::Plain];

    /// What the core writes into an account for it.
    pub fn provider(self) -> Option<&'static str> {
        match self {
            Kind::GitHub => Some("github"),
            Kind::GitLab => Some("gitlab"),
            Kind::Gitea => Some("gitea"),
            Kind::Plain => None,
        }
    }

    /// The kind of an account as stored. One stored before kinds were
    /// written down has none: on github.com it is GitHub's, elsewhere it is
    /// taken for what it then was, a credential for that host.
    pub fn of(provider: Option<&str>, server: &str) -> Kind {
        match provider {
            Some("github") => Kind::GitHub,
            Some("gitlab") => Kind::GitLab,
            Some("gitea") => Kind::Gitea,
            _ if server.trim_end_matches('/').ends_with("://github.com") => Kind::GitHub,
            _ => Kind::Plain,
        }
    }

    /// The server meant when none is named, for the kinds that have one.
    pub fn home(self) -> Option<&'static str> {
        match self {
            Kind::GitHub => Some("https://github.com"),
            Kind::GitLab => Some("https://gitlab.com"),
            Kind::Gitea | Kind::Plain => None,
        }
    }

    fn name(self, catalog: &Catalog) -> String {
        match self {
            Kind::GitHub => "GitHub".to_string(),
            Kind::GitLab => "GitLab".to_string(),
            Kind::Gitea => "Gitea".to_string(),
            Kind::Plain => catalog.t("VersionControlSettings.gitAccount.sectionTitle"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Kind::GitHub => "github",
            Kind::GitLab => "gitlab",
            Kind::Gitea => "gitea",
            Kind::Plain => "plain",
        }
    }
}

/// An account, as the page shows it. Its token is not part of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub kind: Kind,
    pub server: String,
    pub username: String,
    /// What the token may do, where the server says.
    pub scopes: Vec<String>,
    /// The one used for its server when there are several.
    pub default: bool,
}

/// What is missing from the form, before the server is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Server,
    Username,
    Token,
}

/// What a form's boxes amount to, or the first thing missing from them:
/// `(server, name, token)`. A server may be left out where the kind has one
/// of its own; a name is only asked where the server cannot say whose the
/// token is.
pub fn wanted(kind: Kind, server: &str, username: &str, token: &str) -> Result<(String, String, String), Missing> {
    let (server, username, token) = (server.trim(), username.trim(), token.trim());
    if server.is_empty() && kind.home().is_none() {
        return Err(Missing::Server);
    }
    if kind == Kind::Plain && username.is_empty() {
        return Err(Missing::Username);
    }
    if token.is_empty() {
        return Err(Missing::Token);
    }
    Ok((server.to_string(), username.to_string(), token.to_string()))
}

pub struct AccountsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    listed: Vec<Account>,
    /// The git on this machine: its version and where it is. `None` until
    /// asked, `Some(None)` when there is none.
    git: Option<Option<(String, String)>>,
    loaded: bool,
    /// The kind of account being added, while the form is open.
    adding: Option<Kind>,
    server: Entity<InputState>,
    username: Entity<InputState>,
    token: Entity<InputState>,
    busy: bool,
    /// The account that asks whether it is really to be removed.
    removing: Option<String>,
    /// What the last thing done came to: `(it failed, the words)`.
    said: Option<(bool, SharedString)>,
}

impl AccountsView {
    /// Made empty: the list and the git are asked for when this part of
    /// the settings is shown ([`Self::show`]).
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let server = cx.new(|cx| InputState::new(window, cx));
        let username = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("VersionControlSettings.gitAccount.usernamePlaceholder")));
        // Never drawn as typed.
        let token = cx.new(|cx| InputState::new(window, cx).masked(true));
        cx.subscribe_in(&token, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.add(window, cx);
            }
        })
        .detach();
        Self { core, catalog, listed: Vec::new(), git: None, loaded: false, adding: None, server, username, token, busy: false, removing: None, said: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn listed(&self) -> &[Account] {
        &self.listed
    }

    /// The git on this machine, once asked: its version and where it is.
    pub fn git(&self) -> Option<Option<&(String, String)>> {
        self.git.as_ref().map(Option::as_ref)
    }

    pub fn adding(&self) -> Option<Kind> {
        self.adding
    }

    pub fn asks_to_remove(&self) -> Option<&str> {
        self.removing.as_deref()
    }

    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(failed, words)| (*failed, words.to_string()))
    }

    /// This part of the settings came up: read what it shows, once.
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
                async move { (core.accounts().await, core.git_found().await) }
            });
            let Ok((listed, git)) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                tracing::info!("[native] accounts={} git={}", listed.len(), git.is_some());
                this.listed = listed;
                this.git = Some(git);
                this.loaded = true;
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the form for an account of this kind, or with `None` close it.
    /// The boxes are emptied either way: a token typed and not sent is not
    /// left lying in one.
    pub fn begin(&mut self, kind: Option<Kind>, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.server, &self.username, &self.token] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(kind) = kind {
            let hint = match kind {
                Kind::Plain | Kind::Gitea => self.catalog.t("VersionControlSettings.gitAccount.serverUrlPlaceholder"),
                Kind::GitHub | Kind::GitLab => kind.home().unwrap_or_default().to_string(),
            };
            self.server.update(cx, |state, cx| state.set_placeholder(hint, window, cx));
        }
        self.adding = kind;
        self.removing = None;
        self.said = None;
        cx.notify();
    }

    /// Sign in with what the form holds: the token is tried against the
    /// server first, where the kind has a way to try it.
    pub fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.adding.filter(|_| !self.busy) else { return };
        let read = |input: &Entity<InputState>| input.read(cx).value().to_string();
        let (server, username, token) = match wanted(kind, &read(&self.server), &read(&self.username), &read(&self.token)) {
            Ok(wanted) => wanted,
            Err(missing) => {
                let key = match missing {
                    Missing::Server => "VersionControlSettings.gitAccount.serverRequired",
                    Missing::Username => "VersionControlSettings.gitAccount.usernameRequired",
                    Missing::Token => "VersionControlSettings.gitAccount.passwordRequired",
                };
                self.said = Some((true, self.catalog.t(key).into()));
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.said = None;
        let core = self.core.clone();
        cx.spawn_in(window, async move |this, cx| {
            let added = core.in_order({
                let core = core.clone();
                async move { core.add_account(kind, server, username, token).await }
            });
            let result = added.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(username) => {
                        // Stored or not, how many there are is all the log is told.
                        tracing::info!("[native] an account was added");
                        this.begin(None, window, cx);
                        this.said = Some((false, this.catalog.tf("VersionControlSettings.addSuccess", &[("username", username.as_str().into())]).into()));
                    }
                    // The form stays, with the token out of it: it was refused, and is not kept on screen.
                    Err(error) => {
                        this.token.update(cx, |state, cx| state.set_value("", window, cx));
                        this.said = Some((true, this.catalog.tf("VersionControlSettings.addFailed", &[("message", error.as_str().into())]).into()));
                    }
                }
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask whether an account is really to be removed, or with `None` take
    /// the question back.
    pub fn ask_remove(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        self.removing = id.map(str::to_string);
        cx.notify();
    }

    fn change<F>(&mut self, cx: &mut Context<Self>, done: &'static str, run: impl FnOnce(Arc<Core>) -> F + Send + 'static)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let core = self.core.clone();
        self.said = None;
        cx.spawn(async move |this, cx| {
            let ran = core.in_order(run(core.clone()));
            let result = ran.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.said = Some(match result {
                    Ok(()) => (false, this.catalog.t(done).into()),
                    Err(error) => (true, error.into()),
                });
                this.reload(cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        self.removing = None;
        self.change(cx, "VersionControlSettings.removeSuccess", move |core| async move { core.remove_account(id).await });
    }

    pub fn set_default(&mut self, id: String, cx: &mut Context<Self>) {
        self.change(cx, "VersionControlSettings.defaultSet", move |core| async move { core.set_default_account(id).await });
    }

    fn render_form(&self, kind: Kind, cx: &mut Context<Self>) -> AnyElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("VersionControlSettings.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let label = |text: SharedString| div().w_32().flex_none().text_sm().child(text);
        let line = |name: SharedString, id: &'static str, input: &Entity<InputState>| {
            h_flex().gap_2().items_center().child(label(name)).child(div().id(id).test_support().w(px(380.)).child(Input::new(input).small()))
        };
        let hint = match kind {
            Kind::GitHub => t("tokenHint"),
            Kind::GitLab => t("gitlabTokenHint"),
            Kind::Gitea => t("giteaTokenHint"),
            Kind::Plain => t("gitAccount.passwordHint"),
        };
        v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().border)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(format!("{} · {}", t("addAccount"), kind.name(&self.catalog))))
            .child(line(t("serverUrl"), "account-server", &self.server))
            .when(kind == Kind::Plain, |form| form.child(line(t("gitAccount.username"), "account-username", &self.username)))
            .child(line(if kind == Kind::Plain { t("gitAccount.password") } else { t("token") }, "account-token", &self.token))
            .child(div().text_xs().text_color(muted).child(hint))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().id("account-add").test_support().child(
                            Button::new("account-add-button")
                                .primary()
                                .small()
                                .disabled(self.busy)
                                .label(match (self.busy, kind) {
                                    (true, _) => t("validating"),
                                    (false, Kind::Plain) => t("gitAccount.add"),
                                    (false, _) => t("validateAndAdd"),
                                })
                                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                        ),
                    )
                    .child(Button::new("account-form-cancel").ghost().small().label(t("removeCancel")).on_click(cx.listener(|this, _, window, cx| this.begin(None, window, cx)))),
            )
            .into_any_element()
    }
}

impl Render for AccountsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("VersionControlSettings.{key}")).into() };
        let form = self.adding.map(|kind| self.render_form(kind, cx));
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let git: Option<SharedString> = self.git.as_ref().map(|git| match git {
            Some((version, path)) => format!("{} · {} {version} · {} {path}", t("gitDetected"), t("gitVersion"), t("gitPath")).into(),
            None => t("gitNotFound"),
        });
        let kinds: Vec<_> = Kind::ALL
            .into_iter()
            .map(|kind| {
                let on = self.adding == Some(kind);
                div().id(SharedString::from(format!("account-kind-{}", kind.key()))).test_support().child(
                    Button::new(SharedString::from(format!("account-kind-button-{}", kind.key())))
                        .xsmall()
                        .when(on, |button| button.outline())
                        .when(!on, |button| button.ghost())
                        .label(kind.name(&self.catalog))
                        .on_click(cx.listener(move |this, _, window, cx| this.begin(Some(kind), window, cx))),
                )
            })
            .collect();
        let lines: Vec<AnyElement> = self
            .listed
            .iter()
            .enumerate()
            .map(|(index, account)| {
                let id = account.id.clone();
                let actions: AnyElement = if self.removing.as_deref() == Some(account.id.as_str()) {
                    let question: SharedString = self.catalog.tf("VersionControlSettings.removeConfirmMessage", &[("username", account.username.as_str().into())]).into();
                    h_flex()
                        .flex_none()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(theme.danger).child(question))
                        .child(
                            div().id(("account-remove-confirm", index)).test_support().child(
                                Button::new(("account-remove-confirm-button", index))
                                    .danger()
                                    .xsmall()
                                    .label(t("removeConfirm"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.remove(id.clone(), cx))),
                            ),
                        )
                        .child(Button::new(("account-remove-cancel", index)).ghost().xsmall().label(t("removeCancel")).on_click(cx.listener(|this, _, _, cx| this.ask_remove(None, cx))))
                        .into_any_element()
                } else {
                    let (to_default, to_remove) = (id.clone(), id.clone());
                    h_flex()
                        .flex_none()
                        .gap_2()
                        .when(!account.default, |actions| {
                            actions.child(
                                div().id(("account-default", index)).test_support().child(
                                    Button::new(("account-default-button", index))
                                        .ghost()
                                        .xsmall()
                                        .label(t("setDefault"))
                                        .on_click(cx.listener(move |this, _, _, cx| this.set_default(to_default.clone(), cx))),
                                ),
                            )
                        })
                        .child(
                            div().id(("account-remove", index)).test_support().child(
                                Button::new(("account-remove-button", index))
                                    .ghost()
                                    .xsmall()
                                    .label(t("removeAccount"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.ask_remove(Some(&to_remove), cx))),
                            ),
                        )
                        .into_any_element()
                };
                h_flex()
                    .w_full()
                    .py_1()
                    .gap_3()
                    .items_center()
                    .child(div().flex_none().w_20().text_xs().text_color(muted).child(account.kind.name(&self.catalog)))
                    .child(div().flex_none().text_sm().child(account.username.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_xs().font_family(theme.mono_font_family.clone()).text_color(muted).child(account.server.clone()))
                    .when(account.default, |line| line.child(div().flex_none().px_1().rounded_sm().border_1().border_color(theme.border).text_xs().text_color(muted).child(t("defaultLabel"))))
                    .child(actions)
                    .into_any_element()
            })
            .collect();
        let said = self.said.clone().map(|(failed, words)| div().text_xs().text_color(if failed { cx.theme().danger } else { cx.theme().success }).child(words));
        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("gitTitle")))
            .children(git.map(|git| div().text_xs().text_color(muted).child(git)))
            .child(div().pt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("gitAccount.sectionTitle")))
            .child(div().text_xs().text_color(muted).child(t("githubDescription")))
            .when(self.loaded && lines.is_empty(), |section| section.child(div().text_xs().text_color(muted).child(t("gitAccount.noAccounts"))))
            .children(lines)
            .child(h_flex().gap_2().items_center().child(div().text_xs().text_color(muted).child(t("addAccount"))).children(kinds))
            .children(form)
            .children(said)
    }
}

#[cfg(test)]
mod tests {
    use super::{wanted, Kind, Missing};

    #[test]
    fn an_accounts_kind_is_read_from_what_is_stored_and_written_back_the_same() {
        for kind in Kind::ALL {
            assert_eq!(Kind::of(kind.provider(), "https://git.example.com"), kind);
        }
        // Stored before kinds were written down: GitHub's on github.com, a plain credential elsewhere.
        assert_eq!(Kind::of(None, "https://github.com"), Kind::GitHub);
        assert_eq!(Kind::of(None, "https://github.com/"), Kind::GitHub);
        assert_eq!(Kind::of(None, "https://git.example.com"), Kind::Plain);
        assert_eq!(Kind::of(Some("something new"), "https://git.example.com"), Kind::Plain);
    }

    #[test]
    fn a_form_says_the_first_thing_it_is_missing() {
        // Where the kind has a server of its own, none need be named.
        assert_eq!(wanted(Kind::GitHub, "", "", " tok "), Ok((String::new(), String::new(), "tok".to_string())));
        assert_eq!(wanted(Kind::GitLab, " https://gitlab.example.com ", "", "tok").unwrap().0, "https://gitlab.example.com");
        assert_eq!(wanted(Kind::Gitea, " ", "", "tok"), Err(Missing::Server));
        assert_eq!(wanted(Kind::Plain, "", "me", "tok"), Err(Missing::Server));
        // Only a plain server has to be told whose the token is.
        assert_eq!(wanted(Kind::Plain, "https://git.example.com", " ", "tok"), Err(Missing::Username));
        assert_eq!(wanted(Kind::Gitea, "https://git.example.com", "", "tok").unwrap().1, "");
        assert_eq!(wanted(Kind::GitHub, "", "", "  "), Err(Missing::Token));
    }
}
