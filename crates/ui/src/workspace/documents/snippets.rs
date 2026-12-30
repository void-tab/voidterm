//! Block snippets: writing the ANSI capture a code block paints from, and pointing a
//! block that named no snippet at the one just written.

use super::*;

impl Workspace {
    /// Write the ANSI snippet a code block paints from.
    ///
    /// The styles of a code block live in the snippet file its fence names,
    /// and the note's text is the plain fallback: the editor asks the host
    /// for the snippet it wants, and the host writes it. A block that named
    /// no snippet gets one, and its fence points at it.
    pub(in crate::workspace) fn write_block_snippet(
        &mut self,
        editor: &Entity<BlockEditorState>,
        block: markdown_editor::BlockId,
        id: Option<String>,
        ansi: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        let Some(store) = self.snippets.clone() else {
            tracing::error!("paste: no project is open");
            return;
        };
        if let Some(id) = id {
            if let Err(error) = store.write(&id, &ansi) {
                tracing::error!(%error, "paste: could not write the ANSI snippet");
            }
            return;
        }
        let id = match store.create(&ansi) {
            Ok(id) => id,
            Err(error) => {
                tracing::error!(%error, "paste: could not write the ANSI snippet");
                return;
            }
        };
        // The block named no snippet: point its fence at the one just
        // written. Resolving after the editor's update (and its event
        // emission) returns; updating the same entity from inside its own
        // event would re-enter.
        let editor = editor.clone();
        cx.defer(move |cx| {
            editor.update(cx, |editor, cx| {
                if let Err(error) = editor.set_snippet_id(block, &id, cx) {
                    tracing::error!(?error, "paste: could not point the fence at the snippet");
                }
            });
        });
    }
}
