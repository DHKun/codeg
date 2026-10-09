//! The application's own log, on the settings page: how much is recorded,
//! the latest of it, and where the files are.
//!
//! The recording is the core's (to files, and to a buffer in memory that
//! is what is shown here). Nothing here reads the log, or so much as looks
//! in its directory, until this part of the page is shown or asked to look
//! again: a log that watched itself would never be still, and a view that
//! is merely made has no business on the disk.

use std::rc::Rc;
use std::sync::Arc;

use codeg_lib::logging::LogLevel;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::{Arg, Catalog};

/// How many of the latest records are shown.
const SHOWN: usize = 500;
const ROW_HEIGHT: f32 = 22.0;

pub const LEVELS: [LogLevel; 6] = [LogLevel::Off, LogLevel::Error, LogLevel::Warn, LogLevel::Info, LogLevel::Debug, LogLevel::Trace];

/// One record of the log, as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at_ms: u64,
    pub level: SharedString,
    pub target: SharedString,
    pub message: SharedString,
}

/// A size in bytes, short: `512 B`, `1.2 MB`.
pub fn size_of(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}

pub struct LogsView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    /// What is recorded; `None` until it has been read.
    level: Option<LogLevel>,
    /// The level comes from the environment, and cannot be set here.
    locked: bool,
    /// Only records at least this grave are shown; `None` shows all.
    at_least: Option<LogLevel>,
    lines: Vec<Line>,
    files: Vec<(String, u64)>,
    directory: String,
    failure: Option<SharedString>,
    scroll: UniformListScrollHandle,
}

impl LogsView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, cx: &mut Context<Self>) -> Self {
        let read = core.spawn({
            let core = core.clone();
            async move { core.log_level().await }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok((level, locked))) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.level = Some(level);
                this.locked = locked;
                cx.notify();
            });
        })
        .detach();
        Self {
            core,
            catalog,
            level: None,
            locked: false,
            at_least: None,
            lines: Vec::new(),
            files: Vec::new(),
            directory: String::new(),
            failure: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn level(&self) -> Option<LogLevel> {
        self.level
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn files(&self) -> &[(String, u64)] {
        &self.files
    }

    /// Read the latest records and the list of files again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let (lines, files, directory) = self.core.recent_logs(SHOWN, self.at_least);
        self.lines = lines;
        self.files = files;
        self.directory = directory;
        self.scroll.scroll_to_item(self.lines.len().saturating_sub(1), ScrollStrategy::Bottom);
        cx.notify();
    }

    /// Show only records at least this grave, or with `None` all of them.
    pub fn show_at_least(&mut self, level: Option<LogLevel>, cx: &mut Context<Self>) {
        self.at_least = level;
        self.refresh(cx);
    }

    /// Record at this level from now on.
    pub fn set_level(&mut self, level: LogLevel, cx: &mut Context<Self>) {
        if self.locked || self.level == Some(level) {
            return;
        }
        let before = self.level.replace(level);
        self.failure = None;
        let core = self.core.clone();
        let stored = self.core.in_order(async move { core.set_log_level(level).await });
        cx.spawn(async move |this, cx| {
            let result = stored.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.level = before;
                    this.failure = Some(format!("{}: {error}", this.catalog.t("LogsSettings.levelSaveFailed")).into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_lines(&mut self, range: std::ops::Range<usize>, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        range
            .filter_map(|index| {
                let line = self.lines.get(index)?;
                let colour = match line.level.as_ref() {
                    "ERROR" => theme.danger,
                    "WARN" => theme.warning,
                    "INFO" => theme.foreground,
                    _ => theme.muted_foreground,
                };
                let at = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(line.at_ms as i64)
                    .map(|at| at.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
                    .unwrap_or_default();
                Some(
                    h_flex()
                        .h(rems(ROW_HEIGHT / 16.))
                        .w_full()
                        .px_2()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .child(div().flex_none().text_color(theme.muted_foreground).child(at))
                        .child(div().flex_none().w_10().text_color(colour).child(line.level.clone()))
                        .child(div().flex_none().max_w(px(220.)).truncate().text_color(theme.muted_foreground).child(line.target.clone()))
                        .child(div().flex_1().min_w_0().truncate().child(line.message.clone()))
                        .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for LogsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("LogsSettings.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let heading = |text: SharedString| div().text_sm().font_weight(FontWeight::SEMIBOLD).child(text);
        let levels = LEVELS.map(|level| {
            div().id(SharedString::from(format!("log-level-{}", level.directive()))).test_support().child(
                Button::new(SharedString::from(format!("log-level-button-{}", level.directive())))
                    .small()
                    .when(self.level == Some(level), |button| button.primary())
                    .disabled(self.locked || self.level.is_none())
                    .label(t(&format!("levels.{}", level.directive())))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_level(level, cx))),
            )
        });
        let shown = [None, Some(LogLevel::Error), Some(LogLevel::Warn), Some(LogLevel::Info), Some(LogLevel::Debug)].map(|level| {
            let key = level.map_or("all", LogLevel::directive);
            Button::new(SharedString::from(format!("log-show-{key}")))
                .xsmall()
                .when(self.at_least == level, |button| button.outline())
                .when(self.at_least != level, |button| button.ghost())
                .label(t(&format!("viewLevels.{key}")))
                .on_click(cx.listener(move |this, _, _, cx| this.show_at_least(level, cx)))
        });
        let files = self.files.iter().map(|(name, bytes)| {
            h_flex()
                .gap_3()
                .text_xs()
                .child(div().flex_none().font_family(cx.theme().mono_font_family.clone()).child(name.clone()))
                .child(div().flex_none().text_color(muted).child(size_of(*bytes)))
        });
        v_flex()
            .w_full()
            .gap_3()
            .child(heading(t("captureTitle")))
            .child(div().text_xs().text_color(muted).child(t("captureDescription")))
            .child(h_flex().gap_2().children(levels))
            .when(self.locked, |page| page.child(div().text_xs().text_color(cx.theme().warning).child(t("captureEnvLocked"))))
            .children(self.failure.clone().map(|why| div().text_xs().text_color(cx.theme().danger).child(why)))
            .child(
                h_flex()
                    .pt_2()
                    .gap_2()
                    .items_center()
                    .child(heading(t("viewerTitle")))
                    .child(div().flex_1().text_xs().text_color(muted).child(self.catalog.tf(
                        "LogsSettings.shownCount",
                        &[("shown", Arg::Number(self.lines.len() as f64)), ("total", Arg::Number(self.lines.len() as f64))],
                    )))
                    .children(shown)
                    .child(
                        div().id("log-refresh").test_support().child(
                            Button::new("log-refresh-button").outline().xsmall().label(t("refresh")).on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                        ),
                    ),
            )
            .child(match self.lines.is_empty() {
                true => div().text_xs().text_color(muted).child(t("empty")).into_any_element(),
                false => uniform_list("log-lines", self.lines.len(), cx.processor(Self::render_lines))
                    .track_scroll(&self.scroll)
                    .h(px(360.))
                    .w_full()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .font_family(cx.theme().mono_font_family.clone())
                    .into_any_element(),
            })
            .child(
                h_flex().pt_2().gap_2().items_center().child(heading(t("filesTitle"))).child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(self.directory.clone())).child(
                    Button::new("log-open-folder")
                        .outline()
                        .xsmall()
                        .label(t("openFolder"))
                        .on_click(cx.listener(|this, _, _, cx| match this.core.logs_directory() {
                            Ok(directory) => cx.open_with_system(std::path::Path::new(&directory)),
                            Err(error) => {
                                this.failure = Some(format!("{}: {error}", this.catalog.t("LogsSettings.openFolderFailed")).into());
                                cx.notify();
                            }
                        })),
                ),
            )
            .child(match self.files.is_empty() {
                true => div().text_xs().text_color(muted).child(t("filesEmpty")).into_any_element(),
                false => v_flex().gap_1().children(files).into_any_element(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::size_of;

    #[test]
    fn a_size_is_said_short() {
        assert_eq!([0, 512, 1024, 1_500_000, 12 * 1_048_576].map(size_of), ["0 B", "512 B", "1.0 KB", "1.4 MB", "12.0 MB"]);
    }
}
