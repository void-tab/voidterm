//! Platform key bindings.

use super::*;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(CONTEXT);
    // Keep native Cmd/Option vs Ctrl bindings static for both Kit versions.
    macro_rules! platform_key {
        ($mac_modifier:literal, $key:literal) => {
            if cfg!(target_os = "macos") {
                concat!($mac_modifier, "-", $key)
            } else {
                concat!("ctrl-", $key)
            }
        };
    }
    cx.bind_keys(vec![
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("left", MoveLeft, ctx),
        KeyBinding::new("right", MoveRight, ctx),
        KeyBinding::new("up", MoveUp, ctx),
        KeyBinding::new("down", MoveDown, ctx),
        KeyBinding::new("home", MoveHome, ctx),
        KeyBinding::new("end", MoveEnd, ctx),
        KeyBinding::new(platform_key!("alt", "left"), MoveWordLeft, ctx),
        KeyBinding::new(platform_key!("alt", "right"), MoveWordRight, ctx),
        KeyBinding::new(platform_key!("alt", "shift-left"), SelectWordLeft, ctx),
        KeyBinding::new(platform_key!("alt", "shift-right"), SelectWordRight, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new(platform_key!("cmd", "home"), MoveDocStart, ctx),
        KeyBinding::new(platform_key!("cmd", "end"), MoveDocEnd, ctx),
        KeyBinding::new(platform_key!("cmd", "shift-home"), SelectDocStart, ctx),
        KeyBinding::new(platform_key!("cmd", "shift-end"), SelectDocEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-up", MoveDocStart, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-down", MoveDocEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-up", SelectDocStart, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-down", SelectDocEnd, ctx),
        // D21: word deletes (Option on macOS, Ctrl elsewhere).
        KeyBinding::new(platform_key!("alt", "backspace"), DeleteWordLeft, ctx),
        KeyBinding::new(platform_key!("alt", "delete"), DeleteWordRight, ctx),
        // D21: macOS line keys and the emacs bindings of Cocoa text fields.
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-backspace", DeleteToLineStart, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-delete", DeleteToLineEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-k", DeleteToLineEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-a", MoveHome, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-e", MoveEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-shift-a", SelectHome, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-shift-e", SelectEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-d", Delete, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("ctrl-h", Backspace, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-left", MoveHome, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-right", MoveEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-left", SelectHome, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-shift-right", SelectEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-up", MoveParagraphStart, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-down", MoveParagraphEnd, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-shift-up", SelectParagraphStart, ctx),
        #[cfg(target_os = "macos")]
        KeyBinding::new("alt-shift-down", SelectParagraphEnd, ctx),
        // Elsewhere paragraph motion is Ctrl+Up/Down (Ctrl+Alt+arrows stay
        // the table keys, Ctrl+Home/End the document edges).
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-up", MoveParagraphStart, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-down", MoveParagraphEnd, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-up", SelectParagraphStart, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-down", SelectParagraphEnd, ctx),
        KeyBinding::new("tab", Indent, ctx),
        KeyBinding::new("shift-tab", Outdent, ctx),
        KeyBinding::new(platform_key!("cmd", "a"), SelectAll, ctx),
        KeyBinding::new(platform_key!("cmd", "z"), Undo, ctx),
        KeyBinding::new(platform_key!("cmd", "shift-z"), Redo, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-y", Redo, ctx),
        KeyBinding::new(platform_key!("cmd", "b"), ToggleBold, ctx),
        KeyBinding::new(platform_key!("cmd", "i"), ToggleItalic, ctx),
        KeyBinding::new(platform_key!("cmd", "e"), ToggleCode, ctx),
        KeyBinding::new(platform_key!("cmd", "k"), EditLink, ctx),
        // "Normal text": the block (or each selected block) becomes a paragraph.
        KeyBinding::new(platform_key!("cmd", "alt-0"), NormalText, ctx),
        // Tables (D20): only act with the caret or a cell selection in a
        // table; elsewhere the keystroke propagates.
        KeyBinding::new(platform_key!("cmd", "alt-left"), TableInsertColumnLeft, ctx),
        KeyBinding::new(
            platform_key!("cmd", "alt-right"),
            TableInsertColumnRight,
            ctx,
        ),
        KeyBinding::new(platform_key!("cmd", "alt-up"), TableInsertRowAbove, ctx),
        KeyBinding::new(platform_key!("cmd", "alt-down"), TableInsertRowBelow, ctx),
        KeyBinding::new(platform_key!("cmd", "alt-backspace"), TableDeleteLine, ctx),
        KeyBinding::new("escape", CloseTableMenu, Some("BlockEditor && table_menu")),
        KeyBinding::new(
            "escape",
            CloseContextMenu,
            Some("BlockEditor && context_menu"),
        ),
        KeyBinding::new("shift-enter", SoftBreak, ctx),
        KeyBinding::new(platform_key!("cmd", "enter"), ExitBlock, ctx),
        KeyBinding::new(platform_key!("cmd", "c"), Copy, ctx),
        KeyBinding::new(platform_key!("cmd", "x"), Cut, ctx),
        KeyBinding::new(platform_key!("cmd", "v"), Paste, ctx),
        KeyBinding::new(platform_key!("cmd", "shift-v"), PastePlain, ctx),
        // Composer overrides only; standalone Newline/ModifiedEnter keep
        // Shift+Enter soft breaks and the platform secondary-Enter command.
        KeyBinding::new(
            "shift-enter",
            StructuralEnter,
            Some("BlockEditor && submit == enter"),
        ),
        KeyBinding::new(
            "ctrl-enter",
            SoftBreak,
            Some("BlockEditor && submit == enter"),
        ),
    ]);
}
