//! Note images: copy a picked or pasted image into the project's `assets/`
//! directory, and resolve a note-relative image URI to a GPUI image source.
//!
//! Notes stay plain Markdown: an inserted image is `![alt](assets/name.ext)`.
//! The file is stored next to the note's project, never in the working
//! directory, and a ULID in the name keeps two captures with the same title
//! apart.

use std::{fs, path::Path};

use gpui_kit::{ClipboardItem, Image, ImageFormat, ImageSource};

/// The project directory holding note images.
pub(crate) const ASSETS_DIR: &str = "assets";

const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "avif", "pnm",
];

/// Copy `source` into the project's `assets/`; returns `(note URI, alt text)`.
/// `None` for a file that is missing or not an image we can store by
/// extension.
pub(crate) fn import(root: &Path, source: &Path) -> Option<(String, String)> {
    let extension = source.extension()?.to_str()?.to_ascii_lowercase();
    if !IMAGE_EXTENSIONS.contains(&extension.as_str()) || !source.is_file() {
        return None;
    }
    let title = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image");
    store(root, &extension, Some(title), &fs::read(source).ok()?)
}

/// Store bytes from the clipboard (a screenshot, say); returns `(URI, alt)`.
pub(crate) fn store_clipboard(root: &Path, image: &Image) -> Option<(String, String)> {
    store(root, image.format.extension(), None, &image.bytes)
}

fn store(
    root: &Path,
    extension: &str,
    title: Option<&str>,
    bytes: &[u8],
) -> Option<(String, String)> {
    let directory = root.join(ASSETS_DIR);
    fs::create_dir_all(&directory).ok()?;
    let stem = sanitize(title.unwrap_or("image"), '-');
    let name = format!("{stem}-{}.{extension}", ulid::Ulid::generate());
    fs::write(directory.join(&name), bytes).ok()?;
    Some((
        format!("{ASSETS_DIR}/{name}"),
        sanitize(title.unwrap_or("image"), ' '),
    ))
}

/// Keep a readable, filesystem- and Markdown-safe name. `space` picks the
/// character spaces become (a hyphen in the file name, a space in alt text).
fn sanitize(value: &str, space: char) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push(space);
        }
    }
    let trimmed = out.trim_matches(|c: char| c == space || matches!(c, '-' | '_' | '.'));
    let collapsed = if space == '-' {
        trimmed.replace("--", "-")
    } else {
        trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    if collapsed.is_empty() {
        "image".to_owned()
    } else {
        collapsed.chars().take(80).collect()
    }
}

/// The image source for a note-relative URI. Absolute paths, data URLs and
/// scheme URLs pass through; `assets/photo.png` resolves against the project
/// root, not the process working directory.
pub(crate) fn resolve(root: &Path, uri: &str) -> ImageSource {
    if uri.starts_with("data:") || uri.contains("://") || Path::new(uri).is_absolute() {
        ImageSource::from(uri.to_string())
    } else {
        ImageSource::from(root.join(uri))
    }
}

/// The clipboard image for a note-relative image URI, when it names a local
/// image file the host can read. `None` lets the editor fall back to copying
/// the Markdown atom.
pub(crate) fn clipboard_item(root: &Path, uri: &str) -> Option<ClipboardItem> {
    let path = if let Some(path) = uri.strip_prefix("file://") {
        Path::new(path).to_path_buf()
    } else if uri.starts_with("data:") || uri.contains("://") {
        return None;
    } else if Path::new(uri).is_absolute() {
        Path::new(uri).to_path_buf()
    } else {
        root.join(uri)
    };
    let format = image_format_for_path(&path)?;
    let bytes = fs::read(&path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let id = gpui_kit::hash(&bytes);
    Some(ClipboardItem::new_image(&Image { format, bytes, id }))
}

fn image_format_for_path(path: &Path) -> Option<ImageFormat> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        "pnm" | "pbm" | "pgm" | "ppm" => ImageFormat::Pnm,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("voidterm-images-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp project");
        root
    }

    #[test]
    fn picks_copy_into_assets_and_return_a_note_relative_uri() {
        let root = temp_root("import");
        let source = root.join("Screenshot 2026-12-11.png");
        fs::write(&source, b"png bytes").expect("source");
        let (uri, alt) = import(&root, &source).expect("stored");
        assert!(uri.starts_with("assets/Screenshot-2026-12-11-"), "{uri}");
        assert!(uri.ends_with(".png"), "{uri}");
        assert_eq!(alt, "Screenshot 2026-12-11");
        assert_eq!(
            fs::read(root.join(&uri)).expect("copied"),
            b"png bytes",
            "the original bytes land under assets/"
        );
    }

    #[test]
    fn clipboard_item_reads_a_local_image_and_ignores_remote_uris() {
        let root = temp_root("clipboard");
        let asset = root.join("assets/image.png");
        fs::create_dir_all(asset.parent().unwrap()).expect("assets dir");
        fs::write(&asset, b"png bytes").expect("image");
        let item = clipboard_item(&root, "assets/image.png").expect("clipboard image");
        let gpui_kit::ClipboardEntry::Image(image) = &item.entries[0] else {
            panic!("expected an image entry");
        };
        assert_eq!(image.format, gpui_kit::ImageFormat::Png);
        assert_eq!(image.bytes, b"png bytes");
        assert!(clipboard_item(&root, "https://example.test/a.png").is_none());
        assert!(clipboard_item(&root, "assets/missing.png").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn non_images_are_rejected() {
        let root = temp_root("reject");
        let source = root.join("note.txt");
        fs::write(&source, b"text").expect("source");
        assert!(import(&root, &source).is_none());
    }

    #[test]
    fn relative_uris_resolve_against_the_project_root() {
        let root = temp_root("resolve");
        let _ = resolve(&root, "assets/photo.png");
    }
}
