//! Core media viewer state: construction, tab accessors, test probes, view reset, and
//! the shared playback tick.

use super::*;

impl MediaView {
    /// A viewer whose image saves go through `service` for remote mirror paths.
    pub(crate) fn new_with_service(
        path: PathBuf,
        service: Arc<crate::file_service::FileService>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let brightness = cx.new(|_| {
            SliderState::new()
                .min(-100.0)
                .max(100.0)
                .step(1.0)
                .default_value(0.0)
        });
        let contrast = cx.new(|_| {
            SliderState::new()
                .min(-100.0)
                .max(100.0)
                .step(1.0)
                .default_value(0.0)
        });
        let saturation = cx.new(|_| {
            SliderState::new()
                .min(-100.0)
                .max(100.0)
                .step(1.0)
                .default_value(0.0)
        });
        let brightness_sub = cx.subscribe(
            &brightness,
            |view: &mut MediaView, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    view.set_adjustment(AdjustmentField::Brightness, value.end(), cx);
                }
            },
        );
        let contrast_sub = cx.subscribe(
            &contrast,
            |view: &mut MediaView, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    view.set_adjustment(AdjustmentField::Contrast, value.end(), cx);
                }
            },
        );
        let saturation_sub = cx.subscribe(
            &saturation,
            |view: &mut MediaView, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    view.set_adjustment(AdjustmentField::Saturation, value.end(), cx);
                }
            },
        );
        let volume_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(DEFAULT_VOLUME)
        });
        let volume_sub = cx.subscribe(
            &volume_slider,
            |view: &mut MediaView, _, event: &SliderEvent, cx| match event {
                SliderEvent::Change(value) => view.set_volume(value.end(), false, cx),
                SliderEvent::Release(value) => view.set_volume(value.end(), true, cx),
            },
        );
        let mut view = Self {
            path,
            service,
            id: cx.entity_id(),
            preview: true,
            focus: cx.focus_handle(),
            content: Content::Loading(SharedString::from("Opening…")),
            image: ImageState {
                viewport: Rc::new(Cell::new(None)),
                image_rect: Rc::new(Cell::new(None)),
                pixelated: Rc::new(RefCell::new(None)),
                fit: true,
                zoom: 1.0,
                pan: point(px(0.0), px(0.0)),
                drag: None,
                crop_mode: false,
                crop_drag: None,
                show_adjust: false,
                sliders: AdjustmentSliders {
                    brightness,
                    contrast,
                    saturation,
                    _subscriptions: vec![brightness_sub, contrast_sub, saturation_sub],
                },
            },
            audio: AudioState {
                volume: DEFAULT_VOLUME,
                volume_slider,
                _volume_subscription: volume_sub,
            },
            video: VideoState {
                timeline_bounds: Rc::new(Cell::new(None)),
                trim_drag: None,
            },
            busy: None,
            error: None,
            notice: None,
            revision: 0,
            tick_running: false,
            tick_gen: 0,
        };
        match media_kind(&view.path) {
            Some(MediaKind::Image) => view.begin_image_load(window, cx),
            Some(MediaKind::Svg) => view.begin_svg_load(window, cx),
            Some(MediaKind::Video) => view.begin_video_probe(window, cx),
            Some(MediaKind::Audio) => view.begin_audio_probe(window, cx),
            None => {
                view.content = Content::Failed(SharedString::from("Unsupported media format"));
            }
        }
        view
    }

    /// The file's name, the tab's title.
    pub(crate) fn name(&self) -> SharedString {
        self.path
            .file_name()
            .map(|name| SharedString::from(name.to_string_lossy().into_owned()))
            .unwrap_or_else(|| SharedString::from("Media"))
    }

    /// The focus handle the keyboard follows.
    pub(crate) fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// Whether the file sits in a preview tab.
    pub(crate) fn is_preview(&self) -> bool {
        self.preview
    }

    /// Follow the file to its new path after a rename or move in the tree.
    pub(crate) fn relocate(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.path == path {
            return;
        }
        self.path = path;
        self.error = None;
        cx.notify();
    }

    /// The file was deleted from disk while open.
    pub(crate) fn note_deleted(&mut self, cx: &mut Context<Self>) {
        self.error = Some(SharedString::from(format!(
            "{} was deleted from disk",
            self.name()
        )));
        cx.notify();
    }

    /// Whether this tab holds an audio file.
    pub(crate) fn is_audio(&self) -> bool {
        matches!(media_kind(&self.path), Some(MediaKind::Audio))
    }

    /// Whether the image holds edits that are not on disk.
    pub(crate) fn is_dirty(&self) -> bool {
        matches!(&self.content, Content::Image(doc) if doc.is_dirty())
    }

    /// Keep the file's tab: the next file opened gets a tab of its own.
    pub(crate) fn pin(&mut self, cx: &mut Context<Self>) {
        if !self.preview {
            return;
        }
        self.preview = false;
        cx.notify();
    }

    pub(super) fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    #[cfg(test)]
    pub(crate) fn test_image_ready(&self) -> bool {
        matches!(&self.content, Content::Image(doc) if doc.texture.is_some())
    }

    #[cfg(test)]
    pub(crate) fn test_image_dimensions(&self) -> Option<(u32, u32)> {
        match &self.content {
            Content::Image(doc) => Some(doc.size()),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_image_rect(&self) -> Option<Bounds<Pixels>> {
        self.image.image_rect.get()
    }

    #[cfg(test)]
    pub(crate) fn test_image_fit(&self) -> bool {
        self.image.fit
    }

    #[cfg(test)]
    pub(crate) fn test_image_pan(&self) -> Point<Pixels> {
        self.image.pan
    }

    #[cfg(test)]
    pub(crate) fn test_image_pixelated(&self) -> bool {
        self.image.pixelated.borrow().is_some()
    }

    #[cfg(test)]
    pub(crate) fn test_busy(&self) -> bool {
        self.busy.is_some()
    }

    #[cfg(test)]
    pub(crate) fn test_video_ready(&self) -> bool {
        matches!(&self.content, Content::Video(doc) if doc.frame.is_some())
    }

    #[cfg(test)]
    pub(crate) fn test_video_audio_active(&self) -> bool {
        matches!(&self.content, Content::Video(doc) if doc.audio.is_some())
    }

    #[cfg(test)]
    pub(crate) fn test_video_has_audio(&self) -> Option<bool> {
        match &self.content {
            Content::Video(doc) => Some(doc.meta.has_audio),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_timeline_bounds(&self) -> Option<Bounds<Pixels>> {
        self.video.timeline_bounds.get()
    }

    #[cfg(test)]
    pub(crate) fn test_play_clip(&mut self, cx: &mut Context<Self>) {
        self.play_video_clip(cx);
    }

    #[cfg(test)]
    pub(crate) fn test_reset_clip(&mut self, cx: &mut Context<Self>) {
        self.video_reset_clip(cx);
    }

    #[cfg(test)]
    pub(crate) fn test_video_clip(&self) -> Option<(f64, f64)> {
        match &self.content {
            Content::Video(doc) => Some((doc.clip_in, doc.clip_out)),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_video_stop_at(&self) -> Option<Option<f64>> {
        match &self.content {
            Content::Video(doc) => Some(doc.stop_at),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_audio_ready(&self) -> bool {
        matches!(&self.content, Content::Audio(_))
    }

    #[cfg(test)]
    pub(crate) fn test_audio_playing(&self) -> bool {
        matches!(&self.content, Content::Audio(doc) if doc.playing)
    }

    #[cfg(test)]
    pub(crate) fn test_audio_position(&self) -> Option<f64> {
        match &self.content {
            Content::Audio(doc) => Some(doc.position),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_volume(&self) -> f32 {
        self.audio.volume
    }

    #[cfg(test)]
    pub(crate) fn test_video_playing(&self) -> bool {
        matches!(&self.content, Content::Video(doc) if doc.playing)
    }

    #[cfg(test)]
    pub(crate) fn test_video_position(&self) -> Option<f64> {
        match &self.content {
            Content::Video(doc) => Some(doc.position),
            _ => None,
        }
    }

    pub(super) fn mark_edited(&mut self, cx: &mut Context<Self>) {
        if self.preview {
            self.preview = false;
            cx.emit(MediaViewEvent::Edited);
        }
    }

    pub(super) fn reset_view_state(&mut self) {
        self.image.fit = true;
        self.image.zoom = 1.0;
        self.image.pan = point(px(0.0), px(0.0));
        self.image.drag = None;
        self.image.crop_mode = false;
        self.image.crop_drag = None;
        self.image.show_adjust = false;
        self.video.trim_drag = None;
        self.video.timeline_bounds.set(None);
        *self.image.pixelated.borrow_mut() = None;
        self.busy = None;
        self.error = None;
        self.notice = None;
        self.tick_running = false;
        self.tick_gen = self.tick_gen.wrapping_add(1);
    }

    // ---------------------------------------------------------------------
    // Video loading and playback

    pub(super) fn ensure_tick(&mut self, cx: &mut Context<Self>) {
        self.tick_running = true;
        self.tick_gen = self.tick_gen.wrapping_add(1);
        let generation = self.tick_gen;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor().timer(FRAME_TICK).await;
                let keep = weak
                    .update(cx, |view, cx| view.playback_tick(generation, cx))
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn playback_tick(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        match &self.content {
            Content::Video(_) => self.video_tick(generation, cx),
            Content::Audio(_) => self.audio_tick(generation, cx),
            _ => {
                self.tick_running = false;
                false
            }
        }
    }
}
