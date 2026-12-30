//! SVG files: vector rendering into a texture for the image viewer.
//!
//! The file is rasterized at up to [`SVG_MAX_DIM`] on the longest edge, so small icons stay
//! crisp when fitted to the pane and zooming in has real detail to show. System fonts and
//! relative image resources are available to the document.

use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use image::RgbaImage;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

/// The largest edge the SVG is rasterized at.
const SVG_MAX_DIM: u32 = 2048;

/// How far a tiny SVG may be upscaled to fill the preview budget.
const MAX_UPSCALE: f32 = 128.0;

/// A rendered SVG: the pixels plus the document's own size for display metadata.
pub(crate) struct RenderedSvg {
    pub image: RgbaImage,
    /// The SVG document's intrinsic size in its own units.
    pub intrinsic: (f32, f32),
}

/// Shared system font database; loading it once keeps every SVG open cheap.
fn system_fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut database = usvg::fontdb::Database::new();
        database.load_system_fonts();
        Arc::new(database)
    });
    FONTS.clone()
}

/// Render the SVG at `path` into an RGBA image.
pub(crate) fn render(path: &Path) -> Result<RenderedSvg, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    render_bytes(&bytes, path.parent(), SVG_MAX_DIM)
}

fn render_bytes(
    bytes: &[u8],
    resources_dir: Option<&Path>,
    max_dim: u32,
) -> Result<RenderedSvg, String> {
    let options = usvg::Options {
        resources_dir: resources_dir.map(Path::to_path_buf),
        fontdb: system_fonts(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options)
        .map_err(|error| format!("Could not parse the SVG: {error}"))?;
    let size = tree.size();
    let width = size.width();
    let height = size.height();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err("The SVG has no drawable size".to_owned());
    }
    let longest = width.max(height);
    let scale = (max_dim as f32 / longest).clamp(1.0 / max_dim as f32, MAX_UPSCALE);
    let pixel_width = ((width * scale).round() as u32).clamp(1, max_dim);
    let pixel_height = ((height * scale).round() as u32).clamp(1, max_dim);
    let mut pixmap = Pixmap::new(pixel_width, pixel_height)
        .ok_or_else(|| format!("Could not allocate a {pixel_width}×{pixel_height} SVG canvas"))?;
    let transform = Transform::from_scale(pixel_width as f32 / width, pixel_height as f32 / height);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let pixels = pixmap.take_demultiplied();
    let image = RgbaImage::from_raw(pixel_width, pixel_height, pixels)
        .ok_or_else(|| "The SVG render produced an invalid pixel buffer".to_owned())?;
    Ok(RenderedSvg {
        image,
        intrinsic: (width, height),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_svg_is_upscaled_with_its_aspect_ratio_and_colours() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20">
            <rect width="40" height="20" fill="#ff0000"/>
            <rect x="20" width="20" height="20" fill="#0000ff"/>
        </svg>"##;
        let rendered = render_bytes(svg, None, 160).expect("render svg");
        assert_eq!(rendered.intrinsic, (40.0, 20.0));
        assert_eq!(rendered.image.dimensions(), (160, 80));
        let left = rendered.image.get_pixel(20, 20);
        assert_eq!(left.0, [255, 0, 0, 255]);
        let right = rendered.image.get_pixel(120, 20);
        assert_eq!(right.0, [0, 0, 255, 255]);
    }

    #[test]
    fn transparency_and_viewbox_only_documents_render() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
            <circle cx="5" cy="5" r="5" fill="#00ff00" fill-opacity="0.5"/>
        </svg>"##;
        let rendered = render_bytes(svg, None, 100).expect("render svg");
        assert_eq!(rendered.intrinsic, (10.0, 10.0));
        assert_eq!(rendered.image.dimensions(), (100, 100));
        let center = rendered.image.get_pixel(50, 50);
        assert_eq!(center.0[0], 0);
        assert_eq!(center.0[1], 255);
        assert_eq!(center.0[3], 128);
        let corner = rendered.image.get_pixel(0, 0);
        assert_eq!(corner.0[3], 0);
    }

    #[test]
    fn broken_svgs_are_errors() {
        assert!(render_bytes(b"not an svg", None, 100).is_err());
    }
}
