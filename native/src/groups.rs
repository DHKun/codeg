//! How the sidebar's folders are arranged: their order, the groups they
//! are gathered into, and the colours they and the groups are given.
//!
//! The order is the user's, and is the core's to keep: every folder and
//! every group has a place in a sequence (`sort_order`), groups and the
//! folders outside any group sharing one sequence at the top, and each
//! group's folders having one of their own inside it. A folder that is
//! another's worktree has no place of its own: it stands under the
//! repository it was made from. This is the web UI's arrangement
//! (`sidebar-conversation-grouping.ts`), so the two builds show the same
//! list in the same order.
//!
//! Changing the order writes the whole of it back (the core's
//! `apply_sidebar_layout`): the places are counted off from the sequence it
//! is given, so only the order has to be right.

use codeg_lib::models::folder::{FolderDetail, FolderGroupDetail, SidebarEntryKind, SidebarLayoutEntry};

/// The colours a folder or a group can be given, by the names the core
/// stores, with what a name is drawn in on a light ground and on a dark
/// one: a shade that reads as text on each.
pub const COLOURS: [(&str, u32, u32); 12] = [
    ("neutral", 0x525252, 0xa3a3a3),
    ("zinc", 0x52525b, 0xa1a1aa),
    ("slate", 0x475569, 0x94a3b8),
    ("stone", 0x57534e, 0xa8a29e),
    ("gray", 0x4b5563, 0x9ca3af),
    ("red", 0xdc2626, 0xf87171),
    ("rose", 0xe11d48, 0xfb7185),
    ("orange", 0xea580c, 0xfb923c),
    ("green", 0x16a34a, 0x4ade80),
    ("blue", 0x2563eb, 0x60a5fa),
    ("yellow", 0xca8a04, 0xfacc15),
    ("violet", 0x7c3aed, 0xa78bfa),
];

/// What is stored for "no colour of its own".
pub const INHERIT: &str = "inherit";

/// What a stored colour is drawn in, on a dark ground or a light one:
/// `None` for none of its own, and for anything that is not one of the
/// names (an older build stored others).
pub fn colour_of(stored: &str, dark: bool) -> Option<u32> {
    COLOURS.iter().find(|(name, _, _)| *name == stored).map(|(_, on_light, on_dark)| if dark { *on_dark } else { *on_light })
}

/// One place at the top of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Top {
    /// A folder outside any group, by its index among the folders.
    Folder(usize),
    /// A group, by its index among the groups, with its folders in their order.
    Group { group: usize, members: Vec<usize> },
}

/// The list's arrangement: the folders `listed` says are on it, in the
/// user's order, the ones in a group under that group.
///
/// A folder whose group is not among `groups` (removed a moment ago) stands
/// at the top rather than vanishing. A worktree's folder is left out here:
/// [`under`] gives the ones that stand under a repository.
pub fn arrange(folders: &[FolderDetail], groups: &[FolderGroupDetail], listed: impl Fn(&FolderDetail) -> bool) -> Vec<Top> {
    let place = |index: &usize| (folders[*index].sort_order, folders[*index].id);
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    let mut top: Vec<(i32, u8, i32, Top)> = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        if !listed(folder) || folder.parent_id.is_some() {
            continue;
        }
        match folder.group_id.and_then(|id| groups.iter().position(|group| group.id == id)) {
            Some(group) => members[group].push(index),
            // After a group in the same place, so that the order is the same every time.
            None => top.push((folder.sort_order, 1, folder.id, Top::Folder(index))),
        }
    }
    for (group, mut members) in members.into_iter().enumerate() {
        members.sort_by_key(place);
        top.push((groups[group].sort_order, 0, groups[group].id, Top::Group { group, members }));
    }
    top.sort_by_key(|(order, kind, id, _)| (*order, *kind, *id));
    top.into_iter().map(|(_, _, _, entry)| entry).collect()
}

/// The folders that stand under `parent`: the worktrees made from it that
/// `listed` says are on the list, in their order.
pub fn under(folders: &[FolderDetail], parent: i32, listed: impl Fn(&FolderDetail) -> bool) -> Vec<usize> {
    let mut children: Vec<usize> = (0..folders.len()).filter(|index| folders[*index].parent_id == Some(parent) && listed(&folders[*index])).collect();
    children.sort_by_key(|index| (folders[*index].sort_order, folders[*index].id));
    children
}

/// The arrangement as the core takes it to write down: the top in order,
/// and each group's folders in theirs.
pub fn entries(top: &[Top], folders: &[FolderDetail], groups: &[FolderGroupDetail]) -> Vec<SidebarLayoutEntry> {
    let mut out = Vec::new();
    for entry in top {
        match entry {
            Top::Folder(index) => out.push(SidebarLayoutEntry { kind: SidebarEntryKind::Folder, id: folders[*index].id, group_id: None }),
            Top::Group { group, members } => {
                let id = groups[*group].id;
                out.push(SidebarLayoutEntry { kind: SidebarEntryKind::Group, id, group_id: None });
                out.extend(members.iter().map(|index| SidebarLayoutEntry { kind: SidebarEntryKind::Folder, id: folders[*index].id, group_id: Some(id) }));
            }
        }
    }
    out
}

/// What is moved a place up or down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    Folder(i32),
    Group(i32),
}

/// The arrangement with one thing a place earlier or later among what it
/// stands with: a group or an ungrouped folder at the top, a grouped folder
/// inside its group. `None` when it is already at that end, or not there.
pub fn moved(top: &[Top], folders: &[FolderDetail], groups: &[FolderGroupDetail], what: Moved, earlier: bool) -> Option<Vec<Top>> {
    let swap = |at: usize, len: usize| match earlier {
        true => at.checked_sub(1),
        false => Some(at + 1).filter(|next| *next < len),
    };
    let mut top = top.to_vec();
    let at_top = top.iter().position(|entry| match (entry, what) {
        (Top::Folder(index), Moved::Folder(id)) => folders[*index].id == id,
        (Top::Group { group, .. }, Moved::Group(id)) => groups[*group].id == id,
        _ => false,
    });
    if let Some(at) = at_top {
        let with = swap(at, top.len())?;
        top.swap(at, with);
        return Some(top);
    }
    let Moved::Folder(id) = what else { return None };
    for entry in top.iter_mut() {
        let Top::Group { members, .. } = entry else { continue };
        if let Some(at) = members.iter().position(|index| folders[*index].id == id) {
            let with = swap(at, members.len())?;
            members.swap(at, with);
            return Some(top);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{arrange, colour_of, entries, moved, under, Moved, Top};
    use codeg_lib::models::folder::{FolderDetail, FolderGroupDetail, SidebarEntryKind};

    fn folder(id: i32, order: i32, group: Option<i32>, parent: Option<i32>) -> FolderDetail {
        FolderDetail {
            id,
            name: format!("f{id}"),
            path: format!("/w/f{id}"),
            git_branch: None,
            default_agent_type: None,
            last_opened_at: chrono::Utc::now(),
            sort_order: order,
            color: "inherit".into(),
            parent_id: parent,
            kind: codeg_lib::db::entities::folder::FolderKind::Regular,
            alias: None,
            group_id: group,
        }
    }

    fn group(id: i32, order: i32) -> FolderGroupDetail {
        FolderGroupDetail { id, name: format!("g{id}"), color: "inherit".into(), sort_order: order }
    }

    /// The ids of an arrangement, groups as `(id, [members])`.
    fn ids(top: &[Top], folders: &[FolderDetail], groups: &[FolderGroupDetail]) -> Vec<(i32, Option<Vec<i32>>)> {
        top.iter()
            .map(|entry| match entry {
                Top::Folder(index) => (folders[*index].id, None),
                Top::Group { group, members } => (groups[*group].id, Some(members.iter().map(|index| folders[*index].id).collect())),
            })
            .collect()
    }

    #[test]
    fn groups_and_folders_share_the_top_and_a_groups_folders_have_their_own_order() {
        let folders = [folder(1, 3, None, None), folder(2, 1, None, None), folder(3, 2, Some(10), None), folder(4, 1, Some(10), None), folder(5, 9, Some(99), None)];
        let groups = [group(10, 2), group(11, 4)];
        let top = arrange(&folders, &groups, |_| true);
        // By place: folder 2 (1), group 10 (2) with its own two, folder 1 (3),
        // the empty group 11 (4), and the folder whose group is gone (9) at the top.
        assert_eq!(ids(&top, &folders, &groups), [(2, None), (10, Some(vec![4, 3])), (1, None), (11, Some(vec![])), (5, None)]);

        // What the core is given to write: the top in order, each group's own after it.
        let written: Vec<_> = entries(&top, &folders, &groups).into_iter().map(|entry| (entry.kind == SidebarEntryKind::Group, entry.id, entry.group_id)).collect();
        assert_eq!(written, [(false, 2, None), (true, 10, None), (false, 4, Some(10)), (false, 3, Some(10)), (false, 1, None), (true, 11, None), (false, 5, None)]);
    }

    #[test]
    fn a_tie_is_always_broken_the_same_way_and_what_is_off_the_list_has_no_place() {
        let folders = [folder(7, 1, None, None), folder(3, 1, None, None), folder(4, 0, None, None)];
        let groups = [group(2, 1)];
        // The same place: the group first, then the folders by their ids.
        assert_eq!(ids(&arrange(&folders, &groups, |_| true), &folders, &groups), [(4, None), (2, Some(vec![])), (3, None), (7, None)]);
        // Taken off the list: not arranged at all.
        assert_eq!(ids(&arrange(&folders, &groups, |folder| folder.id != 3), &folders, &groups), [(4, None), (2, Some(vec![])), (7, None)]);
    }

    #[test]
    fn a_worktree_stands_under_its_repository() {
        let folders = [folder(1, 1, None, None), folder(2, 5, None, Some(1)), folder(3, 4, None, Some(1)), folder(4, 2, None, None)];
        let top = arrange(&folders, &[], |_| true);
        assert_eq!(ids(&top, &folders, &[]), [(1, None), (4, None)], "the worktrees take no place of their own");
        assert_eq!(under(&folders, 1, |_| true).iter().map(|index| folders[*index].id).collect::<Vec<_>>(), [3, 2]);
        assert!(under(&folders, 4, |_| true).is_empty());
        assert_eq!(under(&folders, 1, |folder| folder.id != 3).len(), 1);
    }

    #[test]
    fn moving_goes_one_place_among_what_a_thing_stands_with() {
        let folders = [folder(1, 1, None, None), folder(2, 1, Some(10), None), folder(3, 2, Some(10), None), folder(4, 3, None, None)];
        let groups = [group(10, 2)];
        let top = arrange(&folders, &groups, |_| true);
        assert_eq!(ids(&top, &folders, &groups), [(1, None), (10, Some(vec![2, 3])), (4, None)]);
        let after = |what, earlier| moved(&top, &folders, &groups, what, earlier).map(|top| ids(&top, &folders, &groups));

        // At the top: a folder past a group, a group past a folder.
        assert_eq!(after(Moved::Folder(1), false), Some(vec![(10, Some(vec![2, 3])), (1, None), (4, None)]));
        assert_eq!(after(Moved::Group(10), false), Some(vec![(1, None), (4, None), (10, Some(vec![2, 3]))]));
        // Inside a group: among its own only.
        assert_eq!(after(Moved::Folder(3), true), Some(vec![(1, None), (10, Some(vec![3, 2])), (4, None)]));
        // At an end already, or not there: nothing to do.
        assert_eq!(after(Moved::Folder(1), true), None);
        assert_eq!(after(Moved::Folder(4), false), None);
        assert_eq!(after(Moved::Folder(3), false), None);
        assert_eq!(after(Moved::Folder(2), true), None);
        assert_eq!(after(Moved::Folder(99), true), None);
        assert_eq!(after(Moved::Group(99), false), None);
    }

    #[test]
    fn only_the_named_colours_are_drawn() {
        assert_eq!((colour_of("red", false), colour_of("red", true)), (Some(0xdc2626), Some(0xf87171)));
        assert_eq!(colour_of("violet", false), Some(0x7c3aed));
        for none in ["inherit", "", "#ef4444", "foreground"] {
            assert_eq!(colour_of(none, false), None, "{none}");
        }
    }
}
