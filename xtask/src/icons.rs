//! The hicolor application icons the packages install: every size the system's hicolor
//! theme declares, rendered from `assets/logo.svg` at the directory's actual pixel size.
//!
//! The hicolor theme's `index.theme` names its app directories (for example `16x16`,
//! `48x48`, `128x128@2`) and the logical size and scale of each. A `@2` directory holds
//! pixels at twice its logical size, so `128x128@2/apps` wants a 256×256 PNG. Reading the
//! theme catches the directories the system actually exposes instead of pinning a list
//! that can drift; the scalable SVG stays installed for themes that prefer vectors.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

/// One hicolor app directory and the PNG pixel edge it holds.
#[derive(Debug, PartialEq, Eq)]
pub struct IconSize {
    /// The directory under `hicolor/`, such as `16x16` or `128x128@2`.
    pub directory: String,
    /// The actual PNG edge in pixels: the section's `Size` times its `Scale`.
    pub pixels: u32,
}

/// Render `svg` into a square PNG at each hicolor app size and stage it under
/// `hicolor/<directory>/apps/voidterm.png`.
pub fn stage(svg: &str, hicolor: &Path) -> Result<Vec<IconSize>> {
    let sizes = hicolor_sizes()?;
    let mut rendered = std::collections::HashMap::<u32, Vec<u8>>::new();
    for icon in &sizes {
        let png = match rendered.get(&icon.pixels) {
            Some(png) => png.clone(),
            None => {
                let png = render_png(svg, icon.pixels)?;
                rendered.insert(icon.pixels, png.clone());
                png
            }
        };
        let path = hicolor.join(&icon.directory).join("apps/voidterm.png");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        fs::write(&path, png).with_context(|| format!("write {}", path.display()))?;
    }
    Ok(sizes)
}

/// The hicolor theme's app icon directories, with the actual pixel size of each.
fn hicolor_sizes() -> Result<Vec<IconSize>> {
    let index = hicolor_index()?;
    let text = fs::read_to_string(&index).with_context(|| format!("read {}", index.display()))?;
    let mut sizes = parse_index(&text);
    if sizes.is_empty() {
        bail!("{} declares no hicolor app icon sizes", index.display());
    }
    sizes.sort_by_key(|icon| (icon.pixels, icon.directory.clone()));
    Ok(sizes)
}

/// Find the hicolor theme's `index.theme` in the system data directories.
fn hicolor_index() -> Result<PathBuf> {
    let mut roots = vec![PathBuf::from("/usr/share")];
    if let Some(dirs) = env::var_os("XDG_DATA_DIRS") {
        roots.extend(env::split_paths(&dirs));
    }
    if let Some(home) = env::var_os("HOME") {
        roots.push(PathBuf::from(home).join(".local/share"));
    }
    for root in roots {
        let index = root.join("icons/hicolor/index.theme");
        if index.is_file() {
            return Ok(index);
        }
    }
    bail!(
        "hicolor icon theme index not found (expected /usr/share/icons/hicolor/index.theme); \
         install hicolor-icon-theme"
    )
}

/// Parse the `*/apps` sections of a hicolor `index.theme`.
fn parse_index(text: &str) -> Vec<IconSize> {
    let mut sizes = Vec::new();
    let mut section: Option<String> = None;
    let mut size: Option<u32> = None;
    let mut scale: u32 = 1;

    let mut flush = |section: &mut Option<String>, size: &mut Option<u32>, scale: &mut u32| {
        if let Some(directory) = section.take() {
            // `scalable` and `symbolic` carry the vector/fallback icons; the numeric
            // directories are the raster sizes taskbars and docks look up.
            if directory != "scalable"
                && directory != "symbolic"
                && let Some(logical) = *size
                && logical > 0
                && *scale > 0
            {
                sizes.push(IconSize {
                    directory,
                    pixels: logical * *scale,
                });
            }
        }
        *size = None;
        *scale = 1;
    };

    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            flush(&mut section, &mut size, &mut scale);
            let name = &line[1..line.len() - 1];
            section = name.strip_suffix("/apps").map(str::to_owned);
        } else if let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "Size" => size = value.trim().parse().ok(),
                "Scale" => scale = value.trim().parse().unwrap_or(1),
                _ => {}
            }
        }
    }
    flush(&mut section, &mut size, &mut scale);
    sizes.sort_by(|a, b| {
        a.pixels
            .cmp(&b.pixels)
            .then_with(|| a.directory.cmp(&b.directory))
    });
    sizes.dedup_by(|a, b| a.directory == b.directory);
    sizes
}

/// Render the SVG on a transparent square canvas, centred.
fn render_png(svg: &str, pixels: u32) -> Result<Vec<u8>> {
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data(svg.as_bytes(), &options).context("parse assets/logo.svg")?;
    let size = tree.size();
    let width = size.width();
    let height = size.height();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        bail!("assets/logo.svg has no drawable size");
    }
    let side = width.max(height);
    let scale = pixels as f32 / side;
    let translate_x = (pixels as f32 - width * scale) / 2.0;
    let translate_y = (pixels as f32 - height * scale) / 2.0;
    let mut pixmap = Pixmap::new(pixels, pixels)
        .with_context(|| format!("allocate a {pixels}x{pixels} icon canvas"))?;
    let transform = Transform::from_row(scale, 0.0, 0.0, scale, translate_x, translate_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    pixmap
        .encode_png()
        .with_context(|| format!("encode the {pixels}px icon PNG"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_directories_use_size_times_scale() {
        let index = "[16x16/apps]\nSize=16\nScale=1\n\
                     [16x16@2/apps]\nSize=16\nScale=2\n\
                     [128x128@2/apps]\nSize=128\nScale=2\n\
                     [scalable/apps]\nSize=128\nScale=1\n\
                     [symbolic/apps]\nSize=16\nScale=1\n\
                     [16x16/actions]\nSize=16\nScale=1\n";
        let sizes = parse_index(index);
        assert_eq!(
            sizes,
            vec![
                IconSize {
                    directory: "16x16".to_owned(),
                    pixels: 16,
                },
                IconSize {
                    directory: "16x16@2".to_owned(),
                    pixels: 32,
                },
                IconSize {
                    directory: "128x128@2".to_owned(),
                    pixels: 256,
                },
            ]
        );
    }

    #[test]
    fn rendered_icons_are_square_and_transparent() {
        let png = render_png(include_str!("../../assets/logo.svg"), 64).expect("render logo");
        let image = image::load_from_memory(&png)
            .expect("decode png")
            .to_rgba8();
        assert_eq!(image.dimensions(), (64, 64));
        assert_eq!(image.get_pixel(0, 0)[3], 0);
        // The mark's two faces keep the logo's colours at the rendered size.
        let mut colors = image
            .pixels()
            .filter(|pixel| pixel[3] == 255)
            .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect::<Vec<_>>();
        colors.sort_unstable();
        colors.dedup();
        assert!(
            colors.contains(&[0xac, 0xce, 0xdb]),
            "missing the pale face: {colors:?}"
        );
        assert!(
            colors.contains(&[0x88, 0xc0, 0xd0]),
            "missing the blue face: {colors:?}"
        );
    }
}
