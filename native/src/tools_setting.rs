//! Which of the companion's tools agents are given, on the settings page.
//!
//! The companion program (`codeg-mcp`) is handed to each agent as an MCP
//! server; its tools come in groups the user switches on and off. These are
//! the core's own settings (the Tauri build's "in-session tools"). Only the
//! groups this shell serves are shown: handing work to another agent, notes
//! left while an agent works, an agent's questions, and reading another
//! session.
//!
//! A switch takes effect for sessions opened after it: an agent is told
//! its tools when it is launched.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::core::Core;
use crate::i18n::Catalog;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// `delegate_to_agent` and what goes with it.
    Delegation,
    /// `check_user_feedback`: notes left while the agent works.
    Feedback,
    /// `ask_user_question`.
    Ask,
    /// `get_session_info`.
    Sessions,
    /// Making an automation out of a conversation: it will start agents
    /// by itself afterwards.
    Automations,
    /// Putting a task on the board from a conversation.
    Taskboard,
}

impl Group {
    pub const ALL: [Group; 6] = [Group::Delegation, Group::Feedback, Group::Ask, Group::Sessions, Group::Automations, Group::Taskboard];

    /// The name of the group in the catalog's `AgentTools` section.
    fn key(self) -> &'static str {
        match self {
            Group::Delegation => "delegation",
            Group::Feedback => "feedback",
            Group::Ask => "ask",
            Group::Sessions => "sessions",
            Group::Automations => "automations",
            Group::Taskboard => "taskboard",
        }
    }

    pub fn parse(name: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|group| group.key() == name)
    }
}

/// Which groups are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToolGroups {
    pub delegation: bool,
    pub feedback: bool,
    pub ask: bool,
    pub sessions: bool,
    pub automations: bool,
    pub taskboard: bool,
}

impl ToolGroups {
    pub fn is_on(&self, group: Group) -> bool {
        match group {
            Group::Delegation => self.delegation,
            Group::Feedback => self.feedback,
            Group::Ask => self.ask,
            Group::Sessions => self.sessions,
            Group::Automations => self.automations,
            Group::Taskboard => self.taskboard,
        }
    }

    fn set(&mut self, group: Group, on: bool) {
        match group {
            Group::Delegation => self.delegation = on,
            Group::Feedback => self.feedback = on,
            Group::Ask => self.ask = on,
            Group::Sessions => self.sessions = on,
            Group::Automations => self.automations = on,
            Group::Taskboard => self.taskboard = on,
        }
    }
}

pub struct ToolsSettingView {
    core: Arc<Core>,
    catalog: Rc<Catalog>,
    groups: ToolGroups,
    loaded: bool,
    failure: Option<SharedString>,
}

impl ToolsSettingView {
    pub fn new(core: Arc<Core>, catalog: Rc<Catalog>, cx: &mut Context<Self>) -> Self {
        let read = core.spawn({
            let core = core.clone();
            async move { core.tool_groups().await }
        });
        cx.spawn(async move |this, cx| {
            let Ok(groups) = read.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.groups = groups;
                this.loaded = true;
                cx.notify();
            });
        })
        .detach();
        Self { core, catalog, groups: ToolGroups::default(), loaded: false, failure: None }
    }

    pub fn set_catalog(&mut self, catalog: Rc<Catalog>, cx: &mut Context<Self>) {
        self.catalog = catalog;
        cx.notify();
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn groups(&self) -> ToolGroups {
        self.groups
    }

    /// Give agents the group, or stop giving it.
    pub fn set_group(&mut self, group: Group, on: bool, cx: &mut Context<Self>) {
        self.groups.set(group, on);
        self.failure = None;
        let core = self.core.clone();
        // In the order the switches were pressed: see `Core::in_order`.
        let stored = self.core.in_order(async move { core.set_tool_group(group, on).await });
        cx.spawn(async move |this, cx| {
            let result = stored.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    // What is stored is what counts: show it again.
                    this.groups.set(group, !on);
                    let said = this.catalog.t("AgentToolsSettings.saveFailed");
                    this.failure = Some(format!("{said}: {error}").into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for ToolsSettingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |key: &str| -> SharedString { self.catalog.t(key).into() };
        let muted = cx.theme().muted_foreground;
        let rows = Group::ALL.map(|group| {
            let on = self.groups.is_on(group);
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    div().id(SharedString::from(format!("tools-{}", group.key()))).test_support().flex_none().child(
                        Button::new(SharedString::from(format!("tools-button-{}", group.key())))
                            .xsmall()
                            .when(on, |button| button.outline())
                            .when(!on, |button| button.ghost())
                            .label(if on { t("AcpAgentSettings.status.enabled") } else { t("AcpAgentSettings.status.disabled") })
                            .on_click(cx.listener(move |this, _, _, cx| this.set_group(group, !on, cx))),
                    ),
                )
                .child(
                    div()
                        .flex_none()
                        .w_32()
                        .text_sm()
                        .when(!on, |name| name.text_color(muted))
                        .child(t(&format!("AgentTools.{}.label", group.key()))),
                )
                .child(div().flex_1().min_w_0().truncate().text_xs().text_color(muted).child(t(&format!("AgentTools.{}.short", group.key()))))
        });
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t("AgentToolsSettings.title")))
                    // A session that is open keeps what it was launched with.
                    .child(div().text_xs().text_color(muted).child(t("AcpAgentSettings.toasts.configSavedHint"))),
            )
            .when(self.loaded, |section| section.children(rows))
            .children(self.failure.clone().map(|why| div().text_xs().text_color(cx.theme().danger).child(why)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Group, ToolGroups};

    #[test]
    fn a_group_is_found_by_its_name_and_switched_on_its_own() {
        assert_eq!(Group::parse("feedback"), Some(Group::Feedback));
        assert_eq!(Group::parse("delegation"), Some(Group::Delegation));
        assert_eq!(Group::parse("browser"), None, "not one this shell serves");
        let mut groups = ToolGroups { ask: true, sessions: true, ..Default::default() };
        groups.set(Group::Feedback, true);
        groups.set(Group::Ask, false);
        assert_eq!(Group::ALL.map(|group| groups.is_on(group)), [false, true, false, true, false, false]);
        // The two that let an agent make things that outlast the conversation.
        assert_eq!(Group::parse("automations"), Some(Group::Automations));
        groups.set(Group::Taskboard, true);
        assert!(groups.taskboard && !groups.automations);
    }
}
