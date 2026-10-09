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
/// The key context of the files panel's editor.
pub const FILE_EDITOR: &str = "CodegFileEditor";

/// The chords a shell or a program in it uses, which the window gives up
/// while a terminal has the keyboard.
const LEFT_TO_THE_SHELL: [&str; 9] = ["ctrl-k", "ctrl-b", "ctrl-e", "ctrl-t", "ctrl-o", "ctrl-w", "ctrl-p", "alt-up", "alt-down"];

/// What the chords do, for the settings page to list: where each is named
/// in the catalog, and the chords that do it.
pub const SHOWN: &[(&str, &[&str])] = &[
    ("Folder.search.dialogTitle", &["ctrl-p", "ctrl-shift-p"]),
    ("ShortcutSettings.actions.toggle_search.title", &["ctrl-k"]),
    ("ShortcutSettings.actions.new_conversation.title", &["ctrl-t"]),
    ("ShortcutSettings.actions.open_folder.title", &["ctrl-o"]),
    ("ShortcutSettings.actions.open_settings.title", &["ctrl-,"]),
    ("ShortcutSettings.actions.toggle_sidebar.title", &["ctrl-b"]),
    ("ShortcutSettings.actions.toggle_aux_panel.title", &["ctrl-e"]),
    ("ShortcutSettings.actions.toggle_terminal.title", &["ctrl-j", "ctrl-`"]),
    ("ShortcutSettings.actions.new_terminal_tab.title", &["ctrl-shift-t"]),
    ("ShortcutSettings.actions.close_current_terminal_tab.title", &["ctrl-shift-w"]),
    ("ShortcutSettings.actions.close_current_tab.title", &["ctrl-w"]),
    ("ShortcutSettings.actions.reopen_last_closed_tab.title", &["ctrl-shift-t"]),
    ("ShortcutSettings.actions.next_tab.title", &["ctrl-tab"]),
    ("ShortcutSettings.actions.prev_tab.title", &["ctrl-shift-tab"]),
    ("ShortcutSettings.actions.switch_tab_1.title", &["ctrl-1"]),
    ("Folder.chat.messageNav.title", &["alt-up", "alt-down"]),
    ("Folder.fileWorkspacePanel.imageZoomIn", &["ctrl-="]),
    ("Folder.fileWorkspacePanel.imageZoomOut", &["ctrl--"]),
    ("Folder.fileWorkspacePanel.imageZoomReset", &["ctrl-0"]),
    ("Folder.conversationCard.save", &["ctrl-s"]),
    ("Folder.chat.messageInput.copy", &["ctrl-shift-c"]),
    ("Folder.chat.messageInput.pasteAsPlainText", &["ctrl-shift-v"]),
];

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

struct Bound;
impl Global for Bound {}

/// Bind the keys, once however often it is asked.
pub fn bind(cx: &mut App) {
    if cx.has_global::<Bound>() {
        return;
    }
    cx.set_global(Bound);
    let window: Option<&str> = None;
    let mut bindings = vec![
        KeyBinding::new("ctrl-k", FocusSearch, window),
        KeyBinding::new("ctrl-b", ToggleSidebar, window),
        KeyBinding::new("ctrl-j", ToggleTerminal, window),
        KeyBinding::new("ctrl-`", ToggleTerminal, window),
        KeyBinding::new("ctrl-e", ToggleSidePanel, window),
        KeyBinding::new("ctrl-t", NewConversation, window),
        KeyBinding::new("ctrl-o", OpenFolder, window),
        KeyBinding::new("ctrl-,", OpenSettings, window),
        KeyBinding::new("ctrl-w", CloseTab, window),
        KeyBinding::new("ctrl-tab", NextTab, window),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, window),
        KeyBinding::new("ctrl-1", SwitchTab1, window),
        KeyBinding::new("ctrl-2", SwitchTab2, window),
        KeyBinding::new("ctrl-3", SwitchTab3, window),
        KeyBinding::new("ctrl-4", SwitchTab4, window),
        KeyBinding::new("ctrl-5", SwitchTab5, window),
        KeyBinding::new("ctrl-6", SwitchTab6, window),
        KeyBinding::new("ctrl-7", SwitchTab7, window),
        KeyBinding::new("ctrl-8", SwitchTab8, window),
        KeyBinding::new("ctrl-9", SwitchTab9, window),
        KeyBinding::new("ctrl-=", ZoomIn, window),
        KeyBinding::new("ctrl-+", ZoomIn, window),
        KeyBinding::new("ctrl--", ZoomOut, window),
        KeyBinding::new("ctrl-0", ZoomReset, window),
        KeyBinding::new("ctrl-shift-t", ReopenTab, window),
        KeyBinding::new("ctrl-s", SaveFile, Some(FILE_EDITOR)),
        KeyBinding::new("ctrl-p", OpenPalette, window),
        KeyBinding::new("ctrl-shift-p", OpenPalette, window),
        KeyBinding::new("alt-up", PreviousPrompt, window),
        KeyBinding::new("alt-down", NextPrompt, window),
        // In a terminal, with Shift as terminal programs have it.
        KeyBinding::new("ctrl-shift-t", NewTerminal, Some(TERMINAL)),
        KeyBinding::new("ctrl-shift-w", CloseTerminal, Some(TERMINAL)),
    ];
    bindings.extend(LEFT_TO_THE_SHELL.map(|chord| KeyBinding::new(chord, NoAction, Some(TERMINAL))));
    cx.bind_keys(bindings);
}

#[cfg(test)]
mod tests {
    use super::{written, SHOWN};

    #[test]
    fn chords_are_written_for_a_reader() {
        let said = ["ctrl-k", "ctrl-shift-t", "ctrl-`", "ctrl--", "ctrl-=", "alt-up", "ctrl-shift-tab", "ctrl-,"].map(written);
        assert_eq!(said, ["Ctrl+K", "Ctrl+Shift+T", "Ctrl+`", "Ctrl+-", "Ctrl+=", "Alt+↑", "Ctrl+Shift+Tab", "Ctrl+,"]);
    }

    #[test]
    fn what_the_settings_page_lists_has_a_name_and_keys_that_exist() {
        let catalog = crate::i18n::Catalog::load(crate::i18n::Locale::ZhCn);
        for (name, chords) in SHOWN {
            assert!(catalog.has(name), "no words for {name}");
            for chord in *chords {
                assert!(gpui_kit::Keystroke::parse(chord).is_ok(), "{chord} is not a chord");
            }
        }
    }
}
