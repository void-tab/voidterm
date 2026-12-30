//! Documents: the editor each note space opens, the inline title shown above it, the
//! off-thread writes that keep the note on disk, terminal capture insertion, and the
//! snippets a code block paints from.

use super::*;

mod editors;
mod insertion;
mod notes;
mod snippets;

/// How long a change waits before the note is written.
const NOTE_DEBOUNCE: Duration = Duration::from_millis(500);
