//! The open conversations, in order, and which one is in front.
//!
//! This is the bookkeeping only (what opens where, what closing brings
//! forward, how the set is stored), kept apart from the window so that it
//! can be tested without one. `V` is whatever the window holds for a tab's
//! content; a tab can exist without it, since a tab restored from the last
//! run is only given content when it is first looked at.

use codeg_lib::models::folder::OpenedTab;
use codeg_lib::models::AgentType;

/// What a tab is for.
#[derive(Clone, Debug, PartialEq)]
pub struct TabSpec {
    pub folder_id: i32,
    /// `None` for a conversation that has not had its first prompt.
    pub conversation_id: Option<i32>,
    pub agent: AgentType,
    /// Kept for the Tauri build, which shares the stored set: this build
    /// has no pinning of its own yet.
    pub pinned: bool,
}

pub struct Tab<V> {
    pub spec: TabSpec,
    pub content: Option<V>,
}

pub struct TabSet<V> {
    tabs: Vec<Tab<V>>,
    active: Option<usize>,
}

impl<V> Default for TabSet<V> {
    fn default() -> Self {
        Self { tabs: Vec::new(), active: None }
    }
}

impl<V> TabSet<V> {
    pub fn tabs(&self) -> &[Tab<V>] {
        &self.tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn active_tab(&self) -> Option<&Tab<V>> {
        self.tabs.get(self.active?)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut Tab<V>> {
        self.tabs.get_mut(index)
    }

    /// The tab showing conversation `id`, if one is open.
    pub fn of_conversation(&self, id: i32) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.spec.conversation_id == Some(id))
    }

    /// The tab whose content is `content`.
    pub fn of_content(&self, content: &V) -> Option<usize>
    where
        V: PartialEq,
    {
        self.tabs.iter().position(|tab| tab.content.as_ref() == Some(content))
    }

    /// Bring `spec` to the front: the tab that already shows its
    /// conversation, or a new one right after the tab in front. A
    /// conversation that does not exist yet always gets a tab of its own.
    pub fn open(&mut self, spec: TabSpec) -> usize {
        let existing = spec.conversation_id.and_then(|id| self.of_conversation(id));
        let index = existing.unwrap_or_else(|| {
            let at = self.active.map_or(self.tabs.len(), |active| active + 1);
            self.tabs.insert(at, Tab { spec, content: None });
            at
        });
        self.active = Some(index);
        index
    }

    pub fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = Some(index);
        }
    }

    /// Close a tab, handing back its content for the caller to let go of.
    /// Closing the tab in front brings forward the one that takes its
    /// place, or the last one when it was the last.
    pub fn close(&mut self, index: usize) -> Option<V> {
        if index >= self.tabs.len() {
            return None;
        }
        let closed = self.tabs.remove(index);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(active) if active > index => Some(active - 1),
            Some(active) if active == index => Some(index.min(self.tabs.len() - 1)),
            other => other,
        };
        closed.content
    }

    /// A new conversation in tab `index` got its row.
    pub fn link(&mut self, index: usize, conversation_id: i32) {
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.spec.conversation_id = Some(conversation_id);
        }
    }

    /// Close the tabs of conversations that are no longer among `existing`
    /// (deleted, here or by another client), returning their content.
    pub fn retain_conversations(&mut self, existing: impl Fn(i32) -> bool) -> Vec<V> {
        let mut dropped = Vec::new();
        let mut index = 0;
        while index < self.tabs.len() {
            match self.tabs[index].spec.conversation_id {
                Some(id) if !existing(id) => dropped.extend(self.close(index)),
                _ => index += 1,
            }
        }
        dropped
    }

    /// The set as the core stores it.
    pub fn to_opened(&self) -> Vec<OpenedTab> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(position, tab)| OpenedTab {
                // Assigned by the database; the stored set is replaced whole.
                id: 0,
                folder_id: tab.spec.folder_id,
                conversation_id: tab.spec.conversation_id,
                agent_type: tab.spec.agent,
                position: position as i32,
                is_active: self.active == Some(position),
                is_pinned: tab.spec.pinned,
            })
            .collect()
    }

    /// The set as it was stored, without content.
    pub fn from_opened(mut stored: Vec<OpenedTab>) -> Self {
        stored.sort_by_key(|tab| tab.position);
        let active = stored.iter().position(|tab| tab.is_active);
        let tabs: Vec<Tab<V>> = stored
            .into_iter()
            .map(|tab| Tab {
                spec: TabSpec {
                    folder_id: tab.folder_id,
                    conversation_id: tab.conversation_id,
                    agent: tab.agent_type,
                    pinned: tab.is_pinned,
                },
                content: None,
            })
            .collect();
        // Something is in front whenever there is anything at all.
        let active = active.or(if tabs.is_empty() { None } else { Some(0) });
        Self { tabs, active }
    }
}

#[cfg(test)]
mod tests {
    use super::{TabSet, TabSpec};
    use codeg_lib::models::AgentType;

    fn spec(conversation: Option<i32>) -> TabSpec {
        TabSpec { folder_id: 1, conversation_id: conversation, agent: AgentType::ClaudeCode, pinned: false }
    }

    fn shown(set: &TabSet<&'static str>) -> (Vec<Option<i32>>, Option<usize>) {
        (set.tabs().iter().map(|tab| tab.spec.conversation_id).collect(), set.active())
    }

    #[test]
    fn a_conversation_has_one_tab_and_new_tabs_open_beside_the_one_in_front() {
        let mut set = TabSet::<&'static str>::default();
        assert_eq!(set.open(spec(Some(10))), 0);
        assert_eq!(set.open(spec(Some(20))), 1);
        assert_eq!(set.open(spec(Some(30))), 2);
        // Opening one that is open brings its tab forward instead.
        assert_eq!(set.open(spec(Some(10))), 0);
        assert_eq!(shown(&set), (vec![Some(10), Some(20), Some(30)], Some(0)));
        // A new tab goes right after the one in front, not at the end.
        assert_eq!(set.open(spec(Some(40))), 1);
        assert_eq!(shown(&set), (vec![Some(10), Some(40), Some(20), Some(30)], Some(1)));
        // Conversations that do not exist yet each get their own tab.
        set.open(spec(None));
        set.open(spec(None));
        assert_eq!(set.len(), 6);
        // Once it has its row, opening that conversation finds the tab.
        set.link(3, 50);
        assert_eq!(set.open(spec(Some(50))), 3);
        assert_eq!(set.len(), 6);
    }

    #[test]
    fn closing_brings_forward_the_tab_that_takes_the_place() {
        let mut set = TabSet::<&'static str>::default();
        for id in [10, 20, 30] {
            let at = set.open(spec(Some(id)));
            set.get_mut(at).unwrap().content = Some("view");
        }
        set.activate(1);
        // The one in front: its right-hand neighbour moves into its place.
        assert_eq!(set.close(1), Some("view"));
        assert_eq!(shown(&set), (vec![Some(10), Some(30)], Some(1)));
        // One before the front: the front stays the same tab.
        set.close(0);
        assert_eq!(shown(&set), (vec![Some(30)], Some(0)));
        // The last one: nothing is in front.
        set.close(0);
        assert_eq!(shown(&set), (vec![], None));
        assert_eq!(set.close(0), None);
    }

    #[test]
    fn the_set_is_stored_and_restored_in_order_with_its_front_tab() {
        let mut set = TabSet::<&'static str>::default();
        set.open(spec(Some(10)));
        set.open(spec(None));
        set.open(TabSpec { pinned: true, ..spec(Some(30)) });
        set.activate(1);
        let mut stored = set.to_opened();
        assert_eq!(
            stored.iter().map(|tab| (tab.conversation_id, tab.position, tab.is_active, tab.is_pinned)).collect::<Vec<_>>(),
            [(Some(10), 0, false, false), (None, 1, true, false), (Some(30), 2, false, true)]
        );
        // The database hands them back in whatever order it likes.
        stored.reverse();
        let restored = TabSet::<&'static str>::from_opened(stored);
        assert_eq!(shown(&restored), (vec![Some(10), None, Some(30)], Some(1)));
        assert!(restored.tabs()[2].spec.pinned);
        assert!(restored.tabs().iter().all(|tab| tab.content.is_none()), "content is made when a tab is first shown");
    }

    #[test]
    fn tabs_of_conversations_that_are_gone_are_closed() {
        let mut set = TabSet::<&'static str>::default();
        for id in [10, 20, 30] {
            let at = set.open(spec(Some(id)));
            set.get_mut(at).unwrap().content = Some("view");
        }
        set.open(spec(None));
        set.activate(2);
        let dropped = set.retain_conversations(|id| id != 30 && id != 10);
        assert_eq!(dropped.len(), 2);
        // The new conversation has no row to lose; the front moved to what took 30's place.
        assert_eq!(shown(&set), (vec![Some(20), None], Some(1)));
    }
}
