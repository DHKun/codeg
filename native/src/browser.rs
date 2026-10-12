//! The agents' way into a browser, on the settings page.
//!
//! This build embeds no browser. An agent that has to work in a web page
//! borrows the browser the user is signed in to, through BrowserSkill: a
//! command (`bsk`) the agent runs in its shell, a service of `bsk`'s own
//! behind it, and an extension in the browser. What tells an agent how to
//! use the command is a skill, a directory of instructions kept among the
//! agent's own skills. `bsk` installs that skill itself, for every agent it
//! knows; this page finds `bsk`, shows what it reports, and asks it to.
//!
//! `bsk` is not installed from here, nor is its extension: both are the
//! user's to put on their machine. And nothing is run until this part of
//! the page is shown or asked to look again: a view that is merely made has
//! no business starting programs.
//!
//! What is read of `bsk` is what its source says it prints
//! (`crates/bsk-cli/src/cli/install_skill.rs` and `skill_install/` in
//! Tencent/BrowserSkill, as of its 0.3 line):
//!
//! - `bsk --version`: one line, the version last on it.
//! - `bsk install-skill --list --json`: `{"harnesses": [{"id",
//!   "skills_dir", "detected", "detection_detail"?, "installed"}]}`. It only
//!   looks at the home directory; no service is started.
//! - `bsk install-skill --harness <id> [--force] --json`: `{"success",
//!   "exit_code", "results": [{"harness", "path", "status"}], "errors":
//!   [{"harness", "message"}]}`, also when it ends badly.
//! - `bsk doctor`: words for a person, shown as they are. It starts the
//!   service if it is not running, so it is run only when asked for.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

/// Where BrowserSkill says how it is installed.
pub const PROJECT_PAGE: &str = "https://github.com/Tencent/BrowserSkill";

/// An agent `bsk` can give its skill to (a "harness", in its words).
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Harness {
    pub id: String,
    /// Where that agent keeps its skills.
    pub skills_dir: PathBuf,
    /// Whether the agent is on this machine, as far as `bsk` can tell.
    #[serde(default)]
    pub detected: bool,
    /// What `bsk` went by.
    #[serde(default)]
    pub detection_detail: Option<String>,
    /// Whether the skill is there already.
    #[serde(default)]
    pub installed: bool,
}

/// What became of the skill for one agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Installed,
    Updated,
    /// It was there already, and was left as it was.
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Placed {
    pub harness: String,
    pub path: PathBuf,
    pub status: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct Refused {
    pub harness: String,
    pub message: String,
}

/// What `bsk install-skill … --json` reports.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Report {
    #[serde(default)]
    pub results: Vec<Placed>,
    #[serde(default)]
    pub errors: Vec<Refused>,
}

/// The first JSON document in what a command wrote: whatever follows it is
/// not this page's to read.
fn first_document<T: serde::de::DeserializeOwned>(written: &str) -> Result<T, String> {
    match serde_json::Deserializer::from_str(written).into_iter::<T>().next() {
        Some(Ok(read)) => Ok(read),
        Some(Err(error)) => Err(error.to_string()),
        None => Err("nothing was written".into()),
    }
}

/// The agents in what `bsk install-skill --list --json` wrote.
pub fn harnesses(written: &str) -> Result<Vec<Harness>, String> {
    #[derive(serde::Deserialize)]
    struct Listed {
        harnesses: Vec<Harness>,
    }
    first_document::<Listed>(written).map(|listed| listed.harnesses)
}

/// What `bsk install-skill --harness … --json` wrote.
pub fn report(written: &str) -> Result<Report, String> {
    first_document(written)
}

/// The version in what `bsk --version` wrote: the last word of its first line.
pub fn version_of(written: &str) -> String {
    written.lines().next().and_then(|line| line.split_whitespace().last()).unwrap_or_default().to_string()
}

/// The name an agent goes by, for the ids `bsk` has. One it adds later is
/// shown by its id.
pub fn name_of(id: &str) -> &str {
    match id {
        "codex" => "Codex",
        "codex-internal" => "Codex (internal)",
        "claude-code" => "Claude Code",
        "claudecode-internal" => "Claude Code (internal)",
        "cursor" => "Cursor",
        "openclaw" => "OpenClaw",
        "openclaw-internal" => "OpenClaw (internal)",
        "codebuddy" => "CodeBuddy",
        "workbuddy" => "WorkBuddy",
        "pi" => "Pi",
        "hermes" => "Hermes Agent",
        "kimi-code" => "Kimi Code",
        other => other,
    }
}

/// What a program wrote for a terminal, without the colours and cursor
/// movements among it.
pub fn without_escapes(written: &str) -> String {
    let mut out = String::with_capacity(written.len());
    let mut chars = written.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' if chars.peek() == Some(&'[') => {
                chars.next();
                // Parameters, then one final letter.
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            '\u{1b}' | '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// What the page knows of `bsk` itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Not looked for yet.
    Unknown,
    Missing,
    Found { path: PathBuf, version: String },
}

/// What `bsk doctor` said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub ok: bool,
    pub said: SharedString,
}

/// What became of asking for the skill for one agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Done(Outcome, PathBuf),
    Failed(String),
}

pub struct BrowserView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    tool: Tool,
    harnesses: Vec<Harness>,
    /// Why the list of agents could not be read.
    list_failure: Option<String>,
    /// The agent whose skill is being installed.
    installing: Option<String>,
    asked: HashMap<String, Asked>,
    checking: bool,
    checked: Option<Checked>,
    /// Each look at the machine, so that an older one that ends later does
    /// not write over a newer.
    looks: usize,
}

impl BrowserView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, _: &mut Context<Self>) -> Self {
        Self {
            core,
            catalog,
            tool: Tool::Unknown,
            harnesses: Vec::new(),
            list_failure: None,
            installing: None,
            asked: HashMap::new(),
            checking: false,
            checked: None,
            looks: 0,
        }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn tool(&self) -> &Tool {
        &self.tool
    }

    pub fn harnesses(&self) -> &[Harness] {
        &self.harnesses
    }

    pub fn harness(&self, id: &str) -> Option<&Harness> {
        self.harnesses.iter().find(|harness| harness.id == id)
    }

    pub fn asked(&self, id: &str) -> Option<&Asked> {
        self.asked.get(id)
    }

    pub fn checked(&self) -> Option<&Checked> {
        self.checked.as_ref()
    }

    pub fn is_busy(&self) -> bool {
        self.installing.is_some() || self.checking
    }

    /// This part of the page has come up: look at the machine.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.look(cx);
    }

    /// Find `bsk`, and ask it for its version and the agents it knows.
    pub fn look(&mut self, cx: &mut Context<Self>) {
        self.looks += 1;
        let look = self.looks;
        let core = self.core.clone();
        let found = self.core.spawn(async move {
            let path = core.browser_tool()?;
            let version = core.run_browser_tool(&["--version"], Duration::from_secs(10)).await.map(|ran| version_of(&ran.stdout)).unwrap_or_default();
            let listed = match core.run_browser_tool(&["install-skill", "--list", "--json"], Duration::from_secs(20)).await {
                Ok(ran) => harnesses(&ran.stdout).map_err(|error| if ran.stderr.trim().is_empty() { error } else { without_escapes(ran.stderr.trim()) }),
                Err(error) => Err(error),
            };
            Some((path, version, listed))
        });
        cx.spawn(async move |this, cx| {
            let found = found.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                if this.looks != look {
                    return;
                }
                match found {
                    None => {
                        this.tool = Tool::Missing;
                        this.harnesses.clear();
                        this.list_failure = None;
                    }
                    Some((path, version, listed)) => {
                        this.tool = Tool::Found { path, version };
                        match listed {
                            Ok(harnesses) => {
                                this.harnesses = harnesses;
                                this.list_failure = None;
                            }
                            Err(error) => this.list_failure = Some(error),
                        }
                    }
                }
                let with_skill = this.harnesses.iter().filter(|harness| harness.installed).count();
                tracing::info!("[native] browser tool found={} agents={} with_skill={with_skill}", matches!(this.tool, Tool::Found { .. }), this.harnesses.len());
                cx.notify();
            });
        })
        .detach();
    }

    /// Have `bsk` install its skill for one agent; with `again`, over the
    /// one that is there.
    pub fn install(&mut self, id: String, again: bool, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.installing = Some(id.clone());
        self.asked.remove(&id);
        let core = self.core.clone();
        let harness = id.clone();
        let ran = self.core.spawn(async move {
            let mut args = vec!["install-skill", "--harness", harness.as_str(), "--json"];
            if again {
                args.push("--force");
            }
            core.run_browser_tool(&args, Duration::from_secs(60)).await
        });
        cx.spawn(async move |this, cx| {
            let ran = ran.await.unwrap_or_else(|error| Err(error.to_string()));
            let asked = match ran {
                Err(error) => Asked::Failed(error),
                Ok(ran) => match report(&ran.stdout) {
                    Ok(report) => match (report.results.into_iter().find(|placed| placed.harness == id), report.errors.into_iter().next()) {
                        (Some(placed), _) => Asked::Done(placed.status, placed.path),
                        (None, Some(refused)) => Asked::Failed(refused.message),
                        (None, None) => Asked::Failed(without_escapes(ran.stderr.trim())),
                    },
                    // Not the report it should have written: what it said instead.
                    Err(error) => Asked::Failed(match without_escapes(ran.stderr.trim()) {
                        said if !said.is_empty() => said,
                        _ => error,
                    }),
                },
            };
            let _ = this.update(cx, |this, cx| {
                tracing::info!("[native] browser skill asked for: done={}", matches!(asked, Asked::Done(..)));
                this.installing = None;
                this.asked.insert(id, asked);
                // What is installed where has changed: read it again.
                this.look(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Run `bsk doctor` and keep what it says.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.checking = true;
        self.checked = None;
        let core = self.core.clone();
        let ran = self.core.spawn(async move { core.run_browser_tool(&["doctor"], Duration::from_secs(60)).await });
        cx.spawn(async move |this, cx| {
            let ran = ran.await.unwrap_or_else(|error| Err(error.to_string()));
            let checked = match ran {
                Ok(ran) => {
                    let said = [ran.stdout.trim_end(), ran.stderr.trim_end()].iter().filter(|part| !part.trim().is_empty()).map(|part| without_escapes(part)).collect::<Vec<_>>().join("\n");
                    Checked { ok: ran.ok, said: said.into() }
                }
                Err(error) => Checked { ok: false, said: error.into() },
            };
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                this.checked = Some(checked);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_harness(&self, harness: &Harness, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Native.browser.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let id = harness.id.clone();
        let installing = self.installing.as_deref() == Some(harness.id.as_str());
        let state = match (harness.detected, harness.installed) {
            (_, true) => div().text_color(cx.theme().success).child(t("installed")),
            (true, false) => div().text_color(muted).child(t("notInstalled")),
            (false, false) => div().text_color(muted).child(t("notDetected")),
        };
        let button = (harness.detected || harness.installed).then(|| {
            let again = harness.installed;
            div().id(SharedString::from(format!("browser-install-{id}"))).test_support().flex_none().child(
                Button::new(SharedString::from(format!("browser-install-button-{id}")))
                    .xsmall()
                    .when(again, |button| button.ghost())
                    .when(!again, |button| button.outline())
                    .disabled(self.is_busy())
                    .label(if installing { t("installing") } else if again { t("update") } else { t("install") })
                    .on_click(cx.listener(move |this, _, _, cx| this.install(id.clone(), again, cx))),
            )
        });
        let said = self.asked.get(&harness.id).map(|asked| match asked {
            Asked::Done(outcome, path) => {
                let key = match outcome {
                    Outcome::Installed => "Native.browser.resultInstalled",
                    Outcome::Updated => "Native.browser.resultUpdated",
                    Outcome::Skipped => "Native.browser.resultSkipped",
                };
                div().text_color(muted).child(self.catalog.tf(key, &[("path", path.display().to_string().into())]))
            }
            Asked::Failed(why) => div().text_color(cx.theme().danger).child(self.catalog.tf("Native.browser.failed", &[("message", why.as_str().into())])),
        });
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().flex_none().w_40().text_sm().when(!harness.detected && !harness.installed, |name| name.text_color(muted)).child(SharedString::from(name_of(&harness.id).to_string())))
                    .child(div().flex_none().w_24().text_xs().child(state))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(harness.skills_dir.display().to_string()),
                    )
                    .children(button),
            )
            .children(said.map(|said| div().pl_40().text_xs().child(said)))
    }
}

impl Render for BrowserView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(&format!("Native.browser.{key}")).into() };
        let muted = cx.theme().muted_foreground;
        let heading = |text: SharedString| div().text_sm().font_weight(FontWeight::SEMIBOLD).child(text);
        let look_again = div().id("browser-look").test_support().flex_none().child(
            Button::new("browser-look-button").outline().xsmall().label(t("lookAgain")).disabled(self.is_busy()).on_click(cx.listener(|this, _, _, cx| this.look(cx))),
        );
        let page = v_flex().w_full().gap_3().child(heading(t("title"))).child(div().text_xs().text_color(muted).child(t("description")));
        let page = match &self.tool {
            Tool::Unknown => page,
            Tool::Missing => page.child(div().text_sm().text_color(cx.theme().warning).child(t("notFound"))).child(
                h_flex().gap_2().child(look_again).child(
                    div()
                        .id("browser-project")
                        .test_support()
                        .flex_none()
                        .child(Button::new("browser-project-button").ghost().xsmall().label(t("projectPage")).on_click(|_, _, cx| cx.open_url(PROJECT_PAGE))),
                ),
            ),
            Tool::Found { path, version } => {
                let rows: Vec<AnyElement> = self.harnesses.iter().map(|harness| self.render_harness(harness, cx).into_any_element()).collect();
                let checked = self.checked.clone().map(|checked| {
                    v_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(if checked.ok { cx.theme().success } else { cx.theme().warning }).child(if checked.ok { t("doctorPassed") } else { t("doctorFailed") }))
                        .child(
                            div()
                                .id("browser-doctor-said")
                                .max_h(px(280.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded_md()
                                .bg(cx.theme().muted)
                                .text_xs()
                                .font_family(cx.theme().mono_font_family.clone())
                                .child(checked.said),
                        )
                });
                page.child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(div().flex_none().text_sm().child(self.catalog.tf("Native.browser.found", &[("version", version.as_str().into())])))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .child(self.catalog.tf("Native.browser.at", &[("path", path.display().to_string().into())])),
                        )
                        .child(look_again),
                )
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            div().id("browser-doctor").test_support().flex_none().child(
                                Button::new("browser-doctor-button")
                                    .outline()
                                    .xsmall()
                                    .label(if self.checking { t("doctorRunning") } else { t("doctor") })
                                    .disabled(self.is_busy())
                                    .on_click(cx.listener(|this, _, _, cx| this.check(cx))),
                            ),
                        )
                        .child(div().flex_1().min_w_0().text_xs().text_color(muted).child(t("doctorHint"))),
                )
                .children(checked)
                .child(div().pt_2().child(heading(t("agentsTitle"))))
                .child(div().text_xs().text_color(muted).child(t("agentsHint")))
                .children(self.list_failure.clone().map(|why| div().text_xs().text_color(cx.theme().danger).child(self.catalog.tf("Native.browser.listFailed", &[("message", why.as_str().into())]))))
                .children(rows)
            }
        };
        page
    }
}

#[cfg(test)]
mod tests {
    use super::{harnesses, name_of, report, version_of, without_escapes, Outcome, Placed, Refused};
    use std::path::PathBuf;

    #[test]
    fn the_list_of_agents_is_read_as_bsk_writes_it() {
        let written = r#"{
  "harnesses": [
    { "id": "claude-code", "skills_dir": "/home/u/.claude/skills", "detected": true, "detection_detail": "~/.claude, `claude` on PATH", "installed": false },
    { "id": "cursor", "skills_dir": "/home/u/.cursor/skills", "detected": false, "installed": false },
    { "id": "something-new", "skills_dir": "/home/u/.new/skills", "detected": true, "installed": true }
  ]
}"#;
        let listed = harnesses(written).unwrap();
        assert_eq!(listed.len(), 3);
        assert_eq!((listed[0].id.as_str(), listed[0].detected, listed[0].installed), ("claude-code", true, false));
        assert_eq!(listed[0].skills_dir, PathBuf::from("/home/u/.claude/skills"));
        assert_eq!(listed[1].detection_detail, None);
        // The names it goes by; an agent `bsk` learns of later keeps its id.
        assert_eq!(listed.iter().map(|harness| name_of(&harness.id)).collect::<Vec<_>>(), ["Claude Code", "Cursor", "something-new"]);
        assert!(harnesses("not json").is_err());
        assert!(harnesses("").is_err());
    }

    #[test]
    fn what_installing_reports_is_read_whether_it_went_well_or_not() {
        let well = r#"{ "success": true, "exit_code": 0, "results": [ { "harness": "claude-code", "path": "/home/u/.claude/skills/browser-skill", "status": "installed" } ], "errors": [] }"#;
        let read = report(well).unwrap();
        assert_eq!(read.results, [Placed { harness: "claude-code".into(), path: "/home/u/.claude/skills/browser-skill".into(), status: Outcome::Installed }]);
        assert!(read.errors.is_empty());

        let badly = r#"{ "success": false, "exit_code": 1, "results": [], "errors": [ { "harness": "codex", "message": "permission denied" } ] }
error: failed to install skill for 1 harness(es)"#;
        let read = report(badly).unwrap();
        assert_eq!(read.errors, [Refused { harness: "codex".into(), message: "permission denied".into() }]);
        for (status, outcome) in [("updated", Outcome::Updated), ("skipped", Outcome::Skipped)] {
            let written = format!(r#"{{"results":[{{"harness":"pi","path":"/p","status":"{status}"}}]}}"#);
            assert_eq!(report(&written).unwrap().results[0].status, outcome);
        }
    }

    #[test]
    fn the_version_and_plain_text_are_taken_out_of_what_was_written() {
        assert_eq!(version_of("bsk 0.3.0\n"), "0.3.0");
        assert_eq!(version_of("0.3.1"), "0.3.1");
        assert_eq!(version_of(""), "");
        assert_eq!(without_escapes("\u{1b}[32m✓\u{1b}[0m daemon running\r\n\u{1b}[1;31m×\u{1b}[0m no browser"), "✓ daemon running\n× no browser");
    }
}
