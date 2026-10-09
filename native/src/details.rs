//! What is known about the conversation in front: who is doing it and
//! where, the ids it goes by, how it stands, and what it has cost.
//!
//! The first comes from the conversation's row; what it cost is added up
//! by the core from the agent's own record of the session, read when the
//! panel is shown and again after each turn.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::{how_long, short_count};
use crate::core::Core;
use crate::i18n::Catalog;

/// A conversation, as its row and its folder's row have it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub id: i32,
    pub title: Option<String>,
    /// The agent's own id for the session.
    pub external_id: Option<String>,
    pub agent: String,
    pub model: Option<String>,
    /// As the core stores it: `in_progress`, `pending_review`, ….
    pub status: String,
    pub branch: Option<String>,
    pub folder: String,
    pub path: String,
    pub parent: Option<i32>,
    pub messages: u32,
    pub created: Option<chrono::DateTime<chrono::Utc>>,
    pub updated: Option<chrono::DateTime<chrono::Utc>>,
}

/// What a session has cost so far, as far as its agent keeps count.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    /// Tokens: read, written, read from the cache, written to it.
    pub tokens: Option<[u64; 4]>,
    pub total: Option<u64>,
    pub took_ms: u64,
    /// How much of the model's context is in use: `(used, of)`.
    pub context: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Cost {
    Unknown,
    Loading,
    Failed,
    Known(Option<Totals>),
}

pub struct DetailsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    shown: Option<Shown>,
    cost: Cost,
    asked: u64,
    /// The field whose value was last copied, to say so.
    copied: Option<SharedString>,
}

impl DetailsView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>) -> Self {
        Self { core, catalog, shown: None, cost: Cost::Unknown, asked: 0, copied: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// What the session has cost, once that has been read.
    pub fn totals(&self) -> Option<Totals> {
        match self.cost {
            Cost::Known(totals) => totals,
            _ => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        self.cost == Cost::Loading
    }

    /// Show another conversation (or none), or the same one as it is now.
    /// What it cost is read again when the conversation is another, or
    /// when `refresh` says something may have been added to it.
    pub fn set(&mut self, shown: Option<Shown>, refresh: bool, cx: &mut Context<Self>) {
        let another = self.shown.as_ref().map(|shown| shown.id) != shown.as_ref().map(|shown| shown.id);
        self.shown = shown;
        if another {
            self.cost = Cost::Unknown;
            self.copied = None;
        }
        if another || refresh {
            self.load(cx);
        }
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.shown.as_ref().map(|shown| shown.id) else { return };
        if self.cost == Cost::Unknown {
            self.cost = Cost::Loading;
        }
        self.asked += 1;
        let (asked, core) = (self.asked, self.core.clone());
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.conversation_totals(id).await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.cost = match result {
                    Ok(totals) => Cost::Known(totals),
                    Err(_) => Cost::Failed,
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// The fields and what they hold: `(the field's name in the catalog,
    /// its value)`. One with nothing to show is left out.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        let Some(shown) = &self.shown else { return Vec::new() };
        let when = |at: chrono::DateTime<chrono::Utc>| at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string();
        let status = match self.catalog.has(&format!("Folder.statusLabels.{}", shown.status)) {
            true => self.catalog.t(&format!("Folder.statusLabels.{}", shown.status)),
            false => shown.status.clone(),
        };
        let title = shown.title.clone().filter(|title| !title.trim().is_empty()).unwrap_or_else(|| self.catalog.t("Folder.sessionDetails.untitled"));
        [
            ("fieldTitle", Some(title)),
            ("sessionId", Some(shown.id.to_string())),
            ("externalId", shown.external_id.clone()),
            ("agent", Some(shown.agent.clone())),
            ("model", shown.model.clone()),
            ("status", Some(status)),
            ("gitBranch", shown.branch.clone()),
            ("folder", Some(shown.folder.clone())),
            ("folderPath", Some(shown.path.clone())),
            ("parentId", shown.parent.map(|parent| parent.to_string())),
            ("createdAt", shown.created.map(when)),
            ("updatedAt", shown.updated.map(when)),
        ]
        .into_iter()
        .filter_map(|(name, value)| Some((name, value.filter(|value| !value.trim().is_empty())?)))
        .collect()
    }

    /// What it cost, in the same shape.
    pub fn cost_fields(&self) -> Vec<(&'static str, String)> {
        let Cost::Known(Some(totals)) = self.cost else { return Vec::new() };
        let mut fields = Vec::new();
        let counted = totals.total.or(totals.tokens.map(|tokens| tokens.iter().sum())).filter(|total| *total > 0);
        fields.extend(counted.map(|total| ("totalTokens", short_count(total))));
        if let Some(tokens) = totals.tokens {
            let names = ["inputTokens", "outputTokens", "cacheRead", "cacheWrite"];
            fields.extend(names.into_iter().zip(tokens).filter(|(_, count)| *count > 0).map(|(name, count)| (name, short_count(count))));
        }
        if let Some((used, of)) = totals.context.filter(|(_, of)| *of > 0) {
            fields.push(("contextWindow", format!("{} / {} ({}%)", short_count(used), short_count(of), (used as f64 / of as f64 * 100.).round())));
        }
        if totals.took_ms > 0 {
            fields.push(("duration", how_long(&self.catalog, totals.took_ms.div_ceil(1000))));
        }
        fields
    }
}

impl Render for DetailsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Folder.sessionDetails.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let header = h_flex()
            .flex_none()
            .h_9()
            .px_3()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_1().text_sm().font_weight(FontWeight::MEDIUM).child(t("title")))
            .children(self.copied.clone().map(|field| {
                let said = self.catalog.tf("Folder.sessionDetails.copiedField", &[("field", field.as_ref().into())]);
                div().flex_none().text_xs().text_color(muted).child(said)
            }));
        let heading = |text: SharedString| div().px_3().pt_3().pb_1().text_xs().text_color(muted).child(text);
        // A line of it: the field, and its value, which a click copies.
        let line = |index: usize, name: &'static str, value: String, cx: &mut Context<Self>| {
            let (label, copied) = (t(name), value.clone());
            h_flex()
                .id(("detail", index))
                .test_support()
                .px_3()
                .py_1()
                .gap_3()
                .items_start()
                .text_sm()
                .cursor_pointer()
                .hover(|line| line.bg(cx.theme().accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    this.copied = Some(this.catalog.t(&format!("Folder.sessionDetails.{name}")).into());
                    cx.notify();
                }))
                .child(div().flex_none().w_24().text_color(muted).child(label))
                .child(div().flex_1().min_w_0().child(value))
        };
        let Some(_) = &self.shown else {
            let nothing = div().p_4().text_sm().text_color(muted).child(t("noActiveSession"));
            return v_flex().size_full().border_l_1().border_color(theme.border).child(header).child(nothing);
        };
        let fields = self.fields();
        let count = fields.len();
        let about: Vec<_> = fields.into_iter().enumerate().map(|(index, (name, value))| line(index, name, value, cx)).collect();
        let cost: Vec<_> = self.cost_fields().into_iter().enumerate().map(|(index, (name, value))| line(count + index, name, value, cx)).collect();
        let no_cost = match (&self.cost, cost.is_empty()) {
            (Cost::Loading | Cost::Unknown, _) => Some(t("loadingStats")),
            (Cost::Failed, _) => Some(t("loadFailed")),
            (Cost::Known(_), true) => Some(t("noStats")),
            (Cost::Known(_), false) => None,
        };
        v_flex()
            .size_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(header)
            .child(
                v_flex()
                    .id("details-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(about)
                    .child(heading(t("tokensHeading")))
                    .children(cost)
                    .when_some(no_cost, |body, said| body.child(div().px_3().py_1().text_sm().text_color(muted).child(said))),
            )
    }
}
