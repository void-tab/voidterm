# gpui-base fork

Upstream: `gpui-base` 0.13.0 (Apache-2.0), from crates.io.

This tree copies that release and carries the local changes below. The note
editor uses the table-width and inline-atom geometry seams. Upstream measures
every column from its cell content and exposes no width hook; its existing
`TableCell.width` field is never read by measurement or layout.

Local changes:

- `Table::set_column_widths` (on `text::node::Table`, re-exported through
  `text::editor_host`) sets a definite width on each row's cells.
- `measure_table_columns` lets an explicit cell width replace the measured
  content width for that column, and skips the custom-cell re-measure for it.
- `render_table` / `render_table_rows` treat a column with an explicit width
  as a fixed box: its cell neither flexes nor takes slack, and only the
  content-sized columns share the spare width. When every column is fixed the
  table frame takes the columns' total width (a whole-table resize).
- `LeafGeometry::atom_bounds` returns the painted bounds of one inline atom
  by byte range, so the editor can resize an image beside other inline
  content.
- `CodeBlock::render` puts the language label on the first code line's
  top-right corner (vertically centred, with the code background behind it)
  instead of reserving a 28 px band above the code; the code starts 14 px from
  the top whether or not the block names a language. The label is still
  omitted when custom `code_block_actions` are supplied.
- `InputBaseState<EditorMode>` adds `ToggleComment` (`Ctrl+/` / `Cmd+/` in the
  `Input && mode == editor` context) with language-aware line/block comment
  syntax and one undo step per toggle (`src/input/editor/comment.rs`).
- `calendar::Matcher::Interval::matched` matches dates inside the inclusive
  `[before, after]` interval; the condition was previously inverted.

Take upstream edits by copying the release over this tree (keeping this file)
and re-applying the changes above. The table width path lives in
`crate::text::node`.
