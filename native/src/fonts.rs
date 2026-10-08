//! The fonts of the interface, of code, and of the terminal: what the user
//! chose, checked against what is installed, and put on the toolkit's theme.
//!
//! The toolkit panics when it lays out text in a family the machine does
//! not have, so a family is only ever applied after it was found among the
//! installed ones, and one that has been uninstalled since it was chosen is
//! dropped when the choice is read back.
//!
//! The interface's size is the toolkit's unit for everything measured in
//! rems, so it scales the whole interface, not only its letters.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::core::Core;
use crate::i18n::Catalog;

/// The sizes that can be chosen, in pixels.
pub const SMALLEST: f32 = 10.0;
pub const LARGEST: f32 = 28.0;
/// The terminal's size when none is chosen.
const TERMINAL_SIZE: f32 = 13.0;
/// How many installed families are offered for what was typed.
const SUGGESTIONS: usize = 6;

/// A family and a size; each `None` is the toolkit's own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontChoice {
    pub family: Option<String>,
    pub size: Option<f32>,
}

/// What the user chose, as stored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fonts {
    pub interface: FontChoice,
    /// Code: blocks in answers, the file view, diffs.
    pub editor: FontChoice,
    pub terminal: FontChoice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Interface,
    Editor,
    Terminal,
}

impl Slot {
    pub const ALL: [Slot; 3] = [Slot::Interface, Slot::Editor, Slot::Terminal];

    fn label_key(self) -> &'static str {
        match self {
            Slot::Interface => "AppearanceSettings.fonts.interface",
            Slot::Editor => "AppearanceSettings.fonts.editor",
            Slot::Terminal => "AppearanceSettings.fonts.terminal",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Slot::Interface => "interface",
            Slot::Editor => "editor",
            Slot::Terminal => "terminal",
        }
    }

    pub fn parse(name: &str) -> Option<Slot> {
        Slot::ALL.into_iter().find(|slot| slot.id() == name)
    }
}

/// The installed family `wanted` names, in the installed spelling. Letter
/// case and outer blanks do not matter.
pub fn installed_name<'a>(wanted: &str, installed: &'a [String]) -> Option<&'a str> {
    let wanted = wanted.trim();
    installed.iter().map(String::as_str).find(|name| name.eq_ignore_ascii_case(wanted))
}

/// Installed families for what was typed so far: those that begin with it,
/// then those that contain it.
pub fn suggestions<'a>(typed: &str, installed: &'a [String], limit: usize) -> Vec<&'a str> {
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() {
        return Vec::new();
    }
    let lowered: Vec<(String, &str)> = installed.iter().map(|name| (name.to_lowercase(), name.as_str())).collect();
    let begins = lowered.iter().filter(|(lower, _)| lower.starts_with(&typed));
    let contains = lowered.iter().filter(|(lower, _)| !lower.starts_with(&typed) && lower.contains(&typed));
    let mut found: Vec<&str> = begins.chain(contains).map(|(_, name)| *name).collect();
    found.dedup();
    found.truncate(limit);
    found
}

fn checked_size(size: Option<f32>) -> Option<f32> {
    size.filter(|size| size.is_finite()).map(|size| size.round().clamp(SMALLEST, LARGEST))
}

impl FontChoice {
    fn checked(self, installed: &[String]) -> FontChoice {
        FontChoice {
            family: self.family.and_then(|family| installed_name(&family, installed).map(str::to_string)),
            size: checked_size(self.size),
        }
    }
}

impl Fonts {
    /// The choice with what cannot be used taken out: families that are not
    /// installed, sizes outside what can be chosen.
    pub fn checked(self, installed: &[String]) -> Fonts {
        Fonts {
            interface: self.interface.checked(installed),
            editor: self.editor.checked(installed),
            terminal: self.terminal.checked(installed),
        }
    }

    pub fn slot(&self, slot: Slot) -> &FontChoice {
        match slot {
            Slot::Interface => &self.interface,
            Slot::Editor => &self.editor,
            Slot::Terminal => &self.terminal,
        }
    }

    fn slot_mut(&mut self, slot: Slot) -> &mut FontChoice {
        match slot {
            Slot::Interface => &mut self.interface,
            Slot::Editor => &mut self.editor,
            Slot::Terminal => &mut self.terminal,
        }
    }
}

/// What the toolkit's theme had before any choice was applied: what a
/// cleared choice goes back to.
#[derive(Clone)]
struct Defaults {
    family: SharedString,
    size: f32,
    mono_family: SharedString,
    mono_size: f32,
}

impl Global for Defaults {}

/// What is chosen right now, as last applied.
struct Chosen(Fonts);

impl Global for Chosen {}

/// The fonts in force: what was last applied, or nothing chosen.
pub fn current(cx: &App) -> Fonts {
    cx.try_global::<Chosen>().map(|chosen| chosen.0.clone()).unwrap_or_default()
}

/// Change what is chosen: applied at once, and stored in the order the
/// changes were made.
pub fn change(core: &Arc<Core>, cx: &mut App, edit: impl FnOnce(&mut Fonts)) -> Fonts {
    let mut fonts = current(cx);
    edit(&mut fonts);
    let fonts = apply(&fonts, cx);
    let (stored, writer) = (fonts.clone(), core.clone());
    let done = core.in_order(async move { writer.set_fonts(&stored).await });
    cx.background_spawn(async move {
        if let Ok(Err(error)) = done.await {
            tracing::error!("[native] saving the fonts failed: {error}");
        }
    })
    .detach();
    fonts
}

/// The interface one pixel larger or smaller (`by`), or with `None` back
/// to the toolkit's own size: the keys that zoom.
pub fn zoom(core: &Arc<Core>, cx: &mut App, by: Option<f32>) {
    let now: f32 = cx.theme().font_size.into();
    change(core, cx, |fonts| fonts.interface.size = by.map(|by| (now + by).round().clamp(SMALLEST, LARGEST)));
}

/// The terminal's font. The toolkit's theme has one monospace font, which
/// code takes; the terminal may have its own.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalFont {
    pub family: SharedString,
    pub size: f32,
}

impl Global for TerminalFont {}

impl TerminalFont {
    /// The font to draw a terminal in right now.
    pub fn current(cx: &App) -> TerminalFont {
        cx.try_global::<TerminalFont>()
            .cloned()
            .unwrap_or_else(|| TerminalFont { family: cx.theme().mono_font_family.clone(), size: TERMINAL_SIZE })
    }
}

/// The height of a line of code in a list that draws its own rows.
pub fn code_line_height(cx: &App) -> Pixels {
    px((f32::from(cx.theme().mono_font_size) * 1.4).round())
}

/// The families this machine has.
pub fn installed(cx: &App) -> Vec<String> {
    let mut names = cx.text_system().all_font_names();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// Put the choice on the toolkit's theme and redraw. Returns the choice as
/// applied: without families that are not installed.
pub fn apply(fonts: &Fonts, cx: &mut App) -> Fonts {
    let fonts = fonts.clone().checked(&installed(cx));
    if !cx.has_global::<Defaults>() {
        let theme = cx.theme();
        let defaults = Defaults {
            family: theme.font_family.clone(),
            size: theme.font_size.into(),
            mono_family: theme.mono_font_family.clone(),
            mono_size: theme.mono_font_size.into(),
        };
        cx.set_global(defaults);
    }
    let defaults = cx.global::<Defaults>().clone();
    let family = |choice: &FontChoice, default: &SharedString| -> SharedString {
        choice.family.clone().map(SharedString::from).unwrap_or_else(|| default.clone())
    };
    cx.set_global(TerminalFont {
        family: family(&fonts.terminal, &defaults.mono_family),
        size: fonts.terminal.size.unwrap_or(TERMINAL_SIZE),
    });
    let said = |choice: &FontChoice, size: f32| format!("{size:.0}px/{}", if choice.family.is_some() { "chosen" } else { "default" });
    tracing::info!(
        "[native] fonts interface={} editor={} terminal={}",
        said(&fonts.interface, fonts.interface.size.unwrap_or(defaults.size)),
        said(&fonts.editor, fonts.editor.size.unwrap_or(defaults.mono_size)),
        said(&fonts.terminal, fonts.terminal.size.unwrap_or(TERMINAL_SIZE)),
    );
    Theme::update(cx, |theme| {
        theme.font_family = family(&fonts.interface, &defaults.family);
        theme.font_size = px(fonts.interface.size.unwrap_or(defaults.size));
        theme.mono_font_family = family(&fonts.editor, &defaults.mono_family);
        theme.mono_font_size = px(fonts.editor.size.unwrap_or(defaults.mono_size));
    });
    cx.set_global(Chosen(fonts.clone()));
    fonts
}

/// The sizes in force, for the page to show beside the steppers.
fn sizes_in_force(cx: &App) -> [f32; 3] {
    [cx.theme().font_size.into(), cx.theme().mono_font_size.into(), TerminalFont::current(cx).size]
}

pub struct FontsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    installed: Rc<Vec<String>>,
    boxes: [Entity<InputState>; 3],
    /// The families offered for what is being typed, and in which box.
    offered: Option<(Slot, Vec<SharedString>)>,
    /// The box whose text names no installed family.
    unknown: Option<Slot>,
}

impl FontsView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let installed = Rc::new(installed(cx));
        let fonts = current(cx);
        let boxes = Slot::ALL.map(|slot| {
            let family = fonts.slot(slot).family.clone().unwrap_or_default();
            let placeholder = catalog.t("AppearanceSettings.fonts.customPlaceholder");
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(family));
            cx.subscribe_in(&state, window, move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.typed(slot, cx),
                InputEvent::PressEnter { .. } => {
                    let typed = this.boxes[slot as usize].read(cx).value().to_string();
                    this.set_family(slot, Some(typed), window, cx);
                }
                _ => {}
            })
            .detach();
            state
        });
        Self { core, catalog, installed, boxes, offered: None, unknown: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    /// What is chosen: the one record of it, which the keys that zoom
    /// change too.
    pub fn fonts(&self, cx: &App) -> Fonts {
        current(cx)
    }

    pub fn installed(&self) -> &[String] {
        &self.installed
    }

    pub fn offered(&self) -> Option<(Slot, Vec<String>)> {
        self.offered.as_ref().map(|(slot, names)| (*slot, names.iter().map(|name| name.to_string()).collect()))
    }

    pub fn is_unknown(&self, slot: Slot) -> bool {
        self.unknown == Some(slot)
    }

    fn typed(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let typed = self.boxes[slot as usize].read(cx).value().to_string();
        let exact = installed_name(&typed, &self.installed).is_some();
        let offered: Vec<SharedString> = if exact {
            Vec::new()
        } else {
            suggestions(&typed, &self.installed, SUGGESTIONS).into_iter().map(|name| name.to_string().into()).collect()
        };
        self.unknown = (!typed.trim().is_empty() && !exact).then_some(slot);
        self.offered = (!offered.is_empty()).then_some((slot, offered));
        cx.notify();
    }

    /// Change what is chosen. (Stored in the order the changes were made:
    /// a family and then a size, each saved on its own, once landed the
    /// other way round.)
    fn edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Fonts)) {
        let core = self.core.clone();
        change(&core, cx, edit);
        cx.notify();
    }

    /// Choose a family by name, or with `None` or an empty name go back to
    /// the toolkit's own. A name that is not installed changes nothing.
    pub fn set_family(&mut self, slot: Slot, family: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = family.map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
        let chosen = match &wanted {
            None => None,
            Some(name) => match installed_name(name, &self.installed) {
                Some(installed) => Some(installed.to_string()),
                None => {
                    self.unknown = Some(slot);
                    cx.notify();
                    return;
                }
            },
        };
        self.unknown = None;
        self.offered = None;
        // The box shows the family as it is installed.
        let shown = chosen.clone().unwrap_or_default();
        if self.boxes[slot as usize].read(cx).value().as_ref() != shown.as_str() {
            self.boxes[slot as usize].update(cx, |state, cx| state.set_value(shown, window, cx));
        }
        if current(cx).slot(slot).family != chosen {
            self.edit(cx, |fonts| fonts.slot_mut(slot).family = chosen);
        }
        cx.notify();
    }

    /// One pixel larger or smaller, within what can be chosen.
    pub fn step(&mut self, slot: Slot, by: f32, cx: &mut Context<Self>) {
        let now = sizes_in_force(cx)[slot as usize];
        let next = (now + by).round().clamp(SMALLEST, LARGEST);
        if next != now {
            self.set_size(slot, Some(next), cx);
        }
    }

    /// Choose a size in pixels, or with `None` go back to the toolkit's own.
    pub fn set_size(&mut self, slot: Slot, size: Option<f32>, cx: &mut Context<Self>) {
        let size = checked_size(size);
        if current(cx).slot(slot).size != size {
            self.edit(cx, |fonts| fonts.slot_mut(slot).size = size);
        }
    }

    /// Everything back to the toolkit's own.
    pub fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unknown = None;
        self.offered = None;
        for state in &self.boxes {
            state.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if current(cx) != Fonts::default() {
            self.edit(cx, |fonts| *fonts = Fonts::default());
        }
        cx.notify();
    }
}

impl Render for FontsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let sizes = sizes_in_force(cx);
        let muted = cx.theme().muted_foreground;
        let rows = Slot::ALL.map(|slot| {
            let size = sizes[slot as usize];
            let offered = self.offered.as_ref().filter(|(at, _)| *at == slot).map(|(_, names)| names.clone());
            let row = h_flex()
                .gap_3()
                .items_center()
                .child(div().flex_none().w_16().text_sm().child(t(slot.label_key())))
                .child(
                    div()
                        .id(SharedString::from(format!("font-family-{}", slot.id())))
                        .test_support()
                        .w(px(280.))
                        .child(Input::new(&self.boxes[slot as usize]).small()),
                )
                .child(div().flex_none().text_xs().text_color(muted).child(t("AppearanceSettings.fonts.fontSize")))
                .child(
                    div().id(SharedString::from(format!("font-smaller-{}", slot.id()))).test_support().child(
                        Button::new(SharedString::from(format!("font-smaller-button-{}", slot.id())))
                            .ghost()
                            .xsmall()
                            .label("−")
                            .disabled(size <= SMALLEST)
                            .on_click(cx.listener(move |this, _, _, cx| this.step(slot, -1., cx))),
                    ),
                )
                .child(div().flex_none().w_6().text_sm().child(format!("{size:.0}")))
                .child(
                    div().id(SharedString::from(format!("font-larger-{}", slot.id()))).test_support().child(
                        Button::new(SharedString::from(format!("font-larger-button-{}", slot.id())))
                            .ghost()
                            .xsmall()
                            .label("+")
                            .disabled(size >= LARGEST)
                            .on_click(cx.listener(move |this, _, _, cx| this.step(slot, 1., cx))),
                    ),
                );
            // Under the box: installed families for what was typed, or that
            // what was typed is none of them.
            let under = match (offered, self.unknown == Some(slot)) {
                (Some(names), _) => Some(
                    h_flex()
                        .pl_16()
                        .ml_3()
                        .gap_1()
                        .flex_wrap()
                        .children(names.into_iter().enumerate().map(|(index, name)| {
                            let pick = name.to_string();
                            div().id(SharedString::from(format!("font-offer-{}-{index}", slot.id()))).test_support().child(
                                Button::new(SharedString::from(format!("font-offer-button-{}-{index}", slot.id())))
                                    .outline()
                                    .xsmall()
                                    .label(name)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_family(slot, Some(pick.clone()), window, cx)
                                    })),
                            )
                        }))
                        .into_any_element(),
                ),
                (None, true) => Some(
                    div()
                        .pl_16()
                        .ml_3()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(t("GeneralSettings.terminalShellNotInstalled"))
                        .into_any_element(),
                ),
                _ => None,
            };
            v_flex().gap_1().child(row).children(under)
        });
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("AppearanceSettings.fonts.sectionTitle")))
                    .when(current(cx) != Fonts::default(), |header| {
                        header.child(
                            div().id("fonts-reset").test_support().child(
                                Button::new("fonts-reset-button")
                                    .ghost()
                                    .xsmall()
                                    .label(t("ShortcutSettings.resetDefault"))
                                    .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx))),
                            ),
                        )
                    }),
            )
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{installed_name, suggestions, FontChoice, Fonts, LARGEST, SMALLEST};

    fn installed() -> Vec<String> {
        ["Fira Code", "FiraGO", "JetBrains Mono", "Noto Sans", "Noto Sans CJK SC", "Noto Sans Mono", "思源宋体"]
            .map(str::to_string)
            .to_vec()
    }

    #[test]
    fn a_family_is_only_taken_when_it_is_installed() {
        let installed = installed();
        assert_eq!(installed_name("  jetbrains mono ", &installed), Some("JetBrains Mono"));
        assert_eq!(installed_name("思源宋体", &installed), Some("思源宋体"));
        assert_eq!(installed_name("Noto", &installed), None, "part of a name is not a family");
        assert_eq!(installed_name("", &installed), None);

        // What was stored on another day: one family gone since, sizes out of range.
        let stored = Fonts {
            interface: FontChoice { family: Some("Inter".into()), size: Some(15.4) },
            editor: FontChoice { family: Some("fira code".into()), size: Some(200.) },
            terminal: FontChoice { family: None, size: Some(f32::NAN) },
        };
        let usable = stored.checked(&installed);
        assert_eq!(usable.interface, FontChoice { family: None, size: Some(15.) });
        assert_eq!(usable.editor, FontChoice { family: Some("Fira Code".into()), size: Some(LARGEST) });
        assert_eq!(usable.terminal, FontChoice { family: None, size: None });
        assert_eq!(FontChoice { family: None, size: Some(1.) }.checked(&installed).size, Some(SMALLEST));
    }

    #[test]
    fn what_is_typed_is_met_with_installed_families() {
        let installed = installed();
        // Those that begin with it first, then those that have it inside.
        assert_eq!(suggestions("noto", &installed, 6), ["Noto Sans", "Noto Sans CJK SC", "Noto Sans Mono"]);
        assert_eq!(suggestions("mono", &installed, 6), ["JetBrains Mono", "Noto Sans Mono"]);
        assert_eq!(suggestions("FIRA", &installed, 1), ["Fira Code"]);
        assert_eq!(suggestions("思源", &installed, 6), ["思源宋体"]);
        assert!(suggestions("  ", &installed, 6).is_empty());
        assert!(suggestions("comic", &installed, 6).is_empty());
    }

    #[test]
    fn a_choice_is_read_back_from_what_an_older_build_stored() {
        // Nothing, part of it, and a field this build does not know.
        assert_eq!(serde_json::from_str::<Fonts>("{}").unwrap(), Fonts::default());
        let partial: Fonts = serde_json::from_str(r#"{"editor":{"size":15},"later":true}"#).unwrap();
        assert_eq!(partial.editor, FontChoice { family: None, size: Some(15.) });
        assert_eq!(partial.interface, FontChoice::default());
        let whole = Fonts { terminal: FontChoice { family: Some("Noto Sans Mono".into()), size: Some(14.) }, ..Default::default() };
        assert_eq!(serde_json::from_str::<Fonts>(&serde_json::to_string(&whole).unwrap()).unwrap(), whole);
    }
}
