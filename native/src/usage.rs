//! What the agents' sessions have cost, added up: by day, by agent, by
//! model, by folder, and the conversations that cost the most.
//!
//! The counting is the core's (the Tauri build's "token usage"): it reads
//! the token counts out of the agents' own session records into a table of
//! its own, and reports from that. Reading the records is the slow part
//! and is only done when asked for ("refresh"); the page itself shows what
//! the table has.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::{how_long, short_count};
use crate::core::Core;
use crate::i18n::{Arg, Catalog};

/// How far back the report looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Days(u32),
    All,
}

impl Range {
    pub const OFFERED: [(Range, &'static str); 4] =
        [(Range::Days(7), "range7d"), (Range::Days(30), "range30d"), (Range::Days(90), "range90d"), (Range::All, "rangeAll")];
}

/// One row of a breakdown: who, and how much.
#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub label: String,
    pub tokens: u64,
    pub conversations: u64,
}

/// A day (or week, or month) of the trend.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub label: String,
    pub tokens: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Costly {
    pub conversation: i32,
    pub title: Option<String>,
    pub agent: String,
    pub tokens: u64,
}

/// What the core reports for a range.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Tokens: read, written, read from the cache, written to it.
    pub tokens: [u64; 4],
    pub total: u64,
    pub turns: u64,
    pub conversations: u64,
    pub active_days: u32,
    pub took_ms: u64,
    pub trend: Vec<Point>,
    pub by_agent: Vec<Share>,
    pub by_model: Vec<Share>,
    pub by_folder: Vec<Share>,
    pub costly: Vec<Costly>,
    /// When the table was last brought up to date, if it ever was.
    pub counted_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub enum UsageEvent {
    /// Show this conversation.
    Open(i32),
    Closed,
}

impl EventEmitter<UsageEvent> for UsageView {}

pub struct UsageView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    range: Range,
    report: Option<Report>,
    loading: bool,
    /// The agents' records are being read into the table.
    counting: bool,
    said: Option<(SharedString, bool)>,
    asked: u64,
}

impl UsageView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, cx: &mut Context<Self>) -> Self {
        let mut view = Self { core, catalog, range: Range::Days(30), report: None, loading: false, counting: false, said: None, asked: 0 };
        view.load(cx);
        view
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn report(&self) -> Option<&Report> {
        self.report.as_ref()
    }

    pub fn range(&self) -> Range {
        self.range
    }

    pub fn is_busy(&self) -> bool {
        self.loading || self.counting
    }

    /// Look at another range.
    pub fn set_range(&mut self, range: Range, cx: &mut Context<Self>) {
        if self.range != range {
            self.range = range;
            self.load(cx);
        }
    }

    /// Report from what the table has.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.asked += 1;
        let (asked, core, range) = (self.asked, self.core.clone(), self.range);
        cx.spawn(async move |this, cx| {
            let read = core.spawn({
                let core = core.clone();
                async move { core.usage_report(range).await }
            });
            let result = read.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(report) => this.report = Some(report),
                    Err(error) => this.said = Some((error.into(), true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Read the agents' session records for what has been added since the
    /// table was last brought up to date, and report again.
    pub fn count(&mut self, cx: &mut Context<Self>) {
        if self.counting {
            return;
        }
        self.counting = true;
        self.said = None;
        let core = self.core.clone();
        cx.spawn(async move |this, cx| {
            let counted = core.spawn({
                let core = core.clone();
                async move { core.usage_count().await }
            });
            let result = counted.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.counting = false;
                this.said = Some(match result {
                    Ok((synced, 0)) => (this.catalog.tf("TokenUsage.syncDone", &[("synced", Arg::Number(synced as f64))]).into(), false),
                    Ok(_) => (this.catalog.t("TokenUsage.syncFailed").into(), true),
                    Err(error) => (error.into(), true),
                });
                tracing::info!("[native] usage counted");
                this.load(cx);
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for UsageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("TokenUsage.{key}")).into() };
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let ranges = Range::OFFERED.map(|(range, key)| {
            div().id(SharedString::from(format!("usage-{key}"))).test_support().child(
                Button::new(SharedString::from(format!("usage-button-{key}")))
                    .xsmall()
                    .when(self.range == range, |button| button.outline())
                    .when(self.range != range, |button| button.ghost())
                    .label(t(key))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_range(range, cx))),
            )
        });
        let counted = match self.report.as_ref().and_then(|report| report.counted_at) {
            Some(at) => {
                let at = at.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string();
                self.catalog.tf("TokenUsage.lastSynced", &[("time", at.as_str().into())])
            }
            None => self.catalog.t("TokenUsage.lastSyncedNever"),
        };
        let header = h_flex()
            .flex_none()
            .h_10()
            .px_6()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(t("title")))
            .children(ranges)
            .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(counted))
            .child(div().id("usage-count").test_support().child(
                Button::new("usage-count-button")
                    .outline()
                    .xsmall()
                    .label(if self.counting { t("syncing") } else { t("refresh") })
                    .loading(self.counting)
                    .disabled(self.counting)
                    .on_click(cx.listener(|this, _, _, cx| this.count(cx))),
            ))
            .child(div().id("usage-close").test_support().child(
                Button::new("usage-close-button").ghost().xsmall().label(self.catalog.t("ImportSessions.close")).on_click(cx.listener(|_, _, _, cx| cx.emit(UsageEvent::Closed))),
            ));
        let Some(report) = self.report.clone() else {
            let note = div().p_6().text_sm().text_color(muted).child(self.catalog.t("SystemSettings.loading"));
            return v_flex().size_full().child(header).child(note);
        };

        let tile = |label: SharedString, value: String| {
            v_flex()
                .flex_1()
                .min_w(px(120.))
                .p_3()
                .gap_1()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .child(div().text_xs().text_color(muted).child(label))
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(value))
        };
        let tiles = h_flex()
            .gap_3()
            .flex_wrap()
            .child(tile(t("tileTotal"), short_count(report.total)))
            .child(tile(t("tileSessions"), report.conversations.to_string()))
            .child(tile(t("tileTurns"), report.turns.to_string()))
            .child(tile(t("tileActiveDays"), report.active_days.to_string()))
            .child(tile(t("tileGenTime"), how_long(&self.catalog, report.took_ms / 1000)));
        // Where the tokens went: the four kinds, as a share of all of them.
        let kinds = ["inputTokens", "outputTokens", "cacheRead", "cacheWrite"];
        let colours = [theme.primary, theme.success, theme.muted_foreground, theme.warning];
        let all: u64 = report.tokens.iter().sum::<u64>().max(1);
        let composition = v_flex()
            .gap_1()
            .child(h_flex().flex_none().h_2().w_full().rounded_full().overflow_hidden().bg(theme.muted).children(
                report.tokens.iter().zip(colours).map(|(count, colour)| div().h_full().w(relative(*count as f32 / all as f32)).bg(colour)),
            ))
            .child(h_flex().gap_4().flex_wrap().text_xs().children(kinds.iter().zip(report.tokens).zip(colours).map(|((kind, count), colour)| {
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(div().size_2().rounded_full().bg(colour))
                    .child(div().text_color(muted).child(t(kind)))
                    .child(short_count(count))
            })));
        // The trend: one bar to a day, as tall as the day's share of the tallest.
        let tallest = report.trend.iter().map(|point| point.tokens).max().unwrap_or(0).max(1);
        let trend = match report.trend.is_empty() {
            true => div().text_xs().text_color(muted).child(t("trendEmpty")).into_any_element(),
            // Not to be squeezed: in a column that scrolls, what has no
            // content of its own to hold it open gives way first.
            false => h_flex()
                .flex_none()
                .h(px(120.))
                .w_full()
                .gap(px(2.))
                .items_end()
                .children(report.trend.iter().map(|point| {
                    div()
                        .flex_1()
                        .min_w(px(2.))
                        .h(relative((point.tokens as f32 / tallest as f32).max(0.02)))
                        .rounded_t_sm()
                        .bg(if point.tokens > 0 { theme.primary } else { theme.muted })
                }))
                .into_any_element(),
        };
        let ends = (report.trend.len() > 1).then(|| {
            h_flex()
                .text_xs()
                .text_color(muted)
                .child(report.trend.first().map(|point| point.label.clone()).unwrap_or_default())
                .child(div().flex_1())
                .child(report.trend.last().map(|point| point.label.clone()).unwrap_or_default())
        });
        let heading = |text: SharedString| div().pt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(text);
        let breakdown = |title: SharedString, shares: &[Share]| {
            let most = shares.iter().map(|share| share.tokens).max().unwrap_or(0).max(1);
            v_flex()
                .flex_1()
                .min_w(px(240.))
                .gap_1()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .when(shares.is_empty(), |column| column.child(div().text_xs().text_color(muted).child(t("emptyBreakdown"))))
                .children(shares.iter().take(8).map(|share| {
                    v_flex()
                        .gap(px(2.))
                        .child(
                            h_flex()
                                .gap_2()
                                .text_xs()
                                .child(div().flex_1().min_w_0().truncate().child(share.label.clone()))
                                .child(div().flex_none().text_color(muted).child(short_count(share.tokens))),
                        )
                        .child(div().h_1().w(relative(share.tokens as f32 / most as f32)).rounded_full().bg(theme.primary.opacity(0.6)))
                }))
        };
        let untitled = t("untitledSession");
        let costly = report.costly.iter().enumerate().map(|(index, item)| {
            let id = item.conversation;
            h_flex()
                .id(("usage-conversation", index))
                .test_support()
                .py_1()
                .gap_3()
                .text_sm()
                .cursor_pointer()
                .hover(|row| row.bg(theme.accent))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(UsageEvent::Open(id))))
                .child(div().flex_1().min_w_0().truncate().child(item.title.clone().filter(|title| !title.trim().is_empty()).map_or(untitled.clone(), SharedString::from)))
                .child(div().flex_none().text_xs().text_color(muted).child(item.agent.clone()))
                .child(div().flex_none().w_16().text_xs().child(short_count(item.tokens)))
        });
        let empty = report.total == 0 && report.turns == 0;
        let body = v_flex()
            .id("usage-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_6()
            .gap_3()
            .children(self.said.clone().map(|(said, grave)| div().text_xs().text_color(if grave { theme.danger } else { muted }).child(said)))
            .when(empty, |body| {
                body.child(div().text_sm().child(t("emptyTitle"))).child(div().text_xs().text_color(muted).child(t("emptyHint")))
            })
            .child(tiles)
            .child(heading(t("compositionTitle")))
            .child(composition)
            .child(heading(t("trendTitle")))
            .child(trend)
            .children(ends)
            .child(heading(t("distributionTitle")))
            .child(
                h_flex()
                    .gap_6()
                    .items_start()
                    .flex_wrap()
                    .child(breakdown(t("byAgentTitle"), &report.by_agent))
                    .child(breakdown(t("byModelTitle"), &report.by_model))
                    .child(breakdown(t("byFolderTitle"), &report.by_folder)),
            )
            .child(heading(t("topSessionsTitle")))
            .when(report.costly.is_empty(), |body| body.child(div().text_xs().text_color(muted).child(t("topSessionsEmpty"))))
            .child(v_flex().max_w(px(720.)).children(costly));
        v_flex().size_full().child(header).child(body)
    }
}
