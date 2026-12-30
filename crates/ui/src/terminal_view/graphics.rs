//! Kitty graphics textures: image pixels become GPUI textures keyed by the
//! generation the terminal reports.
//!
//! The render state says where each placement goes; this module only turns the
//! image the placement names into a texture, reusing it until the image's
//! generation changes. Scrolling and resizing never re-read pixels.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
    time::Instant,
};

use gpui_kit::{Bounds, Pixels, Point, RenderImage, Size, point, px, size};
use image::{Frame as ImageData, RgbaImage};
use vt::{Graphics, ImageFormat, ImageLayer, ImagePlacement, RenderState, Terminal};

/// One image placement, with its texture and where it goes relative to the
/// grid's top-left corner.
pub(super) struct ImageFrame {
    pub layer: ImageLayer,
    pub z: i32,
    /// Top-left of the whole image, in pixels from the grid's origin. The
    /// paint pass shifts the y by the frame's smooth-scroll offset.
    pub origin: Point<Pixels>,
    /// Size of the whole image when drawn, in pixels. Only the part named by
    /// the placement's source rectangle is visible.
    pub size: Size<Pixels>,
    /// The placement's destination rectangle from the grid's origin: the
    /// visible part of the whole-image rectangle above.
    pub dest: Bounds<Pixels>,
    pub texture: Arc<RenderImage>,
}

impl PartialEq for ImageFrame {
    fn eq(&self, other: &Self) -> bool {
        self.layer == other.layer
            && self.z == other.z
            && self.origin == other.origin
            && self.size == other.size
            && self.dest == other.dest
            && Arc::ptr_eq(&self.texture, &other.texture)
    }
}

/// Textures for the images currently in a terminal's Kitty storage.
#[derive(Default)]
pub(super) struct ImageCache {
    entries: HashMap<(u32, u64), Arc<RenderImage>>,
}

/// The placements to draw from the last render-state update, in paint order.
///
/// Placements a newer protocol or layer names are skipped, and so are images
/// whose pixels have not arrived. The returned list is sorted by layer and then
/// z-index, so the paint pass can draw it front to back.
pub(super) fn build_images(
    render: &mut RenderState,
    terminal: &mut Terminal,
    cache: &mut ImageCache,
    cell: Size<Pixels>,
) -> Vec<ImageFrame> {
    let Ok(Some(graphics)) = terminal.graphics() else {
        // No storage (the protocol is disabled) means no textures are live.
        cache.entries.clear();
        return Vec::new();
    };

    let mut images = Vec::new();
    if render.begin_images().is_err() {
        return images;
    }
    while let Ok(Some(placement)) = render.next_image() {
        let Some(texture) = cache.texture(&graphics, &placement) else {
            continue;
        };
        let image_size = texture.size(0);
        let image_width = image_size.width.0.max(0) as f32;
        let image_height = image_size.height.0.max(0) as f32;
        if image_width <= 0.0 || image_height <= 0.0 {
            continue;
        }
        if placement.source_width == 0
            || placement.source_height == 0
            || placement.pixel_width == 0
            || placement.pixel_height == 0
        {
            continue;
        }

        // The placement draws its source rectangle into a destination rectangle
        // sized in pixels. Scale the source into that rectangle; the whole image
        // extends around it by the part outside the source rectangle, and the
        // paint pass clips it to the destination rectangle.
        let scale_x = placement.pixel_width as f32 / placement.source_width as f32;
        let scale_y = placement.pixel_height as f32 / placement.source_height as f32;
        let position = point(
            cell.width * placement.viewport_col as f32 + px(placement.cell_offset_x as f32),
            cell.height * placement.viewport_row as f32 + px(placement.cell_offset_y as f32),
        );
        let origin = point(
            position.x - px(placement.source_x as f32 * scale_x),
            position.y - px(placement.source_y as f32 * scale_y),
        );
        images.push(ImageFrame {
            layer: placement.layer,
            z: placement.z,
            origin,
            size: size(px(image_width * scale_x), px(image_height * scale_y)),
            dest: Bounds::new(
                position,
                size(
                    px(placement.pixel_width as f32),
                    px(placement.pixel_height as f32),
                ),
            ),
            texture,
        });
    }

    cache.retain_live(&graphics);
    images.sort_by_key(|image| (image.layer, image.z));
    images
}

impl ImageCache {
    fn texture(
        &mut self,
        graphics: &Graphics<'_>,
        placement: &ImagePlacement,
    ) -> Option<Arc<RenderImage>> {
        let key = (placement.image_id, placement.image_generation);
        if let Some(texture) = self.entries.get(&key) {
            return Some(texture.clone());
        }

        let image = graphics.image(placement.image_id)?;
        if image.generation().ok()? != placement.image_generation {
            return None;
        }
        let width = image.width().ok()?;
        let height = image.height().ok()?;
        let format = image.format().ok()?;
        let pixels = image.pixels().ok()?;
        let bgra = bgra_bytes(width, height, format, pixels)?;
        let buffer = RgbaImage::from_raw(width, height, bgra)?;
        let texture = Arc::new(RenderImage::new(vec![ImageData::new(buffer)]));
        self.entries.insert(key, texture.clone());
        Some(texture)
    }

    /// Drop textures for images that were deleted or replaced. Images still in
    /// storage but off screen stay cached: scrolling back to one should not
    /// read its pixels again.
    fn retain_live(&mut self, graphics: &Graphics<'_>) {
        self.entries.retain(|(id, generation), _| {
            graphics
                .image(*id)
                .and_then(|image| image.generation().ok())
                == Some(*generation)
        });
    }
}

/// A stored image's pixels in the BGRA order GPUI's sprite atlas uploads.
fn bgra_bytes(width: u32, height: u32, format: ImageFormat, pixels: &[u8]) -> Option<Vec<u8>> {
    let count = (width as usize).checked_mul(height as usize)?;
    let expected = count.checked_mul(format.bytes_per_pixel())?;
    if pixels.len() < expected {
        return None;
    }
    let mut bgra = Vec::with_capacity(count.checked_mul(4)?);
    match format {
        ImageFormat::Rgba => {
            for pixel in pixels[..expected].as_chunks::<4>().0 {
                bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        ImageFormat::Rgb => {
            for pixel in pixels[..expected].as_chunks::<3>().0 {
                bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
            }
        }
        ImageFormat::GrayAlpha => {
            for pixel in pixels[..expected].as_chunks::<2>().0 {
                bgra.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
        }
        ImageFormat::Gray => {
            for &gray in &pixels[..expected] {
                bgra.extend_from_slice(&[gray, gray, gray, 255]);
            }
        }
    }
    Some(bgra)
}

/// Advance the terminal's playing animations.
///
/// Returns whether any animation is playing. The tick invalidates image
/// handles, so callers run it before the render-state update a frame reads.
pub(super) fn tick_animations(terminal: &mut Terminal) -> bool {
    let Ok(Some(mut graphics)) = terminal.graphics() else {
        return false;
    };
    match graphics.animation_tick(now_ms()) {
        Ok(Some(_)) => true,
        Ok(None) => false,
        Err(vt::VtError::Unsupported(_)) => false,
        Err(error) => {
            tracing::debug!(%error, "terminal: Kitty animation tick failed");
            false
        }
    }
}

/// The graphics storage's generation, or 0 when the protocol is disabled.
pub(super) fn storage_generation(terminal: &mut Terminal) -> u64 {
    terminal
        .graphics()
        .ok()
        .flatten()
        .and_then(|graphics| graphics.generation().ok())
        .unwrap_or(0)
}

/// The clock Kitty animation timestamps use: milliseconds since this process
/// started, shared by every pane so two views of one terminal agree.
pub(super) fn now_ms() -> u64 {
    static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
    u64::try_from(EPOCH.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kitty_format_becomes_bgra() {
        assert_eq!(
            bgra_bytes(1, 1, ImageFormat::Rgba, &[1, 2, 3, 4]).expect("rgba"),
            [3, 2, 1, 4]
        );
        assert_eq!(
            bgra_bytes(1, 1, ImageFormat::Rgb, &[1, 2, 3]).expect("rgb"),
            [3, 2, 1, 255]
        );
        assert_eq!(
            bgra_bytes(1, 1, ImageFormat::GrayAlpha, &[7, 8]).expect("gray-alpha"),
            [7, 7, 7, 8]
        );
        assert_eq!(
            bgra_bytes(1, 1, ImageFormat::Gray, &[9]).expect("gray"),
            [9, 9, 9, 255]
        );
    }

    #[test]
    fn short_pixel_data_is_rejected() {
        assert!(bgra_bytes(2, 2, ImageFormat::Rgba, &[0; 15]).is_none());
        assert!(bgra_bytes(2, 2, ImageFormat::Rgb, &[0; 11]).is_none());
    }
}
