//! The window's keyboard shortcuts.
//!
//! One table holds the key strings the window binds, and the context menus draw
//! the same strings as labels: a shortcut shown in a menu is the shortcut the app
//! binds. Nothing here knows about actions — the workspace binds the keys, the
//! menus read them back through the command they run.
//!
//! A chord is written the way a person says it — `ctrl-shift-t` — but a platform
//! reports it in its own spelling. Linux folds the shift into the symbol:
//! `Ctrl+Shift+1` arrives as `!` with Ctrl, and `Ctrl+Shift+\` as `|` with Ctrl. So
//! a chord that names a digit or a symbol is bound in both spellings, and the
//! terminal reads the platform's spelling back as the chord that was pressed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{LazyLock, Mutex};

use gpui_kit::{Keystroke, SharedString};
use plugin::contribution::CommandId;

use crate::workspace::command_ids;

/// The names `select-tab` shortcuts are configured by, in tab-position order.
pub(crate) const SELECT_TAB_NAMES: [&str; 10] = [
    "select-tab-1",
    "select-tab-2",
    "select-tab-3",
    "select-tab-4",
    "select-tab-5",
    "select-tab-6",
    "select-tab-7",
    "select-tab-8",
    "select-tab-9",
    "select-tab-0",
];

/// New tab.
pub(crate) const NEW_TAB: &str = "ctrl-shift-t";
/// A new quickshell in the note.
pub(crate) const NEW_QUICKSHELL: &str = "ctrl-shift-n";
/// Close the active tab.
pub(crate) const CLOSE_TAB: &str = "ctrl-shift-w";
/// Reopen the most recently closed tab.
pub(crate) const REOPEN_TAB: &str = "ctrl-shift-z";
/// Show or hide the space's document.
pub(crate) const TOGGLE_DOCUMENT: &str = "ctrl-shift-d";
/// Open a file in a code tab.
pub(crate) const OPEN_FILE: &str = "ctrl-shift-f";
/// Split the pane to the right.
pub(crate) const SPLIT_RIGHT: &str = "ctrl-shift-\\";
/// Split the pane downwards.
pub(crate) const SPLIT_DOWN: &str = "ctrl-shift--";
/// Close the focused pane, leaving the rest of its tab.
pub(crate) const CLOSE_PANE: &str = "ctrl-shift-x";
/// Rename the active tab.
pub(crate) const RENAME_TAB: &str = "f2";
/// Rename the space.
pub(crate) const RENAME_SPACE: &str = "shift-f2";
/// Focus the pane to the left.
pub(crate) const FOCUS_LEFT: &str = "ctrl-shift-left";
/// Focus the pane to the right.
pub(crate) const FOCUS_RIGHT: &str = "ctrl-shift-right";
/// Focus the pane above.
pub(crate) const FOCUS_UP: &str = "ctrl-shift-up";
/// Focus the pane below.
pub(crate) const FOCUS_DOWN: &str = "ctrl-shift-down";
/// Focus the tab strip: Left/Right cycle tabs, Down returns to the tab's page.
pub(crate) const FOCUS_TABS: &str = "ctrl-shift-f6";
/// Activate the tab after the active one.
pub(crate) const NEXT_TAB: &str = "ctrl-tab";
/// Activate the tab before the active one.
pub(crate) const PREVIOUS_TAB: &str = "ctrl-shift-tab";
/// The bracket spelling of [`NEXT_TAB`], kept for the editor-style tab chord.
pub(crate) const NEXT_TAB_BRACKET: &str = "ctrl-shift-]";
/// The bracket spelling of [`PREVIOUS_TAB`], kept for the editor-style tab chord.
pub(crate) const PREVIOUS_TAB_BRACKET: &str = "ctrl-shift-[";
/// Fold the sidebar away, or bring it back.
pub(crate) const TOGGLE_SIDEBAR: &str = "ctrl-shift-b";
/// Insert the terminal's selection into the note.
pub(crate) const INSERT_SELECTION: &str = "ctrl-shift-e";
/// Focus the file tree: arrows navigate, Enter opens, F2 renames, Delete deletes.
pub(crate) const FOCUS_FILES: &str = "ctrl-shift-l";
/// Search the text of every file in the workspace.
pub(crate) const SEARCH_WORKSPACE: &str = "ctrl-shift-r";
/// Open the project picker.
pub(crate) const OPEN_PROJECT: &str = "ctrl-shift-space";
/// Open the command palette.
pub(crate) const OPEN_PALETTE: &str = "ctrl-shift-p";
/// Jump to the next finished or failed command.
pub(crate) const ATTENTION_NEXT: &str = "ctrl-shift-a";
/// Quit the window.
pub(crate) const QUIT: &str = "ctrl-shift-q";
/// Copy the terminal's selection, or send Ctrl+C to the program when nothing is selected.
pub(crate) const SMART_COPY: &str = "ctrl-c";
/// Paste into the terminal with Ctrl+V.
pub(crate) const SMART_PASTE: &str = "ctrl-v";
/// Copy the terminal's selection.
pub(crate) const COPY: &str = "ctrl-shift-c";
/// Paste into the terminal.
pub(crate) const PASTE: &str = "ctrl-shift-v";
/// Search the terminal's scrollback.
pub(crate) const SEARCH: &str = "ctrl-shift-s";
/// Jump to the previous shell prompt mark.
pub(crate) const PREVIOUS_PROMPT: &str = "ctrl-shift-pageup";
/// Jump to the next shell prompt mark.
pub(crate) const NEXT_PROMPT: &str = "ctrl-shift-pagedown";
/// Find in the focused pane: an editor's text, or the terminal's scrollback.
pub(crate) const FIND: &str = "ctrl-f";
/// Find and replace in the focused editor.
///
/// Bound in the window's context but not reserved for the terminal: a terminal
/// program reads Ctrl+H as Backspace, so the chord must reach it there.
pub(crate) const REPLACE: &str = "ctrl-h";
/// The key context the window's own chords are bound in.
///
/// A focused editor's context is deeper in the tree, so its standard editing
/// chords (find, replace) win over the window's chords. The directional pane
/// focus chords are bound outside this context so they still move focus out of
/// an editor that claims Ctrl+Shift+arrows for text selection.
pub(crate) const WORKSPACE_CONTEXT: &str = "Workspace";
/// The replace chord's context: everywhere the window has the keyboard except
/// a terminal, where Ctrl+H belongs to the program.
pub(crate) const REPLACE_CONTEXT: &str = "Workspace && !Terminal";
/// Make the terminal's text larger.
pub(crate) const ZOOM_IN: &str = "ctrl-=";
/// Make the terminal's text smaller.
pub(crate) const ZOOM_OUT: &str = "ctrl--";
/// Back to the size the terminal opened at.
pub(crate) const ZOOM_RESET: &str = "ctrl-0";

/// The chords that activate a tab by its position: 1 to 9, then 0 for the tenth.
///
/// They are the window's, like the rest of the table, and they sit apart because
/// there is one per position rather than one per action.
pub(crate) const SELECT_TAB: [&str; 10] = [
    "ctrl-shift-1",
    "ctrl-shift-2",
    "ctrl-shift-3",
    "ctrl-shift-4",
    "ctrl-shift-5",
    "ctrl-shift-6",
    "ctrl-shift-7",
    "ctrl-shift-8",
    "ctrl-shift-9",
    "ctrl-shift-0",
];

/// Who answers a chord the window owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chord {
    /// The terminal handles the chord itself and keeps the key.
    Terminal(TerminalChord),
    /// The window handles the chord; the terminal lets the key through.
    Window,
}

/// The chords the terminal answers itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalChord {
    /// Copy the selection, or send Ctrl+C when nothing is selected.
    SmartCopy,
    /// Paste the clipboard into the terminal with Ctrl+V.
    SmartPaste,
    /// Copy the selection.
    Copy,
    /// Paste the clipboard into the terminal.
    Paste,
    /// Quit the window.
    Quit,
    /// Search the scrollback.
    Search,
    /// Jump to the previous shell prompt mark.
    PreviousPrompt,
    /// Jump to the next shell prompt mark.
    NextPrompt,
    /// Make the terminal's text larger.
    ZoomIn,
    /// Make the terminal's text smaller.
    ZoomOut,
    /// Back to the size the terminal opened at.
    ZoomReset,
}

/// The chords the window owns, and who answers them.
///
/// The window's chords are the ones it binds; the terminal's own are the ones it answers.
/// A chord in this list is never encoded for the program: the window's run as actions,
/// the terminal's run in the terminal.
const RESERVED: &[(&str, &str, Chord)] = &[
    ("new-tab", NEW_TAB, Chord::Window),
    ("new-quickshell", NEW_QUICKSHELL, Chord::Window),
    ("close-tab", CLOSE_TAB, Chord::Window),
    ("reopen-tab", REOPEN_TAB, Chord::Window),
    ("toggle-document", TOGGLE_DOCUMENT, Chord::Window),
    ("open-file", OPEN_FILE, Chord::Window),
    ("split-right", SPLIT_RIGHT, Chord::Window),
    ("split-down", SPLIT_DOWN, Chord::Window),
    ("close-pane", CLOSE_PANE, Chord::Window),
    ("focus-left", FOCUS_LEFT, Chord::Window),
    ("focus-right", FOCUS_RIGHT, Chord::Window),
    ("focus-up", FOCUS_UP, Chord::Window),
    ("focus-down", FOCUS_DOWN, Chord::Window),
    ("focus-tabs", FOCUS_TABS, Chord::Window),
    ("next-tab", NEXT_TAB, Chord::Window),
    ("previous-tab", PREVIOUS_TAB, Chord::Window),
    ("next-tab-bracket", NEXT_TAB_BRACKET, Chord::Window),
    ("previous-tab-bracket", PREVIOUS_TAB_BRACKET, Chord::Window),
    ("toggle-sidebar", TOGGLE_SIDEBAR, Chord::Window),
    ("insert-selection", INSERT_SELECTION, Chord::Window),
    ("focus-files", FOCUS_FILES, Chord::Window),
    ("search-workspace", SEARCH_WORKSPACE, Chord::Window),
    ("open-project", OPEN_PROJECT, Chord::Window),
    ("open-palette", OPEN_PALETTE, Chord::Window),
    ("attention-next", ATTENTION_NEXT, Chord::Window),
    ("find", FIND, Chord::Window),
    ("rename-tab", RENAME_TAB, Chord::Window),
    ("rename-space", RENAME_SPACE, Chord::Window),
    (
        "smart-copy",
        SMART_COPY,
        Chord::Terminal(TerminalChord::SmartCopy),
    ),
    (
        "smart-paste",
        SMART_PASTE,
        Chord::Terminal(TerminalChord::SmartPaste),
    ),
    ("copy", COPY, Chord::Terminal(TerminalChord::Copy)),
    ("paste", PASTE, Chord::Terminal(TerminalChord::Paste)),
    ("quit", QUIT, Chord::Terminal(TerminalChord::Quit)),
    ("search", SEARCH, Chord::Terminal(TerminalChord::Search)),
    (
        "previous-prompt",
        PREVIOUS_PROMPT,
        Chord::Terminal(TerminalChord::PreviousPrompt),
    ),
    (
        "next-prompt",
        NEXT_PROMPT,
        Chord::Terminal(TerminalChord::NextPrompt),
    ),
    ("zoom-in", ZOOM_IN, Chord::Terminal(TerminalChord::ZoomIn)),
    (
        "zoom-out",
        ZOOM_OUT,
        Chord::Terminal(TerminalChord::ZoomOut),
    ),
    (
        "zoom-reset",
        ZOOM_RESET,
        Chord::Terminal(TerminalChord::ZoomReset),
    ),
];

/// Chords from `config.yaml`'s `keybindings`, by shortcut name.
static OVERRIDES: LazyLock<Mutex<BTreeMap<String, String>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// Install the configured keybinding overrides, replacing any previous set.
///
/// Unknown names, unparseable chords, and chords that collide with another core shortcut
/// are dropped with a warning instead of making the keymap nondeterministic.
pub(crate) fn configure(overrides: &BTreeMap<String, String>) {
    let clean = clean_overrides(overrides);
    *OVERRIDES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = clean;
}

fn clean_overrides(overrides: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut clean = BTreeMap::new();
    for (name, raw) in overrides {
        if default_for(name).is_none() {
            tracing::warn!(%name, "keybindings: unknown shortcut name");
            continue;
        }
        let Some(chord) = normalize_chord(raw) else {
            tracing::warn!(%name, chord = %raw, "keybindings: invalid chord");
            continue;
        };
        clean.insert(name.clone(), chord);
    }

    // Resolve every shortcut with the candidates applied and drop any override that
    // duplicates another action's chord, repeating because dropping one can only reduce
    // collisions.
    loop {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for (name, default) in all_defaults() {
            let chord = clean
                .get(name)
                .cloned()
                .unwrap_or_else(|| default.to_owned());
            *counts.entry(chord).or_default() += 1;
        }
        let mut removed = false;
        let names: Vec<String> = clean.keys().cloned().collect();
        for name in names {
            let default = default_for(&name).expect("validated above");
            let chord = clean
                .get(&name)
                .cloned()
                .unwrap_or_else(|| default.to_owned());
            if counts.get(&chord).copied().unwrap_or(0) > 1 {
                tracing::warn!(
                    %name,
                    chord,
                    "keybindings: chord already assigned; ignoring"
                );
                clean.remove(&name);
                removed = true;
            }
        }
        if !removed {
            break;
        }
    }
    clean
}

/// Every configurable shortcut name with its default chord.
fn all_defaults() -> impl Iterator<Item = (&'static str, &'static str)> {
    RESERVED
        .iter()
        .map(|(name, default, _)| (*name, *default))
        .chain(
            SELECT_TAB_NAMES
                .iter()
                .copied()
                .zip(SELECT_TAB.iter().copied()),
        )
        .chain(std::iter::once(("replace", REPLACE)))
}

/// The default chord bound to a shortcut name.
fn default_for(name: &str) -> Option<&'static str> {
    RESERVED
        .iter()
        .find(|(known, _, _)| *known == name)
        .map(|(_, default, _)| *default)
        .or_else(|| {
            SELECT_TAB_NAMES
                .iter()
                .position(|known| *known == name)
                .map(|index| SELECT_TAB[index])
        })
        .or_else(|| (name == "replace").then_some(REPLACE))
}

/// The shortcut name a default chord belongs to, when it has one.
fn name_for_default(default: &str) -> Option<&'static str> {
    all_defaults()
        .find(|(_, chord)| *chord == default)
        .map(|(name, _)| name)
}

/// Resolve a default chord (the table constant) through any configured override.
pub(crate) fn resolve_default(default: &str) -> String {
    let Some(name) = name_for_default(default) else {
        return default.to_owned();
    };
    OVERRIDES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(name)
        .cloned()
        .unwrap_or_else(|| default.to_owned())
}

/// The chord a shortcut name has under `overrides`.
fn chord_with(overrides: &BTreeMap<String, String>, name: &str, default: &str) -> String {
    overrides
        .get(name)
        .cloned()
        .unwrap_or_else(|| default.to_owned())
}

/// The key a shifted key stands for, and the symbol the shift produces.
///
/// Linux reports the symbol and drops the shift modifier — `Ctrl+Shift+1` arrives as
/// `!` with Ctrl — so a chord that names a digit or a symbol is read in the platform's
/// spelling as well as its own. This table is that reading, on a US layout.
const SHIFTED: &[(&str, &str)] = &[
    ("1", "!"),
    ("2", "@"),
    ("3", "#"),
    ("4", "$"),
    ("5", "%"),
    ("6", "^"),
    ("7", "&"),
    ("8", "*"),
    ("9", "("),
    ("0", ")"),
    ("-", "_"),
    ("=", "+"),
    ("[", "{"),
    ("]", "}"),
    ("\\", "|"),
    (";", ":"),
    ("'", "\""),
    (",", "<"),
    (".", ">"),
    ("/", "?"),
    ("`", "~"),
];

/// Whether `keystroke` is `chord`, in the spelling the table writes.
pub(crate) fn is_chord(keystroke: &Keystroke, chord: &str) -> bool {
    chord_of(keystroke) == resolve_default(chord)
}

/// The chord a keystroke spells, in the spelling the table uses.
///
/// The modifiers are read off in the order the key strings write them, so a keystroke and
/// its key string are the same chord. A key the platform reports as its shifted symbol
/// reads back as the key under it, with the shift the platform folded into it.
fn chord_of(keystroke: &Keystroke) -> String {
    let (key, folded) = read_key(&keystroke.key);
    let mut parts: Vec<&str> = Vec::with_capacity(4);
    if keystroke.modifiers.control {
        parts.push("ctrl");
    }
    if keystroke.modifiers.shift || folded {
        parts.push("shift");
    }
    if keystroke.modifiers.alt {
        parts.push("alt");
    }
    if keystroke.modifiers.platform {
        parts.push("cmd");
    }
    parts.push(key);
    parts.join("-")
}

/// The key a keystroke names, and whether the shift was folded into it.
///
/// The platform reports the symbol a shifted key produces and drops the shift modifier,
/// so the symbol reads back as the key under it and the shift comes back with it.
fn read_key(key: &str) -> (&str, bool) {
    let mut characters = key.chars();
    let Some(symbol) = characters.next() else {
        return (key, false);
    };
    if characters.next().is_some() {
        return (key, false);
    }
    match SHIFTED
        .iter()
        .find(|(_, shifted)| shifted.starts_with(symbol))
    {
        Some((base, _)) => (base, true),
        None => (key, false),
    }
}

/// The spelling a platform reports for a chord, when it folds the shift into the symbol.
///
/// `None` when the platform reports the chord as it is written: a letter and a named key
/// keep their shift, so only a digit or a symbol has a second spelling.
pub(crate) fn platform_chord(chord: &str) -> Option<String> {
    let keystroke = Keystroke::parse_with_os(chord, host_os()).ok()?;
    if !keystroke.modifiers.shift {
        return None;
    }
    let symbol = SHIFTED
        .iter()
        .find(|(base, _)| *base == keystroke.key.as_str())?
        .1;
    let mut parts: Vec<&str> = Vec::with_capacity(3);
    if keystroke.modifiers.control {
        parts.push("ctrl");
    }
    if keystroke.modifiers.alt {
        parts.push("alt");
    }
    if keystroke.modifiers.platform {
        parts.push("cmd");
    }
    parts.push(symbol);
    Some(parts.join("-"))
}

/// Chords contributed by plugins' `default_keys`, which the terminal must let bubble to
/// the workspace action instead of encoding for the program.
static PLUGIN_CHORDS: LazyLock<Mutex<BTreeSet<String>>> =
    LazyLock::new(|| Mutex::new(BTreeSet::new()));

fn plugin_chords() -> &'static Mutex<BTreeSet<String>> {
    &PLUGIN_CHORDS
}

/// The OS the running binary targets, for parsing `secondary` and friends.
fn host_os() -> gpui_kit::OperatingSystem {
    if cfg!(target_os = "macos") {
        gpui_kit::OperatingSystem::Mac
    } else if cfg!(target_os = "windows") {
        gpui_kit::OperatingSystem::Windows
    } else {
        gpui_kit::OperatingSystem::Linux
    }
}

/// Replace the set of plugin-contributed chords currently bound.
pub(crate) fn set_plugin_chords(chords: impl IntoIterator<Item = String>) {
    let mut set = plugin_chords()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    set.clear();
    set.extend(chords);
}

/// Normalize a plugin key string like `ctrl+shift+l` into the table's `ctrl-shift-l`.
pub(crate) fn normalize_chord(raw: &str) -> Option<String> {
    let chord = raw.trim().to_ascii_lowercase().replace('+', "-");
    if chord.is_empty() {
        return None;
    }
    let keystroke = Keystroke::parse_with_os(&chord, host_os()).ok()?;
    Some(chord_of(&keystroke))
}

/// Whether a core shortcut already owns `chord`.
pub(crate) fn is_core_chord(chord: &str) -> bool {
    let overrides = OVERRIDES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    all_defaults().any(|(name, default)| chord_with(&overrides, name, default) == chord)
}

/// The chord a keystroke is, when the window owns it.
pub(crate) fn reserved_chord(keystroke: &Keystroke) -> Option<Chord> {
    let chord = chord_of(keystroke);
    let overrides = OVERRIDES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    RESERVED
        .iter()
        .find(|(name, default, _)| chord_with(&overrides, name, default) == chord)
        .map(|(_, _, chord)| *chord)
        .or_else(|| {
            SELECT_TAB_NAMES
                .iter()
                .zip(SELECT_TAB.iter())
                .any(|(name, default)| chord_with(&overrides, name, default) == chord)
                .then_some(Chord::Window)
        })
        .or_else(|| {
            plugin_chords()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .contains(&chord)
                .then_some(Chord::Window)
        })
}

/// The shortcut each core command runs, by command ID.
///
/// Only the commands the window binds a key to are listed: a row without a
/// shortcut draws no hint rather than an empty column.
const COMMAND_SHORTCUTS: &[(&str, &str)] = &[
    (command_ids::core::PANE_NEW_TAB, NEW_TAB),
    (command_ids::core::NOTE_NEW_QUICKSHELL, NEW_QUICKSHELL),
    (command_ids::core::PANE_FIND, FIND),
    (command_ids::core::PANE_REPLACE, REPLACE),
    (command_ids::core::TAB_SPLIT_RIGHT, SPLIT_RIGHT),
    (command_ids::core::PANE_SPLIT_RIGHT, SPLIT_RIGHT),
    (command_ids::core::TAB_SPLIT_DOWN, SPLIT_DOWN),
    (command_ids::core::PANE_SPLIT_DOWN, SPLIT_DOWN),
    (command_ids::core::TAB_CLOSE_AT, CLOSE_TAB),
    (command_ids::core::TAB_REOPEN, REOPEN_TAB),
    (command_ids::core::PANE_CLOSE, CLOSE_TAB),
    (command_ids::core::PANE_CLOSE_PANE, CLOSE_PANE),
    (command_ids::core::TAB_NEXT, NEXT_TAB),
    (command_ids::core::TAB_PREVIOUS, PREVIOUS_TAB),
    (command_ids::core::TAB_RENAME, RENAME_TAB),
    (command_ids::core::SPACE_RENAME, RENAME_SPACE),
    (command_ids::core::TAB_TOGGLE_DOCUMENT, TOGGLE_DOCUMENT),
    (command_ids::core::TAB_OPEN_FILE, OPEN_FILE),
    (command_ids::core::TERMINAL_SEARCH, SEARCH),
    (command_ids::core::TERMINAL_ZOOM_IN, ZOOM_IN),
    (command_ids::core::TERMINAL_ZOOM_OUT, ZOOM_OUT),
    (command_ids::core::TERMINAL_ZOOM_RESET, ZOOM_RESET),
    (command_ids::core::PANE_INSERT_SELECTION, INSERT_SELECTION),
    (command_ids::core::PANE_COPY, COPY),
    (command_ids::core::PANE_PASTE, PASTE),
    (command_ids::core::PROJECT_OPEN_PICKER, OPEN_PROJECT),
    (command_ids::core::APP_TOGGLE_SIDEBAR, TOGGLE_SIDEBAR),
    (command_ids::core::APP_TOGGLE_SWITCHER, OPEN_PROJECT),
    (command_ids::core::APP_NEXT_ATTENTION, ATTENTION_NEXT),
    (command_ids::core::APP_QUIT, QUIT),
];

/// The key string a command runs, when the window binds one.
pub(crate) fn for_command(command: &CommandId) -> Option<String> {
    COMMAND_SHORTCUTS
        .iter()
        .find(|(id, _)| *id == command.as_str())
        .map(|(_, keys)| resolve_default(keys))
}

/// The label a menu draws for a key string: `ctrl-shift-t` becomes `Ctrl+Shift+T`.
///
/// The string is the one GPUI binds, so the label follows the binding instead of
/// repeating it. Modifiers are read off the front, because a key may itself be a
/// dash: `ctrl-shift--` binds the `-` key.
pub(crate) fn label(keys: &str) -> SharedString {
    const MODIFIERS: [(&str, &str); 5] = [
        ("ctrl-", "Ctrl"),
        ("shift-", "Shift"),
        ("alt-", "Alt"),
        ("super-", "Super"),
        ("cmd-", "Cmd"),
    ];
    /// The keys a name gives, spelled the way a menu draws them.
    const NAMED: [(&str, &str); 26] = [
        ("space", "Space"),
        ("enter", "Enter"),
        ("escape", "Esc"),
        ("tab", "Tab"),
        ("backspace", "Backspace"),
        ("delete", "Delete"),
        ("left", "Left"),
        ("right", "Right"),
        ("up", "Up"),
        ("down", "Down"),
        ("pageup", "PageUp"),
        ("pagedown", "PageDown"),
        ("home", "Home"),
        ("end", "End"),
        ("f1", "F1"),
        ("f2", "F2"),
        ("f3", "F3"),
        ("f4", "F4"),
        ("f5", "F5"),
        ("f6", "F6"),
        ("f7", "F7"),
        ("f8", "F8"),
        ("f9", "F9"),
        ("f10", "F10"),
        ("f11", "F11"),
        ("f12", "F12"),
    ];

    let mut parts: Vec<String> = Vec::with_capacity(3);
    let mut rest = keys;
    while let Some((prefix, name)) = MODIFIERS
        .iter()
        .find(|(prefix, _)| rest.starts_with(prefix))
    {
        parts.push((*name).to_owned());
        rest = &rest[prefix.len()..];
    }
    parts.push(match NAMED.iter().find(|(key, _)| *key == rest) {
        Some((_, name)) => (*name).to_owned(),
        None => {
            let mut characters = rest.chars();
            match (characters.next(), characters.next()) {
                (Some(first), None) => first.to_uppercase().collect::<String>(),
                _ => rest.to_owned(),
            }
        }
    });
    parts.join("+").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Modifiers;

    /// The keystroke a platform sends for a chord it folds: the symbol, with Ctrl.
    fn folded(chord: &'static str) -> Option<Keystroke> {
        let spelling = platform_chord(chord)?;
        let key = spelling.rsplit('-').next()?.to_owned();
        Some(Keystroke {
            key,
            key_char: None,
            modifiers: Modifiers {
                control: true,
                ..Modifiers::none()
            },
        })
    }

    #[test]
    fn keybindings_config_drops_unknown_invalid_and_colliding_entries() {
        let raw = BTreeMap::from([
            ("new-tab".to_owned(), "Ctrl+Alt+T".to_owned()),
            ("open-palette".to_owned(), "ctrl-shift-s".to_owned()),
            ("not-a-shortcut".to_owned(), "ctrl-alt-x".to_owned()),
            ("close-tab".to_owned(), "   ".to_owned()),
        ]);
        let clean = clean_overrides(&raw);
        assert_eq!(clean.get("new-tab").map(String::as_str), Some("ctrl-alt-t"));
        assert!(!clean.contains_key("open-palette"), "collision with search");
        assert!(!clean.contains_key("not-a-shortcut"));
        assert!(!clean.contains_key("close-tab"), "unparseable chord");
    }

    #[test]
    fn plugin_default_keys_normalize_to_the_table_spelling() {
        assert_eq!(
            normalize_chord("ctrl+shift+l").as_deref(),
            Some("ctrl-shift-l")
        );
        assert_eq!(
            normalize_chord("Shift+Ctrl+1").as_deref(),
            Some("ctrl-shift-1")
        );
        assert_eq!(normalize_chord("   "), None);
        assert!(is_core_chord("ctrl-shift-l"));
        assert!(!is_core_chord("ctrl-alt-shift-f12"));
    }

    #[test]
    fn a_key_string_becomes_a_readable_label() {
        assert_eq!(label("ctrl-shift-t"), "Ctrl+Shift+T");
        assert_eq!(label("ctrl-shift-space"), "Ctrl+Shift+Space");
        assert_eq!(label("ctrl-shift-\\"), "Ctrl+Shift+\\");
        assert_eq!(label("ctrl-shift--"), "Ctrl+Shift+-");
        assert_eq!(label("ctrl-shift-1"), "Ctrl+Shift+1");
        assert_eq!(label("ctrl-shift-]"), "Ctrl+Shift+]");
        assert_eq!(label("ctrl-shift-backspace"), "Ctrl+Shift+Backspace");
        assert_eq!(label("ctrl-shift-left"), "Ctrl+Shift+Left");
        assert_eq!(label("ctrl-shift-x"), "Ctrl+Shift+X");
        assert_eq!(label("ctrl-shift-f6"), "Ctrl+Shift+F6");
        assert_eq!(label("ctrl-tab"), "Ctrl+Tab");
        assert_eq!(label("ctrl-shift-tab"), "Ctrl+Shift+Tab");
        assert_eq!(label("ctrl-h"), "Ctrl+H");
        assert_eq!(label("f2"), "F2");
        assert_eq!(label("shift-f2"), "Shift+F2");
    }

    #[test]
    fn a_command_reports_the_key_it_runs() {
        let split = CommandId::new(command_ids::core::TAB_SPLIT_RIGHT).expect("command id");
        assert_eq!(for_command(&split).as_deref(), Some(SPLIT_RIGHT));
        let close = CommandId::new(command_ids::core::PANE_CLOSE_PANE).expect("command id");
        assert_eq!(for_command(&close).as_deref(), Some(CLOSE_PANE));
        let find = CommandId::new(command_ids::core::PANE_FIND).expect("command id");
        assert_eq!(for_command(&find).as_deref(), Some(FIND));
        let replace = CommandId::new(command_ids::core::PANE_REPLACE).expect("command id");
        assert_eq!(for_command(&replace).as_deref(), Some(REPLACE));
        let rename = CommandId::new(command_ids::core::SPACE_RENAME).expect("command id");
        assert_eq!(for_command(&rename).as_deref(), Some(RENAME_SPACE));
        let tab = CommandId::new(command_ids::core::TAB_RENAME).expect("command id");
        assert_eq!(for_command(&tab).as_deref(), Some(RENAME_TAB));
    }

    #[test]
    fn the_window_owns_its_chords_and_the_program_keeps_the_rest() {
        let chord = |keys: &'static str| Keystroke::parse(keys).expect("keystroke");
        assert_eq!(reserved_chord(&chord("ctrl-shift-p")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("ctrl-shift-t")), Some(Chord::Window));
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-space")),
            Some(Chord::Window)
        );
        assert_eq!(reserved_chord(&chord("ctrl-shift-o")), None);
        assert_eq!(reserved_chord(&chord("ctrl-shift-\\")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("ctrl-shift--")), Some(Chord::Window));
        assert_eq!(
            reserved_chord(&chord("ctrl-c")),
            Some(Chord::Terminal(TerminalChord::SmartCopy))
        );
        assert_eq!(
            reserved_chord(&chord("ctrl-v")),
            Some(Chord::Terminal(TerminalChord::SmartPaste))
        );
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-c")),
            Some(Chord::Terminal(TerminalChord::Copy))
        );
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-v")),
            Some(Chord::Terminal(TerminalChord::Paste))
        );
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-q")),
            Some(Chord::Terminal(TerminalChord::Quit))
        );
        // The chords the window added.
        assert_eq!(reserved_chord(&chord("ctrl-shift-x")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("f2")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("shift-f2")), Some(Chord::Window));
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-left")),
            Some(Chord::Window)
        );
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-right")),
            Some(Chord::Window)
        );
        assert_eq!(reserved_chord(&chord("ctrl-shift-up")), Some(Chord::Window));
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-down")),
            Some(Chord::Window)
        );
        assert_eq!(reserved_chord(&chord("ctrl-shift-alt-left")), None);
        assert_eq!(reserved_chord(&chord("ctrl-shift-alt-up")), None);
        assert_eq!(reserved_chord(&chord("ctrl-shift-alt-right")), None);
        assert_eq!(reserved_chord(&chord("ctrl-shift-alt-down")), None);
        assert_eq!(reserved_chord(&chord("ctrl-shift-f6")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("ctrl-tab")), Some(Chord::Window));
        assert_eq!(
            reserved_chord(&chord("ctrl-shift-tab")),
            Some(Chord::Window)
        );
        assert_eq!(reserved_chord(&chord("ctrl-shift-]")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("ctrl-shift-[")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("ctrl-shift-b")), Some(Chord::Window));
        assert_eq!(reserved_chord(&chord("ctrl-f")), Some(Chord::Window));
        // Ctrl+H is the window's everywhere except a terminal, where it is the
        // program's backspace.
        assert_eq!(reserved_chord(&chord("ctrl-h")), None);
        // A key that is not the window's belongs to the program.
        assert_eq!(reserved_chord(&chord("a")), None);
        assert_eq!(reserved_chord(&chord("ctrl-p")), None);
        assert_eq!(reserved_chord(&chord("shift-p")), None);
        assert_eq!(reserved_chord(&chord("ctrl-shift-alt-p")), None);
        assert_eq!(reserved_chord(&chord("ctrl-p")), None);
    }

    #[test]
    fn every_chord_the_window_binds_is_reserved() {
        // A chord the window binds and the table does not list is typed into the
        // program as well, so the program and the window answer the same key.
        let chord = |keys: &'static str| Keystroke::parse(keys).expect("keystroke");
        for keys in [
            NEW_TAB,
            NEW_QUICKSHELL,
            CLOSE_TAB,
            TOGGLE_DOCUMENT,
            OPEN_FILE,
            SPLIT_RIGHT,
            SPLIT_DOWN,
            CLOSE_PANE,
            FOCUS_LEFT,
            FOCUS_RIGHT,
            FOCUS_UP,
            FOCUS_DOWN,
            FOCUS_TABS,
            NEXT_TAB,
            PREVIOUS_TAB,
            NEXT_TAB_BRACKET,
            PREVIOUS_TAB_BRACKET,
            TOGGLE_SIDEBAR,
            INSERT_SELECTION,
            OPEN_PROJECT,
            OPEN_PALETTE,
            ATTENTION_NEXT,
            FIND,
            RENAME_TAB,
            RENAME_SPACE,
            SMART_COPY,
            SMART_PASTE,
            COPY,
            PASTE,
            QUIT,
            SEARCH,
            ZOOM_IN,
            ZOOM_OUT,
            ZOOM_RESET,
        ] {
            assert!(reserved_chord(&chord(keys)).is_some(), "{keys}");
        }
    }

    #[test]
    fn the_chords_that_pick_a_tab_belong_to_the_window() {
        let chord = |keys: &'static str| Keystroke::parse(keys).expect("keystroke");
        for (index, keys) in SELECT_TAB.iter().enumerate() {
            assert_eq!(reserved_chord(&chord(keys)), Some(Chord::Window), "{keys}");
            // The chords name the tabs in order, and `0` names the tenth.
            let position = if index == 9 {
                "0".to_owned()
            } else {
                (index + 1).to_string()
            };
            assert!(keys.ends_with(&position), "{keys} names the wrong position");
        }
        // The digit without the shift belongs to the program.
        assert_eq!(reserved_chord(&chord("ctrl-4")), None);
    }

    #[test]
    fn a_chord_the_platform_folds_reads_back_as_the_chord_that_was_pressed() {
        // Linux sends `Ctrl+Shift+1` as `!` with Ctrl, and `Ctrl+Shift+\` as `|`.
        assert_eq!(platform_chord("ctrl-shift-1").as_deref(), Some("ctrl-!"));
        assert_eq!(platform_chord("ctrl-shift-0").as_deref(), Some("ctrl-)"));
        assert_eq!(platform_chord("ctrl-shift-\\").as_deref(), Some("ctrl-|"));
        assert_eq!(platform_chord("ctrl-shift--").as_deref(), Some("ctrl-_"));
        assert_eq!(platform_chord("ctrl-shift-]").as_deref(), Some("ctrl-}"));
        // A letter and a named key keep their shift, so they have one spelling.
        assert_eq!(platform_chord("ctrl-shift-t"), None);
        assert_eq!(platform_chord("ctrl-shift-left"), None);
        assert_eq!(platform_chord("ctrl-shift-backspace"), None);
    }

    #[test]
    fn every_chord_the_window_owns_survives_the_platforms_spelling() {
        for (name, chord, owner) in RESERVED {
            let Some(keystroke) = folded(chord) else {
                continue;
            };
            assert_eq!(reserved_chord(&keystroke), Some(*owner), "{name}: {chord}");
        }
        for chord in SELECT_TAB {
            let keystroke = folded(chord).expect("a folded chord");
            assert_eq!(reserved_chord(&keystroke), Some(Chord::Window), "{chord}");
        }
    }
}
