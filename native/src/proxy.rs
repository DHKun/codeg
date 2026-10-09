//! The network proxy, on the settings page: whether there is one, its
//! address, and the hosts that go around it.
//!
//! It is the core's setting (the Tauri build's "system proxy"). Stored, it
//! is put into this process's environment, so the app's own requests and
//! every agent started afterwards go through it; a session that is open
//! keeps the environment it was started with.
//!
//! An address can carry a user name and a password, so nothing typed here
//! is ever logged.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// The proxy as the page shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proxy {
    pub enabled: bool,
    /// `scheme://host:port`; empty when none was ever given.
    pub address: String,
    /// Hosts reached directly, separated by commas; may be empty.
    pub around: String,
}

/// Why what is in the boxes cannot be saved, when it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrong {
    /// Switched on with no address to go through.
    NoAddress,
}

/// What the boxes amount to, or what is wrong with them.
pub fn wanted(enabled: bool, address: &str, around: &str) -> Result<Proxy, Wrong> {
    let (address, around) = (address.trim(), around.trim());
    if enabled && address.is_empty() {
        return Err(Wrong::NoAddress);
    }
    Ok(Proxy { enabled, address: address.to_string(), around: around.to_string() })
}

pub struct ProxyView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// What is stored.
    stored: Proxy,
    /// The switch as it stands on the page; stored when saved.
    enabled: bool,
    address: Entity<InputState>,
    around: Entity<InputState>,
    saving: bool,
    /// What the last save came to: `(it failed, the words)`.
    said: Option<(bool, SharedString)>,
    loaded: bool,
}

impl ProxyView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("http://127.0.0.1:7890"));
        let around = cx.new(|cx| InputState::new(window, cx).placeholder("example.com,10.0.0.0/8"));
        for input in [&address, &around] {
            cx.subscribe_in(input, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    // What was said of the last save is no longer about what is in the boxes.
                    if this.said.take().is_some() {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => this.save(window, cx),
                _ => {}
            })
            .detach();
        }

        let read = core.spawn({
            let core = core.clone();
            async move { core.proxy().await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.loaded = true;
                match result {
                    Ok(stored) => this.show(stored, window, cx),
                    Err(error) => {
                        let said = this.catalog.tf("SystemSettings.loadFailed", &[("message", error.as_str().into())]);
                        this.said = Some((true, said.into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();

        Self { core, catalog, stored: Proxy::default(), enabled: false, address, around, saving: false, said: None, loaded: false }
    }

    /// Put what is stored into the switch and the boxes.
    fn show(&mut self, stored: Proxy, window: &mut Window, cx: &mut Context<Self>) {
        self.enabled = stored.enabled;
        let (address, around) = (stored.address.clone(), stored.around.clone());
        self.address.update(cx, |input, cx| input.set_value(address, window, cx));
        self.around.update(cx, |input, cx| input.set_value(around, window, cx));
        self.stored = stored;
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    /// What is stored.
    pub fn stored(&self) -> &Proxy {
        &self.stored
    }

    /// The switch as it stands on the page.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// What the last save came to: `(it failed, the words)`.
    pub fn said(&self) -> Option<(bool, String)> {
        self.said.as_ref().map(|(failed, words)| (*failed, words.to_string()))
    }

    /// Flip the switch. Nothing is stored until it is saved.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.enabled = !self.enabled;
        self.said = None;
        cx.notify();
    }

    /// Store what the switch and the boxes say.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let wanted = match wanted(self.enabled, self.address.read(cx).value().as_ref(), self.around.read(cx).value().as_ref()) {
            Ok(wanted) => wanted,
            Err(Wrong::NoAddress) => {
                self.said = Some((true, self.catalog.t("SystemSettings.proxyRequired").into()));
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.said = None;
        let core = self.core.clone();
        cx.spawn_in(window, async move |this, cx| {
            let stored = core.in_order({
                let core = core.clone();
                async move { core.set_proxy(wanted).await }
            });
            let result = stored.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(stored) => {
                        tracing::info!("[native] proxy stored enabled={}", stored.enabled);
                        // As the core keeps it: the address with its scheme, the list without spaces.
                        this.show(stored, window, cx);
                        this.said = Some((false, this.catalog.t("SystemSettings.saveSuccess").into()));
                    }
                    Err(error) => {
                        let said = this.catalog.tf("SystemSettings.saveFailed", &[("message", error.as_str().into())]);
                        this.said = Some((true, said.into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for ProxyView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let muted = cx.theme().muted_foreground;
        let label = |text: SharedString| div().w_32().flex_none().text_sm().child(text);
        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("SystemSettings.proxyTitle")))
            .child(div().text_xs().text_color(muted).child(t("SystemSettings.proxyDescription")))
            .child(
                div().id("proxy-enabled").test_support().child(
                    Button::new("proxy-enabled-button")
                        .small()
                        .label(t("SystemSettings.enableProxy"))
                        .when(self.enabled, |button| button.primary())
                        .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
                ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(label(t("SystemSettings.proxyAddress")))
                    .child(div().id("proxy-address").test_support().w(px(360.)).child(Input::new(&self.address).small())),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(label(t("SystemSettings.proxyBypass")))
                    .child(div().id("proxy-around").test_support().w(px(360.)).child(Input::new(&self.around).small())),
            )
            .child(
                h_flex().gap_3().items_center().child(
                    div().id("proxy-save").test_support().child(
                        Button::new("proxy-save-button")
                            .small()
                            .primary()
                            .label(if self.saving { t("SystemSettings.saving") } else { t("SystemSettings.save") })
                            .disabled(self.saving || !self.loaded)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
                )
                .children(self.said.clone().map(|(failed, words)| {
                    div().text_xs().text_color(if failed { cx.theme().danger } else { cx.theme().success }).child(words)
                })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{wanted, Proxy, Wrong};

    #[test]
    fn a_proxy_switched_on_needs_an_address_and_one_switched_off_keeps_what_was_typed() {
        assert_eq!(wanted(true, "  ", "a.com"), Err(Wrong::NoAddress));
        assert_eq!(
            wanted(true, " 127.0.0.1:7890 ", " a.com, b.com "),
            Ok(Proxy { enabled: true, address: "127.0.0.1:7890".into(), around: "a.com, b.com".into() })
        );
        // Off: kept as typed for the next time it is switched on, address or not.
        assert_eq!(wanted(false, "", ""), Ok(Proxy::default()));
        assert_eq!(wanted(false, "socks5://h:1", ""), Ok(Proxy { enabled: false, address: "socks5://h:1".into(), around: String::new() }));
    }
}
