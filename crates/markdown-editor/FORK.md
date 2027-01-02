# Fork notes

`gpui-kit-markdown-editor` 0.6.0 is forked in-tree here from upstream, not
vendored unmodified as released; the local changes are listed below. Upstream:
<https://github.com/wabzqem/gpui-kit-markdown-editor> (Apache-2.0, see
`LICENSE-APACHE`). The library name stays `markdown_editor`.

Why fork instead of bumping the crates.io dependency: the Obsidian parity work
needs editor-internal seams (fence editing, right-click handling,
projected-block geometry, model commands, host callbacks) that the published
crate does not expose.

Changes on top of upstream 0.6.0 (keep this list current):

- Rendered code blocks show their language in the top-right corner of the
  first code line, over the code's own background, without reserving a band
  above the code (a local `gpui-base` change). While the caret is inside the
  block the editable fence line carries the language instead, and the block is
  drawn as plain source lines.
- Code blocks reveal their fence and language while the caret is inside them,
  like Obsidian's Live Preview. The fence lines are plain document text (no
  code-block background) and editable in place: Up on the first code line or
  a click enters the opening fence, Down on the last line (or a click) the
  closing one. The opening line shows the language only; the info string's
  meta is host data that is hidden and preserved, and typing meta edits it
  (keeping an existing snippet id when none is typed). Editing the opening
  line sets the language; deleting or invalidating a fence turns the block
  back into the Markdown text it stands for (the serializer's parse
  round-trip). Enter and Escape commit, and moving the caret away commits.
  Top-level code blocks only; nested ones (inside a quote or list item) keep
  the rendered view.
- A code block's whole Markdown source is selectable, fences included:
  Cmd/Ctrl+A (or public `select_all`) inside the block selects it (a second
  press selects the document), Shift+click on a fence selects it,
  triple-clicking selects it, and dragging away from a fence after pressing
  it selects it. The selection paints both fence rows; Copy/Cut write the
  fences with the body, and
  Backspace/Delete remove the block. A selected block keeps its fence revealed
  so the selection stays visible.
- Editing across code block edges follows source-line motion: Up/Down from a
  neighbouring block lands on the closing/opening fence first, Left/Right
  enter the adjacent fence from the code body and leave a fence at its outer
  edge into the neighbouring block, and Backspace on the opening fence /
  Delete on the closing fence leave the fence the same way. An empty
  paragraph directly above or below a code block is a removable newline:
  Backspace/Delete deletes that paragraph instead of stepping into the code,
  and Backspace below the block leaves the caret on the closing fence line.
- While a code block is revealed it is drawn as plain source lines: no code
  surface (background, border, vertical padding) and no language badge, so it
  reads as text between its fences. It keeps the mono font and syntax colours
  (including ANSI snippet colours). Selecting the block paints its text and
  fences, never a node-selection outline or fill around it.
- Insert > Image… emits `BlockEditorEvent::InsertImageRequested`; the host
  picks files, stores them, and calls `BlockEditorState::insert_image` /
  `insert_images`. Inserted images are ordinary inline Markdown atoms, so the
  editor never touches the filesystem.
- A selected image copies as an image through the host's
  `BlockEditorState::set_image_clipboard_resolver`; when the resolver returns
  `None` (or is unset), copy falls back to the Markdown atom.
- Images are resizable. Obsidian's pipe suffix (`![alt|300](url)`,
  `![alt|300x200](url)`) is parsed out of the alt text on import and written
  back on save as whole pixels. Selecting an image atom (click) outlines its
  own painted box and shows a grip at its bottom-right corner; dragging
  previews the new width (an explicit height keeps its ratio) and writes one
  undoable transaction on release. This works for an image beside text and
  other images too, and the grip accepts a press on the editor's edge; a
  release outside the window still commits when the pointer returns.
- Table columns resize by dragging an internal column divider: the dragged
  column and the column after it trade width so the shared boundary follows
  the pointer and every other column boundary stays put. The table's outer
  right edge is a whole-table resize handle instead, scaling every column
  proportionally and shrinking or growing the table frame within the content
  width; outer edges never resize a single edge column. Widths are stored in
  the table kind and written to the delimiter row as dashes (one dash per
  8px, rounded and clamped to 3..300; three dashes mean content-sized, and
  four or more read back as an explicit width on import). One drag is one undo
  step.
- Right-click context menus: history and clipboard actions, Copy code, Run in
  terminal, New quickshell, and Format / Paragraph / Insert / Table submenus.
  A press outside the selection moves the caret first; Escape, typing, a click
  outside or losing window focus closes the menu. Public
  `open_context_menu` / `context_menu_open` let hosts open or inspect it.
- Find and replace (`src/state/find.rs`): `find`, `find_step`,
  `clear_find`, `replace_current`, `replace_all`, `find_count`,
  `find_index`, `find_needle` and `FindMatch` operate on inline text leaves
  with smart case; code-block bodies are not searched. Replacements keep the
  marks of the replaced text and record one undoable transaction per replace
  (or one for replace-all). The host owns the bar and the two fields; the
  editor owns the matches and walks them, and edits refresh the highlights
  while a find is open. `BlockEditorStyle::with_find_match` /
  `with_find_current` theme the highlights.
- Code-block execution and quickshell seam (`src/state/code_block.rs`,
  `src/command/code.rs`): `CodeBlockInfo` with `code_block_at` /
  `code_block_at_caret`; `request_run_code` emits
  `BlockEditorEvent::RunCodeRequested { block, code }` (from the context
  menu's Run in terminal and from Cmd/Ctrl+Enter when that chord is not
  bound to submit); `set_quickshell(block, bool, cx)` and
  `quickshell_blocks()` mark/read quickshell blocks whose fence language is
  `qs` (exported as `QUICKSHELL`); and `commit_terminal` writes a session's
  transcript back as a `sh` block with its snippet id in the fence.
  `set_snippet_id` points a block at a snippet, and public `FenceMeta`
  parses/renders the `<lang> <meta>` grammar (`id=<id>`, legacy bare `<id>`,
  unknown tokens preserved).
- A quickshell is the host's: the host draws it in the note's place through
  `BlockEditor::quickshell_source`, and says which blocks hold one through
  `BlockEditor::quickshell_live`. The editor asks before it opens its own
  menu, so a press on a quickshell opens the host's menu and not the note's.
  The frame carries the window-space bounds of the top-level blocks (the cull
  measures them), so a press on a block the host draws lands on that block.
  `BlockEditorState::block_bounds` exposes a laid-out block's leaf bounds, and
  `reveal_caret` requests caret reveal without moving it.
- Public clipboard helpers (`copy_selection`, `cut_selection`,
  `paste_clipboard`) and `copy_code_block`, so hosts can offer the same
  actions from their own chrome.
- `paste_markdown` applies host-held Markdown synchronously through the block
  paste path, without asking the host to resolve a clipboard request.
- `insert_line_at_start`, for hosts whose inline H1 title is separate from the
  editor: Enter on an unchanged title opens a new first line of the body.
- ANSI code blocks: a fence whose meta names a snippet (`id=<id>`, or a
  legacy bare id such as `sh <id>`) is resolved through the host's
  `BlockEditor::snippet_source` (and `component::BlockEditor::snippet_source`)
  and painted with the parsed snippet's colours and attributes (`src/ansi.rs`:
  SGR, carriage return, backspace, tabs, erase-in-line). The block's text is
  the snippet's text as it was captured, and the user may edit it: the two are
  aligned (`src/align.rs`) before the block is painted, so the text they share
  keeps the snippet's colours, text the user added takes the colour of the
  place it was added, and text they removed takes none. When the snippet is
  missing, or too little of the block still matches the snippet, the block is
  painted plain. Snippets live at `.voidterm/snippets/<id>`; the host owns file
  access and caching. Public `AnsiText`, `AnsiStyle`, `AnsiRun`, `AnsiColor`,
  `parse_ansi`, `parse_ansi_str` and `encode_ansi` expose parsing and encoding.
- Copying out of an ANSI code block carries the styles with the text, and
  pasting into another code block keeps them: the paste is merged into the
  target block's snippet and the editor asks the host to write it
  (`BlockEditorEvent::SnippetWriteRequested { block, id, ansi }`). The host
  resolves the snippets for the editor through
  `BlockEditorState::set_snippet_resolver`, beside the callback the view
  paints from; a block that named no snippet gets one through
  `BlockEditorState::set_snippet_id`.
- A copy that carries a raw ANSI capture — terminal output, with the colours
  it was printed in — is written with `encode_capture` and read back with
  `decode_capture`. Pasted into a code block, the capture's styles merge into
  that block's snippet, the way a copy out of another block does.
- Fenced code blocks accept Obsidian's (Prism's) language ids and aliases:
  `shell`, `sh`, `zsh`, `js`, `ts`, `jsx`, `tsx`, `py`, `rb`, `rs`, `yml`,
  `cs`, `c++`, `kt`, `objc`, `ps1`, `tex`, `md`, `docker`, `makefile`,
  `nginx`, `shell-session` and the like are normalized for the highlighter
  (`src/language.rs`); `text` / `plain` / `plaintext` / `none` turn
  highlighting off, and unknown ids pass through. The document keeps the id
  the note wrote, so saving round-trips it. PowerShell has no grammar in the
  bundled syntect set and renders through the bash syntax; JSX through TSX.
- Obsidian-style callouts (`src/callout.rs`): a blockquote whose first line is
  `> [!type] Title` becomes a callout (`BlockKind::Callout`). The type picks
  the tone and the icon (`BlockEditorStyle::with_callout_tone` sets the
  colours; `CalloutTone` is public; unset tones come from the theme tokens),
  `-` and `+` after the marker fold the callout (a collapsed callout hides its
  body unless the caret is inside), and the marker line is written back
  exactly as it was read, so an untouched callout round-trips byte for byte.
  The marker must be followed by a space: `> [!note]x` is a quote whose text
  starts with the marker.
- Wiki links (`src/wiki_link.rs`): `[[Target]]`, `[[Target|Alias]]`,
  `[[Target#Heading]]` and `[[Target#Heading|Alias]]` are one inline atom, so
  the caret steps over the whole link and Backspace removes it as a unit;
  `InputRule::wiki_link` atomizes a typed `[[...]]`. A rendered link is
  underlined and drawn in the `BlockEditorStyle::with_wiki_link` colour, and
  clicking it selects the link and emits
  `BlockEditorEvent::WikiLinkClicked` with the target and the heading: the
  editor never resolves a target itself, the host opens or writes the note.

To take upstream edits, copy the newer release over this tree (keeping this
file) and re-apply the changes above. When upstream releases a version with
the same behaviour, diff against this tree and drop the fork.
