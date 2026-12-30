//! Projection of the editing model into the shared renderer's `BlockNode`s
//! (design §7.3, D3).
//!
//! Each top-level block is projected directly into `BlockNode`s
//! (`direct.rs`), so the editor renders through the same renderer as
//! `TextView`. Every text leaf's `InlineState` is tagged with its `BlockId` as the
//! `editor_key`, which is how the renderer reports layouts back (the seam
//! in `text::editor_seam`). A top-level block is re-projected only when its
//! per-block revision changes, so one keystroke re-projects one block.

use std::{collections::HashMap, ops::Range, rc::Rc};

use super::{
    callout::Callout,
    direct::NodeCache,
    document::{BlockContent, EditorDocument},
    id::BlockId,
    inline::InlineAtom,
    kind::BlockKindData,
};
use gpui::Pixels;
use gpui_kit::base::text::editor_host::BlockNode;

/// One image atom drawn at a size that is not (yet) in the document: a
/// resize handle drag, committed on release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ImagePreview {
    pub(crate) block: BlockId,
    /// Byte offset of the atom in its leaf.
    pub(crate) offset: usize,
    pub(crate) width: Pixels,
    pub(crate) height: Option<Pixels>,
}

/// One projected top-level block.
pub(crate) struct ProjectedBlock {
    pub(crate) id: BlockId,
    revision: u64,
    pub(crate) nodes: Vec<BlockNode>,
    /// The callout marker of a top-level callout, which the view draws its
    /// header row from.
    pub(crate) callout: Option<Callout>,
}

/// Geometry facts the frame needs about a caret leaf.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LeafInfo {
    pub(crate) block: BlockId,
    /// Caret offsets are 0/1 (code blocks in the spike).
    pub(crate) atomic: bool,
    /// Model text length (bytes); for atomic leaves the rendered text length.
    pub(crate) len: usize,
}

#[derive(Default)]
pub(crate) struct Snapshot {
    pub(crate) blocks: Vec<Rc<ProjectedBlock>>,
    /// Leaves that have a rendered text layout, in document order.
    pub(crate) leaves: Rc<Vec<LeafInfo>>,
    /// Tables and their keyed cells, for node selection (no caret in cells).
    pub(crate) tables: Rc<Vec<(BlockId, Vec<BlockId>)>>,
    /// Leaves holding a wiki-link atom, with the atom's byte range: the view
    /// paints those ranges in the wiki-link colour.
    pub(crate) wiki_links: Rc<Vec<(BlockId, Vec<Range<usize>>)>>,
}

#[derive(Default)]
pub(crate) struct ProjectionCache {
    revision: Option<u64>,
    /// The image preview (if any) the cached snapshot was built with.
    preview: Option<ImagePreview>,
    snapshot: Rc<Snapshot>,
    by_id: HashMap<BlockId, Rc<ProjectedBlock>>,
    pub(crate) nodes: NodeCache,
    /// `cfg(test)`-checked perf counter (D9): snapshot rebuilds.
    pub(crate) rebuilds: usize,
}

impl ProjectionCache {
    pub(crate) fn snapshot(
        &mut self,
        doc: &EditorDocument,
        preview: Option<ImagePreview>,
    ) -> Rc<Snapshot> {
        if self.revision == Some(doc.revision) && self.preview == preview {
            return self.snapshot.clone();
        }
        self.rebuilds += 1;
        let top = doc.children(doc.root);
        let mut blocks = Vec::with_capacity(top.len());
        let mut by_id = HashMap::with_capacity(top.len());
        for id in top {
            let revision = doc.block_revision(*id);
            if let Some(preview) = preview
                && doc.path(preview.block).contains(id)
            {
                // The resized image's branch is rebuilt around the preview;
                // it is not stored, so the release tree comes from the cache.
                blocks.push(Rc::new(ProjectedBlock {
                    id: *id,
                    revision,
                    nodes: self
                        .nodes
                        .node_previewed(doc, *id, preview)
                        .into_iter()
                        .collect(),
                    callout: callout_of(doc, *id),
                }));
                continue;
            }
            let block = match self.by_id.get(id) {
                Some(prev) if prev.revision == revision => prev.clone(),
                _ => Rc::new(ProjectedBlock {
                    id: *id,
                    revision,
                    nodes: self.nodes.node(doc, *id).into_iter().collect(),
                    callout: callout_of(doc, *id),
                }),
            };
            by_id.insert(*id, block.clone());
            blocks.push(block);
        }
        self.nodes.collect_garbage(doc);
        let leaves = doc
            .leaves()
            .iter()
            .filter_map(|id| leaf_info(doc, *id))
            .collect();
        let mut tables: Vec<(BlockId, Vec<BlockId>)> = Vec::new();
        for id in doc.leaves() {
            if doc.kind(*id) != Some(&BlockKindData::TableCell) {
                continue;
            }
            let Some(table) = doc
                .path(*id)
                .into_iter()
                .rev()
                .find(|b| matches!(doc.kind(*b), Some(BlockKindData::Table { .. })))
            else {
                continue;
            };
            match tables.last_mut() {
                Some((last, cells)) if *last == table => cells.push(*id),
                _ => tables.push((table, vec![*id])),
            }
        }
        let wiki_links = doc
            .leaves()
            .iter()
            .filter_map(|id| {
                let inline = doc.inline(*id)?;
                let ranges: Vec<Range<usize>> = inline
                    .pieces()
                    .filter_map(|(range, _, atom)| match atom {
                        Some(InlineAtom::Custom(node)) if super::wiki_link::is_wiki_link(node) => {
                            Some(range)
                        }
                        _ => None,
                    })
                    .collect();
                (!ranges.is_empty()).then_some((*id, ranges))
            })
            .collect();
        self.by_id = by_id;
        self.snapshot = Rc::new(Snapshot {
            blocks,
            leaves: Rc::new(leaves),
            tables: Rc::new(tables),
            wiki_links: Rc::new(wiki_links),
        });
        self.revision = Some(doc.revision);
        self.preview = preview;
        self.snapshot.clone()
    }

    /// Whether images are projected as placeholders; a change drops the cache.
    pub(crate) fn set_placeholders(&mut self, placeholders: bool) {
        if self.nodes.placeholders != placeholders {
            self.invalidate();
            self.nodes.placeholders = placeholders;
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.revision = None;
        self.preview = None;
        self.by_id.clear();
        self.nodes.clear();
    }

    /// Nodes and table rows built rather than reused (D9).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn built(&self) -> usize {
        self.nodes.built
    }
}

/// The callout marker of a top-level callout block.
fn callout_of(doc: &EditorDocument, id: BlockId) -> Option<Callout> {
    match doc.kind(id) {
        Some(BlockKindData::Callout { callout }) => Some(callout.clone()),
        _ => None,
    }
}

fn leaf_info(doc: &EditorDocument, id: BlockId) -> Option<LeafInfo> {
    let entry = doc.get(id)?;
    match &entry.content {
        BlockContent::Inline(inline) => Some(LeafInfo {
            block: id,
            atomic: false,
            len: inline.len(),
        }),
        BlockContent::Plain(code) => Some(LeafInfo {
            block: id,
            atomic: false,
            len: code.len(),
        }),
        _ => None,
    }
}
