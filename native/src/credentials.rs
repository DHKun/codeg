//! Asking who is at the keyboard, when a git server will not go on without
//! knowing: a fetch, a pull, a push or a clone that the server refused for
//! want of credentials is offered a small form, and tried again with what
//! is typed into it.
//!
//! For GitHub the form takes a personal access token, which is tried
//! against GitHub and, when it is taken, kept as an account (the same as
//! adding one on the settings page): the call is then tried again with the
//! account. For any other server it takes a name and a password, used for
//! the one call; kept as an account afterwards if the box is ticked and the
//! call went through.
//!
//! Only servers spoken to over HTTP are asked for: over SSH it is a key the
//! server wants, and no form can supply one.
//!
//! What is typed is never logged, and the secret's box is masked.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// A name and a secret for one call to a git server.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

// Not derived: a secret is not for printing, in a failed assertion or anywhere.
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials").field("username", &self.username).field("password", &"…").finish()
    }
}

/// Why a call to a git server did not go through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The reason, in git's words where it gave any.
    pub said: String,
    /// The server wanted to know who was asking, and nothing it was told
    /// satisfied it.
    pub wants_credentials: bool,
}

impl Refused {
    /// A failure that has nothing to do with who is asking.
    pub fn plainly(said: impl Into<String>) -> Self {
        Refused { said: said.into(), wants_credentials: false }
    }
}

/// The server a remote's address is on, as an account for it is filed:
/// scheme, host and port, as the core matches accounts to addresses.
/// `None` for an address that is not HTTP: there a password is no use.
pub fn server_of(address: &str) -> Option<String> {
    let address = address.trim();
    let (scheme, rest) = address.strip_prefix("https://").map(|rest| ("https", rest)).or_else(|| address.strip_prefix("http://").map(|rest| ("http", rest)))?;
    let host = rest.split('/').next().unwrap_or_default();
    // Without a name the address carries: `https://name@host/…`.
    let host = host.rsplit('@').next().unwrap_or_default().to_lowercase();
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// Whether a server is GitHub itself, where a token is what is asked for.
pub fn is_github(server: &str) -> bool {
    matches!(server, "https://github.com" | "http://github.com")
}

/// What the form gave when it was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialsEvent {
    /// Try again: with these for the one call, or with `None` now that an
    /// account for the server is stored. `keep` asks for the name and
    /// password to be kept as an account once they have worked.
    Entered { credentials: Option<Credentials>, keep: bool },
    Cancelled,
}

pub struct CredentialsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    server: String,
    username: Entity<InputState>,
    secret: Entity<InputState>,
    keep: bool,
    busy: bool,
    said: Option<SharedString>,
}

impl EventEmitter<CredentialsEvent> for CredentialsView {}

impl CredentialsView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, server: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let t = |key: &str| catalog.t(&format!("GitCredentialDialog.{key}"));
        let github = is_github(&server);
        let username = cx.new(|cx| InputState::new(window, cx).placeholder(t("usernamePlaceholder")));
        let secret = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(t(if github { "githubTokenPlaceholder" } else { "passwordPlaceholder" })));
        for input in [&username, &secret] {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.send(cx);
                }
            })
            .detach();
        }
        Self { core, catalog, server, username, secret, keep: true, busy: false, said: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn said(&self) -> Option<String> {
        self.said.as_ref().map(|said| said.to_string())
    }

    pub fn keeps(&self) -> bool {
        self.keep
    }

    pub fn toggle_keep(&mut self, cx: &mut Context<Self>) {
        self.keep = !self.keep;
        cx.notify();
    }

    /// The call was tried with what the form gave, and the server would
    /// still not have it: say so, and wait for another try.
    pub fn refuse(&mut self, cx: &mut Context<Self>) {
        self.busy = false;
        self.said = Some(self.catalog.t("GitCredentialDialog.invalidCredentials").into());
        cx.notify();
    }

    /// The call is under way with what the form gave.
    pub fn wait(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.said = None;
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(CredentialsEvent::Cancelled);
    }

    /// Send what is typed. Nothing is sent while a box that is needed is empty.
    pub fn send(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let secret = self.secret.read(cx).value().trim().to_string();
        if is_github(&self.server) {
            if secret.is_empty() {
                return;
            }
            // The token is tried against GitHub, and kept as an account if it is taken.
            self.busy = true;
            self.said = None;
            let (core, server) = (self.core.clone(), self.server.clone());
            let added = self.core.spawn(async move { core.add_account(crate::accounts::Kind::GitHub, server, String::new(), secret).await });
            cx.spawn(async move |this, cx| {
                let added = added.await.unwrap_or_else(|error| Err(error.to_string()));
                let _ = this.update(cx, |this, cx| match added {
                    Ok(_) => cx.emit(CredentialsEvent::Entered { credentials: None, keep: false }),
                    Err(error) => {
                        this.busy = false;
                        this.said = Some(error.into());
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let username = self.username.read(cx).value().trim().to_string();
        if username.is_empty() || secret.is_empty() {
            return;
        }
        cx.emit(CredentialsEvent::Entered { credentials: Some(Credentials { username, password: secret }), keep: self.keep });
    }
}

impl Render for CredentialsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("GitCredentialDialog.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let github = is_github(&self.server);
        let label = |text: SharedString| div().flex_none().w_24().text_xs().text_color(muted).child(text);
        v_flex()
            .w_full()
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t(if github { "githubTitle" } else { "title" })))
            .child(div().text_xs().text_color(muted).child(t(if github { "githubDescription" } else { "description" })))
            .child(div().text_xs().text_color(muted).font_family(theme.mono_font_family.clone()).child(SharedString::from(self.server.clone())))
            .when(!github, |form| {
                form.child(h_flex().gap_2().items_center().child(label(t("username"))).child(div().id("credentials-username").test_support().flex_1().child(Input::new(&self.username).small())))
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(label(t(if github { "githubToken" } else { "password" })))
                    .child(div().id("credentials-secret").test_support().flex_1().child(Input::new(&self.secret).small())),
            )
            .when(!github, |form| {
                form.child(
                    h_flex()
                        .id("credentials-keep")
                        .test_support()
                        .gap_2()
                        .items_center()
                        .cursor_pointer()
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_keep(cx)))
                        .child(div().flex_none().child(if self.keep { "☑" } else { "☐" }))
                        .child(t("saveCredentials")),
                )
            })
            .children(self.said.clone().map(|said| div().text_xs().text_color(theme.danger).child(said)))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().id("credentials-send").test_support().child(
                        Button::new("credentials-send-button")
                            .primary()
                            .small()
                            .label(match (self.busy, github) {
                                (true, _) => t("authenticating"),
                                (false, true) => t("githubAuthenticate"),
                                (false, false) => t("authenticate"),
                            })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ))
                    .child(div().id("credentials-cancel").test_support().child(
                        Button::new("credentials-cancel-button").ghost().small().label(t("cancel")).disabled(self.busy).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{is_github, server_of, Credentials};

    #[test]
    fn a_remotes_server_is_its_scheme_host_and_port() {
        assert_eq!(server_of("https://github.com/me/repo.git").as_deref(), Some("https://github.com"));
        assert_eq!(server_of(" https://me@Git.Example.com:8443/team/repo ").as_deref(), Some("https://git.example.com:8443"));
        assert_eq!(server_of("http://127.0.0.1:4000/repo.git").as_deref(), Some("http://127.0.0.1:4000"));
        assert_eq!(server_of("https://name:secret@host.example/x").as_deref(), Some("https://host.example"));
        // Not HTTP: a key is what such a server wants, and there is no form for one.
        for other in ["git@github.com:me/repo.git", "ssh://git@host/x.git", "/srv/git/repo.git", "", "https://"] {
            assert_eq!(server_of(other), None, "{other}");
        }
        assert!(is_github("https://github.com") && !is_github("https://github.example.com") && !is_github("https://gitlab.com"));
    }

    #[test]
    fn a_secret_is_not_printed() {
        let shown = format!("{:?}", Credentials { username: "me".into(), password: "hunter2".into() });
        assert!(shown.contains("me") && !shown.contains("hunter2"), "{shown}");
    }
}
