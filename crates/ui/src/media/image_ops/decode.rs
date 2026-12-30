//! SVG and raster loading, plus reverting an edited image by reloading it.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn begin_svg_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.reset_view_state();
        self.content = Content::Loading(SharedString::from("Rendering SVG…"));
        let path = self.path.clone();
        cx.spawn_in(window, async move |view, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move {
                    svg::render(&path).map(|rendered| {
                        let source = Arc::new(rendered.image);
                        let texture = image_doc::texture((*source).clone());
                        (source, rendered.intrinsic, texture)
                    })
                })
                .await;
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    if view.revision == revision {
                        view.svg_loaded(rendered, window, cx);
                    }
                })
                .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(in crate::media) fn svg_loaded(
        &mut self,
        rendered: SvgRender,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_view_state();
        match rendered {
            Ok((source, intrinsic, texture)) => {
                self.content = Content::Image(ImageDoc {
                    source,
                    format: None,
                    vector_size: Some(intrinsic),
                    preview_base: None,
                    texture: Some(texture),
                    adjustments: Adjustments::default(),
                    source_dirty: false,
                    saving: false,
                    preview_rev: 0,
                    loaded_stamp: None,
                    crop: None,
                });
                self.set_sliders(0.0, window, cx);
            }
            Err(error) => {
                self.content = Content::Failed(SharedString::from(error));
            }
        }
        cx.notify();
    }

    pub(in crate::media) fn begin_image_load(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.reset_view_state();
        self.content = Content::Loading(SharedString::from("Opening image…"));
        let path = self.path.clone();
        cx.spawn_in(window, async move |view, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { image_doc::load_image(&path) })
                .await;
            cx.update(|window, cx| {
                view.update(cx, |view, cx| {
                    if view.revision == revision {
                        view.image_loaded(loaded, window, cx);
                    }
                })
                .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(in crate::media) fn image_loaded(
        &mut self,
        loaded: Result<LoadedImage, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_view_state();
        match loaded {
            Ok(LoadedImage {
                image: None,
                animated: true,
                ..
            }) => {
                self.content = Content::ReadOnly(ReadOnlyKind::Animated);
            }
            Ok(LoadedImage {
                image: Some(source),
                format,
                preview_base,
                texture,
                ..
            }) => {
                let stamp = stamp_of(&self.path);
                self.content = Content::Image(ImageDoc {
                    source,
                    format: Some(format),
                    vector_size: None,
                    preview_base,
                    texture,
                    adjustments: Adjustments::default(),
                    source_dirty: false,
                    saving: false,
                    preview_rev: 0,
                    loaded_stamp: stamp,
                    crop: None,
                });
                self.set_sliders(0.0, window, cx);
            }
            Ok(_) => {
                self.content =
                    Content::Failed(SharedString::from("The image file held no picture"));
            }
            Err(error) => {
                self.content = Content::Failed(SharedString::from(error));
            }
        }
        cx.notify();
    }

    pub(in crate::media) fn revert_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Content::Image(doc) = &self.content
            && (doc.saving || !doc.is_raster())
        {
            return;
        }
        self.begin_image_load(window, cx);
    }
}
