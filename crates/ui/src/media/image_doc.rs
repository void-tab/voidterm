//! Raster images: decode, preview, edit, encode.
//!
//! Edits stay in memory until the user saves. Rotation, flips and crops are baked into
//! the full-resolution source; brightness, contrast and saturation stay as parameters
//! that are applied to a downscaled preview while the user drags a slider and to the
//! full-resolution image on save. Both paths call the same adjustment code, so the
//! saved image is the image the preview showed.

use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::Path;
use std::sync::Arc;

use gpui_kit::RenderImage;
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};

use crate::stamp::{Stamp, stamp_of};

/// The largest edge of the image the editor uploads for preview.
///
/// A photo can be far larger than the pane: decoding the manifest is unavoidable, but
/// every slider move and GPU upload works on this smaller copy. Saving always uses the
/// full-resolution pixels.
pub(crate) const PREVIEW_MAX_DIM: u32 = 2048;

/// How much the three colour tools move the image, each in -100..=100.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Adjustments {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

impl Adjustments {
    pub(crate) fn is_identity(&self) -> bool {
        self.brightness == 0.0 && self.contrast == 0.0 && self.saturation == 0.0
    }
}

/// A crop rectangle in image-relative coordinates, 0..=1 on each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NormalizedRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl NormalizedRect {
    /// A rectangle spanning two drag points, clamped to the image.
    pub(crate) fn from_points(a: (f32, f32), b: (f32, f32)) -> Self {
        let clamp = |value: f32| value.clamp(0.0, 1.0);
        Self {
            x0: clamp(a.0.min(b.0)),
            y0: clamp(a.1.min(b.1)),
            x1: clamp(a.0.max(b.0)),
            y1: clamp(a.1.max(b.1)),
        }
    }

    pub(crate) fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub(crate) fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    /// The crop in whole pixels, or `None` when it names no pixels.
    pub(crate) fn pixel_rect(&self, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
        let x0 = (self.x0.clamp(0.0, 1.0) * width as f32).round() as u32;
        let y0 = (self.y0.clamp(0.0, 1.0) * height as f32).round() as u32;
        let x1 = (self.x1.clamp(0.0, 1.0) * width as f32).round() as u32;
        let y1 = (self.y1.clamp(0.0, 1.0) * height as f32).round() as u32;
        let x1 = x1.min(width);
        let y1 = y1.min(height);
        (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
    }
}

/// What decoding an image file found, with its first preview ready to paint.
pub(crate) struct LoadedImage {
    /// The full-resolution source, or `None` for an animated image (read-only).
    pub image: Option<Arc<RgbaImage>>,
    /// The format the file holds, and the one the editor writes back.
    pub format: ImageFormat,
    /// Whether the file is an animated GIF or WebP.
    pub animated: bool,
    /// The downscaled working copy for previews and edits.
    pub preview_base: Option<Arc<RgbaImage>>,
    /// The first preview texture, built off the UI thread.
    pub texture: Option<Arc<RenderImage>>,
}

/// Decode an image from disk, applying its EXIF orientation.
pub(crate) fn load_image(path: &Path) -> Result<LoadedImage, String> {
    let reader = ImageReader::open(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?
        .with_guessed_format()
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let format = reader
        .format()
        .ok_or_else(|| "The file is not a recognised image format".to_owned())?;
    if matches!(format, ImageFormat::Gif | ImageFormat::WebP) && is_animated(path, format) {
        return Ok(LoadedImage {
            image: None,
            format,
            animated: true,
            preview_base: None,
            texture: None,
        });
    }
    let mut decoder = reader
        .into_decoder()
        .map_err(|error| format!("Could not decode {}: {error}", path.display()))?;
    let orientation = decoder
        .orientation()
        .map_err(|error| format!("Could not read the image orientation: {error}"))?;
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|error| format!("Could not decode {}: {error}", path.display()))?;
    image.apply_orientation(orientation);
    // The preview is built from the decoded image, before the full-resolution
    // RGBA copy. A picture that is already small shares its buffer with the
    // source instead of being copied for the preview.
    let preview = preview_of(&image);
    let source = Arc::new(image.into_rgba8());
    let preview_base = preview.unwrap_or_else(|| source.clone());
    let texture = texture((*preview_base).clone());
    Ok(LoadedImage {
        image: Some(source),
        format,
        animated: false,
        preview_base: Some(preview_base),
        texture: Some(texture),
    })
}

/// Whether a GIF or WebP holds more than one frame.
fn is_animated(path: &Path, format: ImageFormat) -> bool {
    match format {
        ImageFormat::Gif => {
            let Ok(file) = File::open(path) else {
                return false;
            };
            let Ok(decoder) = GifDecoder::new(BufReader::new(file)) else {
                return false;
            };
            decoder.into_frames().take(2).count() > 1
        }
        ImageFormat::WebP => {
            let Ok(file) = File::open(path) else {
                return false;
            };
            let Ok(decoder) = WebPDecoder::new(BufReader::new(file)) else {
                return false;
            };
            decoder.has_animation()
        }
        _ => false,
    }
}

/// The downscaled preview of a decoded image, or `None` when it already fits
/// [`PREVIEW_MAX_DIM`] and can be shared with the source.
///
/// The downscale goes through [`DynamicImage`] so it runs in the image crate's
/// own optimised code. Calling a generic `imageops` function from here would
/// instantiate it in this crate, where it is left unoptimised in a dev build and
/// turns a large picture into a second-long resize.
fn preview_of(image: &DynamicImage) -> Option<Arc<RgbaImage>> {
    let (width, height) = (image.width(), image.height());
    let longest = width.max(height);
    if longest <= PREVIEW_MAX_DIM {
        return None;
    }
    let scale = PREVIEW_MAX_DIM as f32 / longest as f32;
    let width = ((width as f32 * scale).round() as u32).max(1);
    let height = ((height as f32 * scale).round() as u32).max(1);
    Some(Arc::new(image.thumbnail_exact(width, height).into_rgba8()))
}

/// A smaller copy of the image for preview work, or the image itself when it is small.
///
/// Used when an edit has replaced the working source, so only the RGBA pixels
/// exist. The copy is what [`DynamicImage`]'s own optimised thumbnail needs;
/// the same downscale as [`preview_of`] at open time.
pub(crate) fn preview_base(source: &Arc<RgbaImage>) -> Arc<RgbaImage> {
    let (width, height) = source.dimensions();
    let longest = width.max(height);
    if longest <= PREVIEW_MAX_DIM {
        return source.clone();
    }
    let scale = PREVIEW_MAX_DIM as f32 / longest as f32;
    let width = ((width as f32 * scale).round() as u32).max(1);
    let height = ((height as f32 * scale).round() as u32).max(1);
    let decoded = DynamicImage::ImageRgba8(source.as_ref().clone());
    Arc::new(decoded.thumbnail_exact(width, height).into_rgba8())
}

/// Apply brightness, contrast and saturation to an RGBA image.
pub(crate) fn apply_adjustments(image: &RgbaImage, adjustments: &Adjustments) -> RgbaImage {
    if adjustments.is_identity() {
        return image.clone();
    }
    let brightness = adjustments.brightness.clamp(-100.0, 100.0) / 100.0 * 128.0;
    let contrast = 1.0 + adjustments.contrast.clamp(-100.0, 100.0) / 100.0;
    let saturation = 1.0 + adjustments.saturation.clamp(-100.0, 100.0) / 100.0;
    let mut out = image.clone();
    let tone = |value: f32| (value + brightness - 128.0) * contrast + 128.0;
    for pixel in out.pixels_mut() {
        let red = tone(f32::from(pixel[0]));
        let green = tone(f32::from(pixel[1]));
        let blue = tone(f32::from(pixel[2]));
        let luma = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
        pixel[0] = (luma + (red - luma) * saturation).clamp(0.0, 255.0).round() as u8;
        pixel[1] = (luma + (green - luma) * saturation)
            .clamp(0.0, 255.0)
            .round() as u8;
        pixel[2] = (luma + (blue - luma) * saturation)
            .clamp(0.0, 255.0)
            .round() as u8;
    }
    out
}

/// Rotate clockwise by a quarter turn.
pub(crate) fn rotate_cw(image: &RgbaImage) -> RgbaImage {
    image::imageops::rotate90(image)
}

/// Rotate counter-clockwise by a quarter turn.
pub(crate) fn rotate_ccw(image: &RgbaImage) -> RgbaImage {
    image::imageops::rotate270(image)
}

/// Mirror left to right.
pub(crate) fn flip_horizontal(image: &RgbaImage) -> RgbaImage {
    image::imageops::flip_horizontal(image)
}

/// Mirror top to bottom.
pub(crate) fn flip_vertical(image: &RgbaImage) -> RgbaImage {
    image::imageops::flip_vertical(image)
}

/// Crop to a rectangle in image-relative coordinates.
pub(crate) fn crop(image: &RgbaImage, rect: NormalizedRect) -> Option<RgbaImage> {
    let (width, height) = image.dimensions();
    let (x, y, w, h) = rect.pixel_rect(width, height)?;
    Some(image::imageops::crop_imm(image, x, y, w, h).to_image())
}

/// Encode an RGBA image in the format its file uses.
pub(crate) fn encode(image: &RgbaImage, format: ImageFormat) -> Result<Vec<u8>, String> {
    if !format.can_write() || !format.writing_enabled() {
        return Err(format!(
            "Saving {} images is not supported",
            format
                .extensions_str()
                .first()
                .copied()
                .unwrap_or("this")
                .to_uppercase()
        ));
    }
    let dynamic = DynamicImage::ImageRgba8(image.clone());
    let mut buffer = Cursor::new(Vec::new());
    let result = match format {
        ImageFormat::Jpeg => dynamic.write_with_encoder(
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buffer, 92),
        ),
        _ => dynamic.write_to(&mut buffer, format),
    };
    result.map_err(|error| format!("Could not encode the image: {error}"))?;
    Ok(buffer.into_inner())
}

/// Apply the adjustments, encode in the original format and replace the file atomically.
///
/// Returns the full-resolution pixels that were written, so the editor can adopt them
/// as its new clean source. A file that moved underneath is not overwritten.
pub(crate) fn save(
    service: &crate::file_service::FileService,
    path: &Path,
    source: &RgbaImage,
    adjustments: &Adjustments,
    format: ImageFormat,
    expected_stamp: Option<Stamp>,
) -> Result<RgbaImage, String> {
    let remote = service.is_remote(path);
    if !remote && stamp_of(path) != expected_stamp {
        return Err(format!(
            "{} changed on disk; revert before saving",
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        ));
    }
    let image = apply_adjustments(source, adjustments);
    let bytes = encode(&image, format)?;
    if remote {
        service
            .save_remote(path, &bytes, false)
            .map_err(|error| match error {
                crate::file_service::RemoteSaveError::Conflict => format!(
                    "{} changed on the remote host; revert before saving",
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string())
                ),
                crate::file_service::RemoteSaveError::Failed(error) => {
                    format!("Could not save {}: {error}", path.display())
                }
            })?;
    } else {
        crate::code_view::write_bytes_atomic(path, &bytes)
            .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
    }
    Ok(image)
}

/// Turn RGBA pixels into the BGRA texture GPUI uploads.
pub(crate) fn texture(mut image: RgbaImage) -> Arc<RenderImage> {
    // Swap red and blue a whole pixel word at a time: a quarter of the loop
    // iterations a byte-wise swap takes, which a dev build (unoptimised) feels.
    for pixel in image.as_chunks_mut::<4>().0 {
        let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
        let swapped =
            (word & 0xFF00_FF00) | ((word & 0x0000_00FF) << 16) | ((word & 0x00FF_0000) >> 16);
        pixel.copy_from_slice(&swapped.to_le_bytes());
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn image_from(pixels: &[[u8; 4]]) -> RgbaImage {
        let mut image = RgbaImage::new(2, 2);
        for (index, pixel) in pixels.iter().enumerate() {
            image.put_pixel((index % 2) as u32, (index / 2) as u32, Rgba(*pixel));
        }
        image
    }

    #[test]
    fn identity_adjustments_leave_every_byte_alone() {
        let source = image_from(&[
            [10, 20, 30, 40],
            [200, 150, 100, 255],
            [1, 2, 3, 4],
            [90, 80, 70, 60],
        ]);
        assert_eq!(apply_adjustments(&source, &Adjustments::default()), source);
    }

    #[test]
    fn adjustments_clamp_and_keep_alpha() {
        let source = RgbaImage::from_pixel(1, 1, Rgba([10, 120, 250, 77]));
        let bright = apply_adjustments(
            &source,
            &Adjustments {
                brightness: 100.0,
                ..Default::default()
            },
        );
        assert_eq!(bright.get_pixel(0, 0).0, [138, 248, 255, 77]);
        let flat = apply_adjustments(
            &source,
            &Adjustments {
                contrast: -100.0,
                ..Default::default()
            },
        );
        assert_eq!(flat.get_pixel(0, 0).0, [128, 128, 128, 77]);
    }

    #[test]
    fn desaturation_turns_colour_into_one_luma() {
        let source = RgbaImage::from_pixel(1, 1, Rgba([200, 100, 50, 200]));
        let gray = apply_adjustments(
            &source,
            &Adjustments {
                saturation: -100.0,
                ..Default::default()
            },
        );
        let pixel = gray.get_pixel(0, 0).0;
        assert!(pixel[0] == pixel[1] && pixel[1] == pixel[2], "{pixel:?}");
        assert_eq!(pixel[3], 200);
    }

    #[test]
    fn rotation_and_flips_move_the_corners() {
        let source = image_from(&[
            [1, 0, 0, 255],
            [2, 0, 0, 255],
            [3, 0, 0, 255],
            [4, 0, 0, 255],
        ]);
        let clockwise = rotate_cw(&source);
        assert_eq!(clockwise.get_pixel(1, 0).0[0], 1);
        assert_eq!(clockwise.get_pixel(1, 1).0[0], 2);
        let counter = rotate_ccw(&source);
        assert_eq!(counter.get_pixel(0, 0).0[0], 2);
        assert_eq!(flip_horizontal(&source).get_pixel(0, 0).0[0], 2);
        assert_eq!(flip_vertical(&source).get_pixel(0, 0).0[0], 3);
    }

    #[test]
    fn a_normalised_crop_selects_pixels_and_rejects_an_empty_one() {
        let source = RgbaImage::from_fn(4, 4, |x, y| Rgba([x as u8, y as u8, 0, 255]));
        let rect = NormalizedRect::from_points((0.75, 0.75), (0.25, 0.25));
        let cropped = crop(&source, rect).expect("a crop");
        assert_eq!(cropped.dimensions(), (2, 2));
        assert_eq!(cropped.get_pixel(0, 0).0, [1, 1, 0, 255]);
        assert!(crop(&source, NormalizedRect::from_points((0.5, 0.5), (0.5, 0.9))).is_none());
    }

    #[test]
    fn previews_fit_the_preview_bound_and_keep_the_aspect_ratio() {
        let source = Arc::new(RgbaImage::new(PREVIEW_MAX_DIM * 2, PREVIEW_MAX_DIM));
        let preview = preview_base(&source);
        assert_eq!(preview.dimensions(), (PREVIEW_MAX_DIM, PREVIEW_MAX_DIM / 2));

        let decoded = DynamicImage::ImageRgba8((*source).clone());
        let preview = preview_of(&decoded).expect("a large image gets a preview");
        assert_eq!(preview.dimensions(), (PREVIEW_MAX_DIM, PREVIEW_MAX_DIM / 2));
        assert!(preview_of(&DynamicImage::ImageRgba8(RgbaImage::new(10, 10))).is_none());
    }

    #[test]
    fn a_preview_averages_the_pixels_it_covers() {
        let decoded = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            PREVIEW_MAX_DIM * 2,
            PREVIEW_MAX_DIM * 2,
            Rgba([12, 34, 56, 78]),
        ));
        let preview = preview_of(&decoded).expect("a preview");
        assert_eq!(preview.dimensions(), (PREVIEW_MAX_DIM, PREVIEW_MAX_DIM));
        assert_eq!(preview.get_pixel(0, 0).0, [12, 34, 56, 78]);
        assert_eq!(
            preview
                .get_pixel(PREVIEW_MAX_DIM - 1, PREVIEW_MAX_DIM - 1)
                .0,
            [12, 34, 56, 78]
        );
    }

    #[test]
    fn png_round_trip_and_save_apply_adjustments_and_write_atomically() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("photo.png");
        let source = RgbaImage::from_pixel(2, 2, Rgba([100, 100, 100, 255]));
        let bytes = encode(&source, ImageFormat::Png).expect("encode png");
        std::fs::write(&path, &bytes).expect("write fixture");
        let stamp = stamp_of(&path);
        let adjustments = Adjustments {
            brightness: 50.0,
            ..Default::default()
        };
        let service = crate::file_service::FileService::new();
        let written = save(
            &service,
            &path,
            &source,
            &adjustments,
            ImageFormat::Png,
            stamp,
        )
        .expect("save image");
        let decoded = image::open(&path).expect("decode saved image").to_rgba8();
        assert_eq!(written.get_pixel(0, 0).0, decoded.get_pixel(0, 0).0);
        assert_eq!(decoded.get_pixel(0, 0).0[0], 164);
    }

    #[test]
    fn a_file_that_moved_underneath_is_not_overwritten() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("photo.png");
        let source = RgbaImage::from_pixel(1, 1, Rgba([1, 1, 1, 255]));
        std::fs::write(&path, encode(&source, ImageFormat::Png).unwrap()).unwrap();
        let stale_stamp = stamp_of(&path);
        std::fs::write(&path, b"changed elsewhere").unwrap();
        let service = crate::file_service::FileService::new();
        let error = save(
            &service,
            &path,
            &source,
            &Adjustments::default(),
            ImageFormat::Png,
            stale_stamp,
        )
        .expect_err("stale save must fail");
        assert!(error.contains("changed on disk"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), b"changed elsewhere");
    }

    #[test]
    fn texture_upload_swaps_red_and_blue() {
        let image = RgbaImage::from_pixel(1, 1, Rgba([10, 20, 30, 40]));
        let one = texture(image);
        assert_eq!(one.as_bytes(0).unwrap(), &[30, 20, 10, 40]);

        // A second pixel proves every pixel word is swapped, not just the first.
        let image =
            RgbaImage::from_raw(2, 1, vec![1, 2, 3, 4, 250, 251, 252, 253]).expect("two pixels");
        let two = texture(image);
        assert_eq!(two.as_bytes(0).unwrap(), &[3, 2, 1, 4, 252, 251, 250, 253]);
    }
}
