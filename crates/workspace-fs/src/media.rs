//! Which extensions the media viewer owns, so the tree does not mark them as binary text.

use std::path::Path;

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
pub enum MediaKind {
    Image,
    Svg,
    Video,
    Audio,
}

/// The media kind of `path`, when the viewer owns its extension.
pub fn media_kind(path: &Path) -> Option<MediaKind> {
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
pub fn is_media_file(path: &Path) -> bool {
    media_kind(path).is_some()
}
