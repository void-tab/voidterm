//! Direct projection of the editing model into the shared renderer's
//! `BlockNode`s (design §7.3): no Markdown round trip, so no render-mode
//! placeholders and no re-parse of a whole list for an edit inside it.
//! Every text leaf (paragraph, heading, code block, table cell) gets its
//! `BlockId` as `editor_key`.

use std::collections::HashMap;

use gpui::px;

use super::{
    document::{AtomData, BlockContent, EditorDocument},
    id::BlockId,
    inline::{InlineAtom, InlineText},
    kind::BlockKindData,
    projection::ImagePreview,
};
use gpui_kit::base::text::editor_host::{
    BlockNode, BlockState, CodeBlock, InlineNode, Paragraph, Span, Table, TextMark,
};

/// A paragraph holding `inline`, keyed by `id`. `preview` overrides one
/// image atom's size while its resize handle is dragged, without touching
/// the document.
pub(crate) fn paragraph(
    inline: &InlineText,
    id: BlockId,
    placeholders: bool,
    preview: Option<ImagePreview>,
) -> Paragraph {
    let mut paragraph = Paragraph::default();
    for (range, mark, atom) in inline.pieces() {
        match atom {
            Some(InlineAtom::Image(image)) if placeholders => {
                paragraph.push(image_placeholder(image).marks(vec![(0..1, mark.clone())]))
            }
            Some(InlineAtom::Image(image)) => {
                let mut image = image.clone();
                if let Some(preview) = preview
                    && preview.block == id
                    && preview.offset == range.start
                {
                    image.width = Some(super::inline::pixels_length(preview.width));
                    image.height = preview.height.map(super::inline::pixels_length);
                }
                paragraph.push(InlineNode::image(image))
            }
            Some(InlineAtom::Custom(node)) => {
                // A wiki link is drawn underlined like any link, in the
                // wiki-link colour the view paints over it.
                let mut mark = mark.clone();
                if super::wiki_link::is_wiki_link(node) {
                    mark.underline = true;
                }
                let node = InlineNode::custom(node.clone());
                let len = node.text().len();
                paragraph.push(node.marks(vec![(0..len, mark)]));
            }
            None => {
                let text = &inline.text()[range];
                paragraph.push(
                    InlineNode::new(text.to_string()).marks(vec![(0..text.len(), mark.clone())]),
                );
            }
        }
    }
    paragraph.with_leaf_key(id.as_u64())
}

/// An image atom shown as its alt text, never loading the image. It is a
/// custom inline object without a renderer, which draws its text fallback and
/// stays one atomic caret and selection unit.
fn image_placeholder(image: &gpui_kit::base::text::editor_host::ImageNode) -> InlineNode {
    let label: gpui::SharedString = image
        .alt
        .clone()
        .filter(|alt| !alt.is_empty())
        .unwrap_or_else(|| "Image".into());
    InlineNode::custom(
        gpui_kit::base::text::MarkdownNode::new("image-placeholder", ())
            .text(label.clone())
            .accessibility_label(label),
    )
}

/// Project one block (and its subtree), uncached.
#[cfg(test)]
pub(crate) fn project_block(doc: &EditorDocument, id: BlockId) -> Option<BlockNode> {
    NodeCache::default().node(doc, id)
}

/// Per-node projection cache (design §7.3). Every block and table row is
/// cached under its id with the block revision it was built at; `touch`
/// bubbles revisions to ancestors, so an edit rebuilds only the path from
/// the edited leaf to its top-level block and reuses every other subtree
/// (sharing its retained `InlineState`s).
#[derive(Default)]
pub(crate) struct NodeCache {
    /// Present image atoms as text placeholders: nothing is resolved,
    /// decoded or loaded (`ImagePolicy::Placeholder`).
    pub(crate) placeholders: bool,
    nodes: HashMap<BlockId, (u64, BlockNode)>,
    rows: HashMap<BlockId, (u64, Vec<Paragraph>)>,
    /// Nodes and rows built (not reused), for the perf tests (D9).
    pub(crate) built: usize,
}

impl NodeCache {
    /// Drop entries of blocks that left the document, once the cache has
    /// grown well past the document (amortized O(1) per pass).
    pub(crate) fn collect_garbage(&mut self, doc: &EditorDocument) {
        if self.nodes.len() + self.rows.len() > 2 * doc.len() + 64 {
            self.nodes.retain(|id, _| doc.get(*id).is_some());
            self.rows.retain(|id, _| doc.get(*id).is_some());
        }
    }

    pub(crate) fn clear(&mut self) {
        self.nodes.clear();
        self.rows.clear();
    }

    pub(crate) fn node(&mut self, doc: &EditorDocument, id: BlockId) -> Option<BlockNode> {
        let revision = doc.block_revision(id);
        let node = match self.nodes.get(&id) {
            Some((rev, node)) if *rev == revision => node.clone(),
            _ => {
                let node = self.build(doc, id)?;
                self.built += 1;
                self.nodes.insert(id, (revision, node.clone()));
                node
            }
        };
        Some(node)
    }

    fn row(&mut self, doc: &EditorDocument, id: BlockId) -> Vec<Paragraph> {
        let revision = doc.block_revision(id);
        match self.rows.get(&id) {
            Some((rev, row)) if *rev == revision => row.clone(),
            _ => {
                self.built += 1;
                let row: Vec<Paragraph> = doc
                    .children(id)
                    .iter()
                    .map(|cell| match doc.inline(*cell) {
                        Some(inline) => paragraph(inline, *cell, self.placeholders, None),
                        None => paragraph(&InlineText::new(), *cell, self.placeholders, None),
                    })
                    .collect();
                self.rows.insert(id, (revision, row.clone()));
                row
            }
        }
    }

    /// Project `id` with one image atom's size overridden: the top-level
    /// block being resized is rebuilt, the rest of the tree comes from the
    /// cache. The preview is never stored in the cache.
    pub(crate) fn node_previewed(
        &mut self,
        doc: &EditorDocument,
        id: BlockId,
        preview: ImagePreview,
    ) -> Option<BlockNode> {
        self.build_inner(doc, id, Some(preview))
    }

    fn build(&mut self, doc: &EditorDocument, id: BlockId) -> Option<BlockNode> {
        self.build_inner(doc, id, None)
    }

    fn build_inner(
        &mut self,
        doc: &EditorDocument,
        id: BlockId,
        preview: Option<ImagePreview>,
    ) -> Option<BlockNode> {
        let entry = doc.get(id)?;
        let children = |this: &mut Self| -> Vec<BlockNode> {
            doc.children(id)
                .iter()
                .filter_map(|child| match preview {
                    // Only the branch down to the resized image is rebuilt;
                    // siblings stay cached.
                    Some(preview) if doc.path(preview.block).contains(child) => {
                        this.build_inner(doc, *child, Some(preview))
                    }
                    _ => this.node(doc, *child),
                })
                .collect()
        };
        let inline = || match &entry.content {
            BlockContent::Inline(inline) => paragraph(inline, id, self.placeholders, preview),
            _ => paragraph(&InlineText::new(), id, self.placeholders, preview),
        };
        Some(match &entry.kind {
            BlockKindData::Root => BlockNode::Root {
                children: children(self),
                align: None,
                indent: false,
                span: None,
            },
            BlockKindData::Paragraph => BlockNode::Paragraph(inline()),
            BlockKindData::Heading { level } => BlockNode::Heading {
                level: *level,
                children: inline(),
                span: None,
            },
            BlockKindData::Blockquote => BlockNode::Blockquote {
                children: children(self),
                span: None,
            },
            BlockKindData::Callout { callout } => {
                // A top-level callout is drawn by the view, which adds the
                // header row around this quote. One nested in a list or a
                // quote has no room for a header, so it shows its marker
                // line as the first line of the quote instead.
                let inner = children(self);
                let nodes = match doc.parent(id) == Some(doc.root) {
                    true => inner,
                    false => {
                        let marker = paragraph(
                            &InlineText::plain(callout.raw(), TextMark::default()),
                            id,
                            self.placeholders,
                            None,
                        );
                        let mut nodes = vec![BlockNode::Paragraph(marker)];
                        nodes.extend(inner);
                        nodes
                    }
                };
                BlockNode::Blockquote {
                    children: nodes,
                    span: None,
                }
            }
            BlockKindData::List { ordered, start } => BlockNode::List {
                children: children(self),
                ordered: *ordered,
                start: *start,
                span: None,
            },
            BlockKindData::ListItem { checked, spread } => BlockNode::ListItem {
                children: children(self),
                spread: *spread,
                checked: *checked,
                // Task toggles are the editor's own; no source marker span.
                task_marker: None,
                span: None,
            },
            BlockKindData::CodeBlock { lang, meta } => {
                let code = match &entry.content {
                    BlockContent::Plain(code) => code.clone(),
                    _ => String::new(),
                };
                // The quickshell marker rides in the language: it is not a
                // grammar, so the painter sees it and the block is not
                // highlighted.
                let lang = lang.as_deref().and_then(|lang| {
                    if lang == crate::language::QUICKSHELL {
                        Some(gpui::SharedString::from(lang))
                    } else {
                        super::language::render_token(lang)
                    }
                });
                let code = CodeBlock::new(code.into(), lang, None::<Span>)
                    .with_meta(meta.clone())
                    .with_leaf_key(id.as_u64());
                BlockNode::CodeBlock(code)
            }
            BlockKindData::Table { aligns, widths } => {
                let mut table = Table::new(
                    doc.children(id)
                        .iter()
                        .map(|row| self.row(doc, *row))
                        .collect(),
                    aligns.clone(),
                );
                table.set_column_widths(
                    &widths.iter().map(|width| width.map(px)).collect::<Vec<_>>(),
                );
                BlockNode::Table(table)
            }
            BlockKindData::TableRow | BlockKindData::TableCell => return None,
            BlockKindData::HorizontalRule => BlockNode::HorizontalRule { span: None },
            BlockKindData::Break { html } => BlockNode::Break {
                html: *html,
                span: None,
            },
            BlockKindData::Custom => match &entry.content {
                BlockContent::Atom(AtomData::Custom(node)) => BlockNode::Custom {
                    node: node.clone(),
                    state: BlockState::default(),
                },
                _ => BlockNode::Unknown,
            },
            BlockKindData::Definition {
                identifier,
                url,
                title,
            } => BlockNode::Definition {
                identifier: identifier.clone(),
                url: url.clone(),
                title: title.clone(),
                span: None,
            },
            BlockKindData::Unknown => BlockNode::Unknown,
        })
    }
}
