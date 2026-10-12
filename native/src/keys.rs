//! The keys that do things anywhere in the window.
//!
//! The chords are the Tauri build's defaults (its `mod` is Ctrl here).
//! They are bound everywhere, and handled by the application rather than
//! by an element: what has the keyboard may be a view that has since gone
//! out of sight (the conversation behind the settings page), and an
//! element only hears keys on their way up from where the keyboard is. A
//! control that binds the same chord itself keeps it, since the toolkit
//! asks the innermost one first.
//!
//! Most of the chords can be changed on the settings page ([`SHORTCUTS`]).
//! A change is kept as "this action, these chords" beside the defaults,
//! and the bindings are laid down again from the top each time: every
//! chord this module has ever bound is first bound to nothing, and then
//! each action is bound to the chords it has now. (The toolkit has no way
//! of taking one binding back, and its own bindings must stay.)
//!
//! A terminal needs more than that: nearly every Ctrl-letter means
//! something to a shell or to what runs in it, and the terminal takes them
//! as keys, which come after actions. So the chords a shell uses are
//! unbound while a terminal has the keyboard, and reach it as keys again.

use gpui_kit::{actions, App, Global, KeyBinding, NoAction};

actions!(
    codeg,
    [
        FocusSearch,
        ToggleSidebar,
        ToggleTerminal,
        NewTerminal,
        CloseTerminal,
        ToggleSidePanel,
        NewConversation,
        OpenFolder,
        OpenSettings,
        CloseTab,
        NextTab,
        PreviousTab,
        SwitchTab1,
        SwitchTab2,
        SwitchTab3,
        SwitchTab4,
        SwitchTab5,
        SwitchTab6,
        SwitchTab7,
        SwitchTab8,
        SwitchTab9,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        PreviousPrompt,
        NextPrompt,
        ReopenTab,
        OpenPalette,
        SaveFile,
    ]
);

/// The context of a terminal.
pub const TERMINAL: &str = "CodegTerminal";
/// The key context of the box a new chord is pressed into: there the
/// chords that do things do nothing, so that they arrive as keys.
pub const RECORDING: &str = "CodegShortcutRecording";
/// The key context of the files panel's editor.
pub const FILE_EDITOR: &str = "CodegFileEditor";

/// The chords a shell or a program in it uses, which the window gives up
/// while a terminal has the keyboard.
const LEFT_TO_THE_SHELL: [&str; 9] = ["ctrl-k", "ctrl-b", "ctrl-e", "ctrl-t", "ctrl-o", "ctrl-w", "ctrl-p", "alt-up", "alt-down"];

/// Something the keys do whose chords can be changed.
pub struct Shortcut {
    /// What it is filed under when its chords are stored: the web UI's
    /// name for the same action, where it has one.
    pub id: &'static str,
    /// Where it is named in the catalog.
    pub name: &'static str,
    /// The chords it has until the user gives it another.
    pub defaults: &'static [&'static str],
    /// Where the chords count: everywhere, or only in a terminal.
    pub context: Option<&'static str>,
}

/// The actions whose chords can be changed, in the order the settings page lists them.
pub const SHORTCUTS: &[Shortcut] = &[
    Shortcut { id: "open_palette", name: "Folder.search.dialogTitle", defaults: &["ctrl-p", "ctrl-shift-p"], context: None },
    Shortcut { id: "toggle_search", name: "ShortcutSettings.actions.toggle_search.title", defaults: &["ctrl-k"], context: None },
    Shortcut { id: "new_conversation", name: "ShortcutSettings.actions.new_conversation.title", defaults: &["ctrl-t"], context: None },
    Shortcut { id: "open_folder", name: "ShortcutSettings.actions.open_folder.title", defaults: &["ctrl-o"], context: None },
    Shortcut { id: "open_settings", name: "ShortcutSettings.actions.open_settings.title", defaults: &["ctrl-,"], context: None },
    Shortcut { id: "toggle_sidebar", name: "ShortcutSettings.actions.toggle_sidebar.title", defaults: &["ctrl-b"], context: None },
    Shortcut { id: "toggle_aux_panel", name: "ShortcutSettings.actions.toggle_aux_panel.title", defaults: &["ctrl-e"], context: None },
    Shortcut { id: "toggle_terminal", name: "ShortcutSettings.actions.toggle_terminal.title", defaults: &["ctrl-j", "ctrl-`"], context: None },
    Shortcut { id: "new_terminal_tab", name: "ShortcutSettings.actions.new_terminal_tab.title", defaults: &["ctrl-shift-t"], context: Some(TERMINAL) },
    Shortcut { id: "close_current_terminal_tab", name: "ShortcutSettings.actions.close_current_terminal_tab.title", defaults: &["ctrl-shift-w"], context: Some(TERMINAL) },
    Shortcut { id: "close_current_tab", name: "ShortcutSettings.actions.close_current_tab.title", defaults: &["ctrl-w"], context: None },
    Shortcut { id: "reopen_last_closed_tab", name: "ShortcutSettings.actions.reopen_last_closed_tab.title", defaults: &["ctrl-shift-t"], context: None },
    Shortcut { id: "next_tab", name: "ShortcutSettings.actions.next_tab.title", defaults: &["ctrl-tab"], context: None },
    Shortcut { id: "prev_tab", name: "ShortcutSettings.actions.prev_tab.title", defaults: &["ctrl-shift-tab"], context: None },
    Shortcut { id: "zoom_in", name: "Folder.fileWorkspacePanel.imageZoomIn", defaults: &["ctrl-=", "ctrl-+"], context: None },
    Shortcut { id: "zoom_out", name: "Folder.fileWorkspacePanel.imageZoomOut", defaults: &["ctrl--"], context: None },
    Shortcut { id: "zoom_reset", name: "Folder.fileWorkspacePanel.imageZoomReset", defaults: &["ctrl-0"], context: None },
];

/// What else the keys do, with chords that are not for changing: listed
/// on the settings page under the others, and not to be given away.
pub const FIXED: &[(&str, &[&str])] = &[
    ("ShortcutSettings.actions.switch_tab_1.title", &["ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9"]),
    ("Folder.chat.messageNav.title", &["alt-up", "alt-down"]),
    ("Folder.conversationCard.save", &["ctrl-s"]),
    ("Folder.chat.messageInput.copy", &["ctrl-shift-c"]),
    ("Folder.chat.messageInput.pasteAsPlainText", &["ctrl-shift-v"]),
];

/// The chords the user has given actions in place of their defaults, by
/// the action's id. An action that is not here has its defaults.
pub type Chosen = std::collections::BTreeMap<String, Vec<String>>;

/// The chords an action has now.
pub fn chords_of(shortcut: &Shortcut, chosen: &Chosen) -> Vec<String> {
    match chosen.get(shortcut.id) {
        Some(chords) => chords.clone(),
        None => shortcut.defaults.iter().map(|chord| chord.to_string()).collect(),
    }
}

/// A chord as it is stored and compared: the toolkit's own spelling of it
/// (`ctrl-shift-t`), whatever order its parts were written in. `None` for
/// what is not a chord.
pub fn spelled(chord: &str) -> Option<String> {
    gpui_kit::Keystroke::parse(chord.trim()).ok().map(|keystroke| keystroke.unparse())
}

/// Why a chord cannot be given to an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Not one to do things with: a bare letter would be typed, not obeyed.
    Unfit,
    /// It already does something else: this, by its name in the catalog.
    By(&'static str),
}

/// Whether `chord` can be given to the action `id`: it must be a chord
/// held with Ctrl or Alt (or a function key), and not do something else
/// already where both would count.
pub fn free_for(id: &str, chord: &str, chosen: &Chosen) -> Result<String, Taken> {
    let keystroke = gpui_kit::Keystroke::parse(chord.trim()).map_err(|_| Taken::Unfit)?;
    let function_key = keystroke.key.strip_prefix('f').is_some_and(|number| number.parse::<u8>().is_ok());
    if !(keystroke.modifiers.control || keystroke.modifiers.alt || function_key) {
        return Err(Taken::Unfit);
    }
    let chord = keystroke.unparse();
    let same = |other: &str| spelled(other).as_deref() == Some(chord.as_str());
    if let Some((name, _)) = FIXED.iter().find(|(_, chords)| chords.iter().any(|other| same(other))) {
        return Err(Taken::By(name));
    }
    let Some(asking) = SHORTCUTS.iter().find(|shortcut| shortcut.id == id) else { return Err(Taken::Unfit) };
    for other in SHORTCUTS.iter().filter(|other| other.id != id) {
        // One that counts only in a terminal and one that counts everywhere
        // may share a chord: in a terminal the terminal's wins, as the
        // defaults have it (Ctrl+Shift+T).
        let apart = asking.context != other.context;
        if !apart && chords_of(other, chosen).iter().any(|theirs| same(theirs)) {
            return Err(Taken::By(other.name));
        }
    }
    Ok(chord)
}

/// A chord as it is written for a reader: `Ctrl+Shift+T`.
pub fn written(chord: &str) -> String {
    // The key itself may be a dash: only the dashes between the parts are taken apart.
    let (modifiers, key) = match chord.strip_suffix("--") {
        Some(modifiers) => (modifiers, "-"),
        None => chord.rsplit_once('-').unwrap_or(("", chord)),
    };
    let named = |part: &str| match part {
        "ctrl" => "Ctrl".to_string(),
        "shift" => "Shift".to_string(),
        "alt" => "Alt".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "tab" => "Tab".to_string(),
        one if one.chars().count() == 1 => one.to_uppercase(),
        other => other.to_string(),
    };
    modifiers.split('-').filter(|part| !part.is_empty()).map(named).chain([named(key)]).collect::<Vec<_>>().join("+")
}

/// What this module has bound: the chords in force, and every chord it
/// has bound at any time, each with where it counts.
#[derive(Default)]
struct Bound {
    chosen: Chosen,
    ever: std::collections::BTreeSet<(String, Option<&'static str>)>,
}
impl Global for Bound {}

/// The chords the user has given actions, as they are bound now.
pub fn chosen(cx: &App) -> Chosen {
    cx.try_global::<Bound>().map(|bound| bound.chosen.clone()).unwrap_or_default()
}

/// The binding of one chord to the action `id`.
fn binding(id: &str, chord: &str, context: Option<&str>) -> Option<KeyBinding> {
    Some(match id {
        "open_palette" => KeyBinding::new(chord, OpenPalette, context),
        "toggle_search" => KeyBinding::new(chord, FocusSearch, context),
        "new_conversation" => KeyBinding::new(chord, NewConversation, context),
        "open_folder" => KeyBinding::new(chord, OpenFolder, context),
        "open_settings" => KeyBinding::new(chord, OpenSettings, context),
        "toggle_sidebar" => KeyBinding::new(chord, ToggleSidebar, context),
        "toggle_aux_panel" => KeyBinding::new(chord, ToggleSidePanel, context),
        "toggle_terminal" => KeyBinding::new(chord, ToggleTerminal, context),
        "new_terminal_tab" => KeyBinding::new(chord, NewTerminal, context),
        "close_current_terminal_tab" => KeyBinding::new(chord, CloseTerminal, context),
        "close_current_tab" => KeyBinding::new(chord, CloseTab, context),
        "reopen_last_closed_tab" => KeyBinding::new(chord, ReopenTab, context),
        "next_tab" => KeyBinding::new(chord, NextTab, context),
        "prev_tab" => KeyBinding::new(chord, PreviousTab, context),
        "zoom_in" => KeyBinding::new(chord, ZoomIn, context),
        "zoom_out" => KeyBinding::new(chord, ZoomOut, context),
        "zoom_reset" => KeyBinding::new(chord, ZoomReset, context),
        _ => return None,
    })
}

/// Give the actions the chords in `chosen` (their defaults where it names
/// none), in place of whatever they had.
///
/// The toolkit obeys the binding made last among those that count where
/// the keyboard is (one bound for everywhere counts as much as one bound
/// for the innermost place), so the order here is what decides:
///
/// 1. every chord this module ever bound is bound to nothing, which takes
///    the old ones away;
/// 2. the actions that count everywhere get the chords they have now;
/// 3. the chords a shell uses are bound to nothing in a terminal, over
///    those, so that they reach the shell as keys;
/// 4. the actions that count only in a terminal get theirs, over that;
/// 5. and where a new chord is being pressed, every chord that does
///    something is bound to nothing, so that it arrives as a key.
///
/// What is stored is taken as it comes: a chord that is no chord is passed over.
pub fn apply(chosen: Chosen, cx: &mut App) {
    if !cx.has_global::<Bound>() {
        cx.set_global(Bound::default());
    }
    let mut ever = cx.remove_global::<Bound>().ever;
    let mut bindings: Vec<KeyBinding> = ever.iter().map(|(chord, context)| KeyBinding::new(chord, NoAction, *context)).collect();
    let now: Vec<(&Shortcut, String)> =
        SHORTCUTS.iter().flat_map(|shortcut| chords_of(shortcut, &chosen).into_iter().filter_map(|chord| spelled(&chord)).map(move |chord| (shortcut, chord))).collect();
    let mut bind = |bindings: &mut Vec<KeyBinding>, in_terminal: bool| {
        for (shortcut, chord) in now.iter().filter(|(shortcut, _)| shortcut.context.is_some() == in_terminal) {
            if let Some(binding) = binding(shortcut.id, chord, shortcut.context) {
                bindings.push(binding);
                ever.insert((chord.clone(), shortcut.context));
            }
        }
    };
    bind(&mut bindings, false);
    bindings.extend(LEFT_TO_THE_SHELL.map(|chord| KeyBinding::new(chord, NoAction, Some(TERMINAL))));
    bind(&mut bindings, true);
    let fixed = FIXED.iter().flat_map(|(_, chords)| chords.iter().map(|chord| chord.to_string()));
    bindings.extend(now.iter().map(|(_, chord)| chord.clone()).chain(fixed).map(|chord| KeyBinding::new(&chord, NoAction, Some(RECORDING))));
    cx.bind_keys(bindings);
    cx.set_global(Bound { chosen, ever });
}

/// Bind the keys, once however often it is asked.
pub fn bind(cx: &mut App) {
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound::default());
    let window: Option<&str> = None;
    let bindings = vec![
        KeyBinding::new("ctrl-1", SwitchTab1, window),
        KeyBinding::new("ctrl-2", SwitchTab2, window),
        KeyBinding::new("ctrl-3", SwitchTab3, window),
        KeyBinding::new("ctrl-4", SwitchTab4, window),
        KeyBinding::new("ctrl-5", SwitchTab5, window),
        KeyBinding::new("ctrl-6", SwitchTab6, window),
        KeyBinding::new("ctrl-7", SwitchTab7, window),
        KeyBinding::new("ctrl-8", SwitchTab8, window),
        KeyBinding::new("ctrl-9", SwitchTab9, window),
        KeyBinding::new("ctrl-s", SaveFile, Some(FILE_EDITOR)),
        KeyBinding::new("alt-up", PreviousPrompt, window),
        KeyBinding::new("alt-down", NextPrompt, window),
    ];
    cx.bind_keys(bindings);
    // The chords that can be changed: their defaults, until what is stored
    // is read. (What a terminal keeps for the shell is bound there too.)
    apply(Chosen::new(), cx);
}

#[cfg(test)]
mod tests {
    use super::{chords_of, free_for, spelled, written, Chosen, Taken, FIXED, SHORTCUTS};

    #[test]
    fn chords_are_written_for_a_reader() {
        let said = ["ctrl-k", "ctrl-shift-t", "ctrl-`", "ctrl--", "ctrl-=", "alt-up", "ctrl-shift-tab", "ctrl-,"].map(written);
        assert_eq!(said, ["Ctrl+K", "Ctrl+Shift+T", "Ctrl+`", "Ctrl+-", "Ctrl+=", "Alt+↑", "Ctrl+Shift+Tab", "Ctrl+,"]);
    }

    #[test]
    fn what_the_settings_page_lists_has_a_name_and_keys_that_exist() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        let listed = SHORTCUTS.iter().map(|shortcut| (shortcut.name, shortcut.defaults)).chain(FIXED.iter().copied());
        for (name, chords) in listed {
            assert!(catalog.has(name), "no words for {name}");
            for chord in chords {
                assert!(gpui_kit::Keystroke::parse(chord).is_ok(), "{chord} is not a chord");
            }
        }
        // Every action that can be rebound can be bound at all, and is filed under a name of its own.
        let mut ids: Vec<&str> = SHORTCUTS.iter().map(|shortcut| shortcut.id).collect();
        assert!(ids.iter().all(|id| super::binding(id, "ctrl-f12", None).is_some()));
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), SHORTCUTS.len());
    }

    #[test]
    fn the_defaults_do_not_collide_with_each_other() {
        // As shipped, every action could be given the chords it has.
        for shortcut in SHORTCUTS {
            for chord in shortcut.defaults {
                assert_eq!(free_for(shortcut.id, chord, &Chosen::new()), Ok(spelled(chord).unwrap()), "{} {chord}", shortcut.id);
            }
        }
    }

    #[test]
    fn a_chord_is_refused_when_it_does_something_else_or_would_be_typed() {
        let mut chosen = Chosen::new();
        // Free: taken as the toolkit spells it, whatever order it was written in.
        assert_eq!(free_for("toggle_search", "shift-ctrl-g", &chosen), Ok("ctrl-shift-g".to_string()));
        assert_eq!(free_for("toggle_search", "f5", &chosen), Ok("f5".to_string()));
        // Its own chord is its own to keep.
        assert_eq!(free_for("toggle_search", "ctrl-k", &chosen), Ok("ctrl-k".to_string()));
        // Another action's, and one that is not for changing.
        assert_eq!(free_for("toggle_search", "ctrl-b", &chosen), Err(Taken::By("ShortcutSettings.actions.toggle_sidebar.title")));
        assert_eq!(free_for("toggle_search", "ctrl-3", &chosen), Err(Taken::By("ShortcutSettings.actions.switch_tab_1.title")));
        assert_eq!(free_for("toggle_search", "alt-up", &chosen), Err(Taken::By("Folder.chat.messageNav.title")));
        // Nothing to hold it by: it would be typed.
        for unfit in ["g", "shift-g", "enter", "", "not a chord"] {
            assert_eq!(free_for("toggle_search", unfit, &chosen), Err(Taken::Unfit), "{unfit}");
        }
        // Once the sidebar's has moved, its old chord is free and its new one is not.
        chosen.insert("toggle_sidebar".into(), vec!["ctrl-alt-b".into()]);
        assert_eq!(free_for("toggle_search", "ctrl-b", &chosen), Ok("ctrl-b".to_string()));
        assert_eq!(free_for("toggle_search", "ctrl-alt-b", &chosen), Err(Taken::By("ShortcutSettings.actions.toggle_sidebar.title")));
        assert_eq!(chords_of(&SHORTCUTS[5], &chosen), ["ctrl-alt-b"]);
        // In a terminal and everywhere are apart: the terminal's own may share a chord with the window's.
        assert_eq!(free_for("new_terminal_tab", "ctrl-shift-t", &Chosen::new()), Ok("ctrl-shift-t".to_string()));
        assert_eq!(free_for("close_current_terminal_tab", "ctrl-shift-t", &Chosen::new()), Err(Taken::By("ShortcutSettings.actions.new_terminal_tab.title")));
    }
}
