//! Image insertion and resize.

use super::*;

impl BlockEditorState {
    /// The image atom the selection covers whole, whether it is alone in
    /// its leaf or sits beside text and other images.
    pub(crate) fn selected_image(&self) -> Option<(BlockId, usize)> {
        let BlockSelection::Text { anchor, head } = &self.model.selection else {
            return None;
        };
        if anchor.block != head.block {
            return None;
        }
        let offset = anchor.offset.min(head.offset);
        if anchor.offset.abs_diff(head.offset) != ATOM_LEN {
            return None;
        }
        let inline = self.model.doc.inline(anchor.block)?;
        matches!(inline.atom_at(offset), Some(InlineAtom::Image(_)))
            .then_some((anchor.block, offset))
    }

    /// The image atom's painted box: the flow reports each image as its own
    /// piece, so mixed paragraphs still point at the image itself.
    pub(crate) fn image_box(&self, block: BlockId, offset: usize) -> Option<Bounds<Pixels>> {
        let frame = self.frame.borrow();
        let leaf = frame.leaf(block)?;
        leaf.atom_bounds(offset..offset + ATOM_LEN)
    }

    /// The selected image's box and its resize handle, if it has both.
    pub(crate) fn selected_image_handle(
        &self,
    ) -> Option<(BlockId, usize, Bounds<Pixels>, Bounds<Pixels>)> {
        let (block, offset) = self.selected_image()?;
        let image = self.image_box(block, offset)?;
        Some((block, offset, image, image_handle(image)))
    }

    /// Whether `at` is on the selected image's resize handle.
    pub(crate) fn image_handle_at(&self, at: Point<Pixels>) -> bool {
        self.selected_image_handle()
            .is_some_and(|(_, _, _, handle)| handle.dilate(px(4.)).contains(&at))
    }

    /// Mouse-down on the resize handle: start a preview drag. Returns
    /// whether the press was one.
    pub(crate) fn begin_image_resize(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.readonly {
            return false;
        }
        let Some((block, offset, image, handle)) = self.selected_image_handle() else {
            return false;
        };
        if !handle.dilate(px(4.)).contains(&at) {
            return false;
        }
        let start_width = image.size.width.max(px(1.));
        let height_ratio = self
            .model
            .doc
            .inline(block)
            .and_then(|inline| inline.atom_at(offset))
            .and_then(|atom| match atom {
                InlineAtom::Image(image) => image
                    .height
                    .as_ref()
                    .and_then(crate::inline::absolute_pixels),
                _ => None,
            })
            .map(|height| f32::from(height) / f32::from(start_width));
        self.image_resize = Some(ImageResize {
            block,
            offset,
            pointer_x: at.x,
            start_width,
            width: start_width,
            height_ratio,
        });
        self.pointer_resize = true;
        cx.notify();
        true
    }

    /// Mouse-move during an image drag: widen or narrow the preview.
    /// Returns whether a drag is in progress.
    pub(crate) fn image_resize_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(mut resize) = self.image_resize else {
            return false;
        };
        let max = self
            .frame
            .borrow()
            .content
            .map_or(px(4096.), |content| content.size.width.max(px(48.)));
        let width = (resize.start_width + (at.x - resize.pointer_x)).clamp(px(24.), max);
        if (width - resize.width).abs() >= px(0.5) {
            resize.width = width;
            self.image_resize = Some(resize);
            cx.notify();
        }
        true
    }

    /// Mouse-up: commit the previewed width as one undo step.
    pub(crate) fn finish_image_resize(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(resize) = self.image_resize.take() else {
            return false;
        };
        self.pointer_resize = false;
        cx.notify();
        if (resize.width - resize.start_width).abs() < px(0.5) {
            return false;
        }
        let width = resize.width;
        let height_ratio = resize.height_ratio;
        self.edit(
            EditOrigin::Command("resize_image"),
            |model| {
                let inline = model
                    .doc
                    .inline(resize.block)
                    .ok_or(CommandError::Unsupported("image resize"))?;
                let marks = inline
                    .atom_marks(resize.offset)
                    .cloned()
                    .ok_or(CommandError::Unsupported("image resize"))?;
                let Some(InlineAtom::Image(image)) = inline.atom_at(resize.offset) else {
                    return Err(CommandError::Unsupported("image resize"));
                };
                let mut image = image.clone();
                image.width = Some(crate::inline::pixels_length(width));
                if let Some(ratio) = height_ratio {
                    image.height = Some(crate::inline::pixels_length(px(f32::from(width) * ratio)));
                }
                let insert = InlineText::atom(InlineAtom::Image(image), marks);
                model
                    .transact(EditOrigin::Command("resize_image"), |tx| {
                        tx.replace_text(
                            resize.block,
                            resize.offset..resize.offset + ATOM_LEN,
                            insert,
                        )?;
                        Ok(None)
                    })
                    .map(|_| ())
            },
            cx,
        );
        true
    }

    /// Insert an inline image at the caret or selection, one undo step. The
    /// host owns the file: `uri` is the already-stored location relative to
    /// the note (for a project note, the copied file under `assets/`). The
    /// image is inserted as its Markdown atom (`![alt](uri)`), so the note
    /// stays plain Markdown.
    pub fn insert_image(&mut self, uri: &str, alt: &str, cx: &mut Context<Self>) -> bool {
        self.insert_images(&[(uri.to_owned(), alt.to_owned())], cx)
    }

    /// Insert several images at once: each becomes its own paragraph, in one
    /// undo step, in the order given.
    pub fn insert_images(&mut self, images: &[(String, String)], cx: &mut Context<Self>) -> bool {
        if self.readonly || images.is_empty() {
            return false;
        }
        self.end_composition();
        self.commit_fence_edit(cx);
        let markdown = images
            .iter()
            .map(|(uri, alt)| image_markdown(uri, alt))
            .collect::<Vec<_>>()
            .join("\n");
        let revision = self.model.revision();
        let _ = self.model.paste_inline_markdown(&markdown);
        if self.model.revision() != revision {
            self.after_edit(EditOrigin::Command("insert_image"), cx);
            true
        } else {
            cx.notify();
            false
        }
    }

    /// Ask the host to pick image files (Insert > Image…). The host stores
    /// them under the project's `assets/` and calls [`Self::insert_images`].
    pub fn request_insert_image(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        self.end_composition();
        self.context_menu = None;
        cx.emit(BlockEditorEvent::InsertImageRequested);
        cx.notify();
    }
}

pub(crate) fn image_handle(image: Bounds<Pixels>) -> Bounds<Pixels> {
    let side = px(10.);
    Bounds::new(
        point(image.right() - side / 2., image.bottom() - side / 2.),
        size(side, side),
    )
}

/// The Markdown atom for an inserted image: alt text with brackets escaped,
/// destination escaped by the serializer's shared writer.
fn image_markdown(uri: &str, alt: &str) -> String {
    let alt = alt
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    format!(
        "![{alt}]({})",
        crate::markdown_source::markdown_destination(uri)
    )
}
