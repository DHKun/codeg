//! Quick messages: pieces of text kept to be sent again, managed on the
//! settings page and put into a composer from the button beside it.
//!
//! They are the core's own (the Tauri build's "quick messages"), stored in
//! its database. What is stored is also held for the whole application to
//! read, so that a composer can offer them without asking.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// One quick message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quick {
    pub id: i32,
    pub title: String,
    pub content: String,
}

/// The quick messages there are, for whoever wants to offer them.
#[derive(Clone, Default)]
pub struct Kept(pub Rc<Vec<Quick>>);

impl Global for Kept {}

impl Kept {
    pub fn current(cx: &App) -> Rc<Vec<Quick>> {
        cx.try_global::<Kept>().map(|kept| kept.0.clone()).unwrap_or_default()
    }
}

/// Read what is stored and hold it for the application.
pub fn load(core: Arc<Core>, cx: &mut App) {
    let read = core.spawn({
        let core = core.clone();
        async move { core.quick_messages().await }
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(items)) = read.await {
            let _ = cx.update(|cx| cx.set_global(Kept(Rc::new(items))));
        }
    })
    .detach();
}

pub struct QuickView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    items: Vec<Quick>,
    /// The one in the boxes, by its id.
    selected: Option<i32>,
    title: Entity<InputState>,
    content: Entity<TextareaState>,
    /// The delete button was pressed once: pressed again, it deletes.
    deleting: bool,
    said: Option<(SharedString, bool)>,
    loaded: bool,
}

impl QuickView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(catalog.t("QuickMessagesSettings.fields.titlePlaceholder")));
        let content =
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 18).placeholder(catalog.t("QuickMessagesSettings.fields.contentPlaceholder")));
        let mut view = Self { core, catalog, items: Vec::new(), selected: None, title, content, deleting: false, said: None, loaded: false };
        view.reload(None, cx);
        view
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn items(&self) -> &[Quick] {
        &self.items
    }

    pub fn selected(&self) -> Option<i32> {
        self.selected
    }

    /// Read the list again; `select` is then the one in the boxes.
    fn reload(&mut self, select: Option<i32>, cx: &mut Context<Self>) {
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.quick_messages().await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(items) => {
                        // For every composer, too.
                        cx.set_global(Kept(Rc::new(items.clone())));
                        this.items = items;
                        this.loaded = true;
                        if let Some(id) = select {
                            this.selected = Some(id).filter(|id| this.items.iter().any(|item| item.id == *id));
                        }
                    }
                    Err(error) => this.said = Some((format!("{}: {error}", this.catalog.t("QuickMessagesSettings.toasts.loadFailed")).into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Put one in the boxes, to look at or change.
    pub fn select(&mut self, id: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.iter().find(|item| item.id == id).cloned() else { return };
        self.selected = Some(id);
        self.deleting = false;
        self.said = None;
        self.title.update(cx, |title, cx| title.set_value(item.title, window, cx));
        self.content.update(cx, |content, cx| content.set_value(item.content, window, cx));
        cx.notify();
    }

    /// A new one, empty, in the boxes: it is stored when it is saved.
    pub fn begin_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.deleting = false;
        self.said = None;
        self.title.update(cx, |title, cx| {
            title.set_value("", window, cx);
            title.focus(window, cx);
        });
        self.content.update(cx, |content, cx| content.set_value("", window, cx));
        cx.notify();
    }

    /// Store what is in the boxes: as the one selected, or as a new one.
    /// One with nothing in it is not stored.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        let (title, content) = (self.title.read(cx).value().trim().to_string(), self.content.read(cx).value().to_string());
        if title.is_empty() && content.trim().is_empty() {
            return;
        }
        let title = if title.is_empty() { self.catalog.t("QuickMessagesSettings.untitled") } else { title };
        let (core, selected) = (self.core.clone(), self.selected);
        cx.spawn(async move |this, cx| {
            let stored = core.spawn({
                let core = core.clone();
                async move {
                    match selected {
                        Some(id) => core.quick_update(id, title, content).await.map(|_| id),
                        None => core.quick_create(title, content).await,
                    }
                }
            });
            let result = stored.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| match result {
                Ok(id) => {
                    let key = if selected.is_some() { "saved" } else { "created" };
                    this.said = Some((this.catalog.t(&format!("QuickMessagesSettings.toasts.{key}")).into(), false));
                    this.reload(Some(id), cx);
                }
                Err(error) => {
                    this.said = Some((format!("{}: {error}", this.catalog.t("QuickMessagesSettings.toasts.saveFailed")).into(), true));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Delete the one selected. Pressed once the button asks; pressed again, it does.
    pub fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        if !self.deleting {
            self.deleting = true;
            cx.notify();
            return;
        }
        self.begin_new(window, cx);
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let done = core.spawn({
                let core = core.clone();
                async move { core.quick_delete(id).await }
            });
            let result = done.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.said = Some(match result {
                    Ok(()) => (this.catalog.t("QuickMessagesSettings.toasts.deleted").into(), false),
                    Err(error) => (format!("{}: {error}", this.catalog.t("QuickMessagesSettings.toasts.deleteFailed")).into(), true),
                });
                this.reload(None, cx);
            });
        })
        .detach();
    }
}

impl Render for QuickView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("QuickMessagesSettings.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let rows = self.items.iter().enumerate().map(|(index, item)| {
            let id = item.id;
            div()
                .id(("quick", index))
                .test_support()
                .px_2()
                .py_1()
                .rounded_md()
                .text_sm()
                .truncate()
                .cursor_pointer()
                .when(self.selected == Some(id), |row| row.bg(theme.accent))
                .hover(|row| row.bg(theme.accent))
                .on_click(cx.listener(move |this, _, window, cx| this.select(id, window, cx)))
                .child(item.title.clone())
        });
        let list = v_flex()
            .id("quick-list")
            .flex_none()
            .w_56()
            .max_h(px(480.))
            .overflow_y_scroll()
            .gap_1()
            .children(rows)
            .when(self.loaded && self.items.is_empty(), |list| list.child(div().text_xs().text_color(muted).child(t("emptyList"))));
        let editor = v_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(t("fields.title")))
            .child(div().id("quick-title").test_support().child(Input::new(&self.title).small()))
            .child(div().text_xs().text_color(muted).child(t("fields.content")))
            .child(div().id("quick-content").test_support().child(Textarea::new(&self.content)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().id("quick-save").test_support().child(
                            Button::new("quick-save-button").primary().small().label(t("actions.save")).on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                        ),
                    )
                    .child(
                        div().id("quick-delete").test_support().child(
                            Button::new("quick-delete-button")
                                .small()
                                .when(self.deleting, |button| button.danger())
                                .when(!self.deleting, |button| button.ghost())
                                .disabled(self.selected.is_none())
                                .label(if self.deleting { t("confirmDelete.title") } else { t("actions.delete") })
                                .on_click(cx.listener(|this, _, window, cx| this.delete(window, cx))),
                        ),
                    ),
            )
            .children(self.said.clone().map(|(said, grave)| div().text_xs().text_color(if grave { theme.danger } else { muted }).child(said)));
        v_flex()
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("title")))
                    .child(div().flex_1().text_xs().text_color(muted).child(t("description")))
                    .child(
                        div().id("quick-new").test_support().child(
                            Button::new("quick-new-button")
                                .outline()
                                .small()
                                .label(t("actions.new"))
                                .on_click(cx.listener(|this, _, window, cx| this.begin_new(window, cx))),
                        ),
                    ),
            )
            .child(h_flex().gap_4().items_start().child(list).child(editor))
    }
}
