//! The media viewer tab: images with light editing, SVG previews, audio playback and
//! video playback/trimming.
//!
//! Raster images are decoded in-process. Rotation, flips and crops change the working
//! source; brightness, contrast and saturation are non-destructive until Save. SVG files
//! are rasterized in-process for the same zoom and pan viewport. Audio is played by
//! `ffplay` and video frames are decoded by `ffmpeg`; probe, frame export and clip export
//! run as short background jobs. Image edits are explicit: nothing is written to disk
//! until the user saves.

mod audio;
mod audio_ops;
mod image_doc;
mod image_ops;
mod input;
mod paint;
mod render;
mod state;
mod svg;
mod video;
mod video_ops;

use paint::*;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BorderStyle, Bounds, ClickEvent, Context, Corners, Div, Entity, EntityId,
    EventEmitter, FocusHandle, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Point, Render, RenderImage, ScrollDelta, ScrollEvent,
    SharedString, Subscription, Window, canvas, div, img, point, px, quad, size,
};

use crate::primitives;
use crate::stamp::stamp_of;
use crate::theme::{self, color};

use audio::{AudioMeta, Playback, PlaybackStatus};
use image_doc::{
    Adjustments, LoadedImage, NormalizedRect, crop, flip_horizontal, flip_vertical, rotate_ccw,
    rotate_cw,
};
use video::{FrameStream, VideoMeta};

/// Image extensions the media tab opens.
const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico", "avif", "pnm", "pbm", "pgm",
    "ppm", "pam", "qoi", "tga", "hdr", "exr", "ff",
];

/// Video extensions the media tab opens (decoding is up to the installed ffmpeg).
const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "ogv", "mpg", "mpeg", "3gp", "flv", "wmv",
];

/// Audio extensions the media tab opens (decoding is up to the installed ffmpeg).
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "wav", "flac", "ogg", "oga", "opus", "m4a", "aac", "wma", "aiff", "aif", "amr",
];

/// How the viewer presents a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Image,
    Svg,
    Video,
    Audio,
}

/// The media kind of `path`, when the viewer owns its extension.
pub(crate) fn media_kind(path: &Path) -> Option<MediaKind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Image)
    } else if extension == "svg" {
        Some(MediaKind::Svg)
    } else if VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Video)
    } else if AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        Some(MediaKind::Audio)
    } else {
        None
    }
}

/// Whether `path` opens in the media viewer rather than the text editor.
pub(crate) fn is_media_file(path: &Path) -> bool {
    media_kind(path).is_some()
}

/// What a media tab tells the workspace.
pub(crate) enum MediaViewEvent {
    /// The image changed: its tab is no longer a preview tab.
    Edited,
}

impl EventEmitter<MediaViewEvent> for MediaView {}

/// Largest zoom as a scale relative to the image's pixels. The smallest scale is
/// resolved per image: fit for large images, actual pixels for small ones.
const MAX_ZOOM: f32 = 64.0;
const ZOOM_STEP: f32 = 1.25;
/// When zooming out within this factor of the minimum, snap to that boundary instead of
/// stopping a few percent above it.
const ZOOM_SNAP_RATIO: f32 = 1.1;
/// How far an arrow key moves a zoomed image.
const PAN_STEP: f32 = 36.0;
/// How often the playback tick drains decoded frames.
const FRAME_TICK: Duration = Duration::from_millis(33);
/// How many decoded frames one tick consumes before redrawing.
const FRAMES_PER_TICK: usize = 8;
/// The seek step for the skip buttons and Left/Right.
const SEEK_STEP: f64 = 5.0;
/// Timeline height.
const TIMELINE_HEIGHT: f32 = 24.0;
/// How close to a clip handle a press grabs the handle instead of scrubbing.
const TRIM_HANDLE_HIT_WIDTH: f32 = 7.0;
/// The shortest clip the editor exports, and the gap it keeps between its handles.
const MIN_CLIP_SECONDS: f64 = 0.05;
/// Default playback volume, in percent.
const DEFAULT_VOLUME: f32 = 80.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadOnlyKind {
    Animated,
}

struct ImageDoc {
    source: Arc<image::RgbaImage>,
    /// The raster format the file holds and the editor writes back; `None` for an SVG,
    /// which is rendered for viewing only.
    format: Option<image::ImageFormat>,
    /// The SVG document's own size, when this is a vector preview.
    vector_size: Option<(f32, f32)>,
    /// The downscaled source the adjustment preview is built from.
    preview_base: Option<Arc<image::RgbaImage>>,
    /// The adjusted preview texture currently on screen.
    texture: Option<Arc<RenderImage>>,
    adjustments: Adjustments,
    /// Whether an orientation or crop edit changed the working source.
    source_dirty: bool,
    saving: bool,
    preview_rev: u64,
    loaded_stamp: Option<crate::stamp::Stamp>,
    /// The pending crop rectangle after a drag.
    crop: Option<NormalizedRect>,
}

impl ImageDoc {
    fn is_dirty(&self) -> bool {
        self.source_dirty || !self.adjustments.is_identity()
    }

    fn is_raster(&self) -> bool {
        self.format.is_some()
    }

    fn size(&self) -> (u32, u32) {
        self.source.dimensions()
    }
}

struct AudioDoc {
    meta: AudioMeta,
    position: f64,
    playing: bool,
    playback: Option<Playback>,
    /// Where the timeline thumb sits while the pointer drags it.
    scrub: Option<f64>,
    scrubbing: bool,
    resume_after_scrub: bool,
}

impl AudioDoc {
    fn new(meta: AudioMeta) -> Self {
        Self {
            meta,
            position: 0.0,
            playing: false,
            playback: None,
            scrub: None,
            scrubbing: false,
            resume_after_scrub: false,
        }
    }
}

struct VideoDoc {
    meta: VideoMeta,
    position: f64,
    playing: bool,
    frame: Option<Arc<RenderImage>>,
    stream: Option<FrameStream>,
    stream_frames_seen: u64,
    /// The `ffplay` process playing the audio stream, when the file has one.
    audio: Option<Playback>,
    /// Where playback stops when previewing the clip selection.
    stop_at: Option<f64>,
    clip_in: f64,
    clip_out: f64,
    /// Where the timeline thumb sits while the pointer drags it.
    scrub: Option<f64>,
    scrubbing: bool,
    resume_after_scrub: bool,
    frame_request: u64,
}

impl VideoDoc {
    fn new(meta: VideoMeta) -> Self {
        let duration = meta.duration.max(0.0);
        Self {
            meta,
            position: 0.0,
            playing: false,
            frame: None,
            stream: None,
            stream_frames_seen: 0,
            audio: None,
            stop_at: None,
            clip_in: 0.0,
            clip_out: duration,
            scrub: None,
            scrubbing: false,
            resume_after_scrub: false,
            frame_request: 0,
        }
    }
}

enum Content {
    Loading(SharedString),
    Image(ImageDoc),
    ReadOnly(ReadOnlyKind),
    Video(VideoDoc),
    Audio(AudioDoc),
    Failed(SharedString),
}

struct AdjustmentSliders {
    brightness: Entity<SliderState>,
    contrast: Entity<SliderState>,
    saturation: Entity<SliderState>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy)]
enum AdjustmentField {
    Brightness,
    Contrast,
    Saturation,
}

#[derive(Clone, Copy)]
enum ImageEdit {
    RotateCcw,
    RotateCw,
    FlipHorizontal,
    FlipVertical,
    Crop(NormalizedRect),
}

impl ImageEdit {
    fn label(self) -> &'static str {
        match self {
            Self::RotateCcw | Self::RotateCw => "Rotating…",
            Self::FlipHorizontal | Self::FlipVertical => "Flipping…",
            Self::Crop(_) => "Cropping…",
        }
    }

    fn apply(self, source: &image::RgbaImage) -> Option<image::RgbaImage> {
        match self {
            Self::RotateCcw => Some(rotate_ccw(source)),
            Self::RotateCw => Some(rotate_cw(source)),
            Self::FlipHorizontal => Some(flip_horizontal(source)),
            Self::FlipVertical => Some(flip_vertical(source)),
            Self::Crop(rect) => crop(source, rect),
        }
    }
}

#[derive(Clone, Copy)]
struct CropDrag {
    anchor: (f32, f32),
    current: (f32, f32),
}

#[derive(Clone, Copy)]
enum Drag {
    Pan { last: Point<Pixels> },
}

/// Which end of a video's clip selection a drag is moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrimDrag {
    Start,
    End,
}

/// Where a zoom request lands: fitted to the pane, at actual pixels, or at a scale.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ZoomTarget {
    Fit,
    Actual,
    Scale(f32),
}

/// Identifies a nearest-neighbour resample so it can be reused across frames until the
/// image, viewport, scale or device scale changes.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PixelatedKey {
    revision: u64,
    data_ptr: usize,
    data_len: usize,
    data_width: u32,
    data_height: u32,
    bgra: bool,
    rect: [u32; 4],
    visible: [u32; 4],
    scale_bits: u32,
}

type PixelatedCache = Rc<RefCell<Option<(PixelatedKey, Arc<RenderImage>)>>>;

/// A rasterized SVG: its pixels, the document's intrinsic size, and its texture.
type SvgRender = Result<(Arc<image::RgbaImage>, (f32, f32), Arc<RenderImage>), String>;

/// Image and SVG viewport, editing, and adjustment state.
struct ImageState {
    /// The last painted bounds of the image body.
    viewport: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The last painted rectangle the image occupied inside the body.
    image_rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The nearest-neighbour texture reused while zoomed into pixels.
    pixelated: PixelatedCache,
    fit: bool,
    zoom: f32,
    pan: Point<Pixels>,
    drag: Option<Drag>,
    crop_mode: bool,
    crop_drag: Option<CropDrag>,
    show_adjust: bool,
    sliders: AdjustmentSliders,
}

/// Audio transport state and the volume control.
struct AudioState {
    volume: f32,
    volume_slider: Entity<SliderState>,
    _volume_subscription: Subscription,
}

/// Video timeline state.
struct VideoState {
    /// The last painted bounds of the video timeline.
    timeline_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    trim_drag: Option<TrimDrag>,
}

/// A media file open in a tab.
pub(crate) struct MediaView {
    pub(crate) path: PathBuf,
    id: EntityId,
    preview: bool,
    focus: FocusHandle,
    content: Content,
    image: ImageState,
    audio: AudioState,
    video: VideoState,
    busy: Option<SharedString>,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    /// Bumped by loads and image edits; a result from an older revision is dropped.
    revision: u64,
    tick_running: bool,
    tick_gen: u64,
}

/// The rounded, raised surface shared by the media viewer's floating bars and cards.
#[cfg(test)]
mod tests;
