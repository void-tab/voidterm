//! The icon that stands for a file's kind.
//!
//! The window has no icon theme, so the kind of a file is drawn with the shape of
//! one icon: code, text, data, a picture, an archive. A file whose kind is not
//! known is a plain file.

use std::path::Path;

use gpui_kit::assets::IconName;

/// The icon that stands for the kind of file at `path`.
pub(crate) fn file_icon(path: &Path) -> IconName {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some(
            "rs" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "py" | "rb" | "go"
            | "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "cs" | "java" | "kt" | "kts" | "scala"
            | "swift" | "php" | "lua" | "zig" | "dart" | "ex" | "exs" | "hs" | "ml" | "mli" | "pl"
            | "r" | "jl" | "nim" | "v" | "elm" | "groovy" | "vue" | "svelte" | "html" | "htm"
            | "css" | "scss" | "sass" | "less",
        ) => IconName::FileCode,
        Some("md" | "markdown" | "mdx" | "rst" | "adoc" | "org" | "txt" | "log") => {
            IconName::FileText
        }
        Some(
            "json" | "jsonc" | "json5" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "env"
            | "properties" | "xml" | "csv" | "tsv" | "lock",
        ) => IconName::Hash,
        Some("sh" | "bash" | "zsh" | "ksh" | "fish" | "ps1" | "bat" | "cmd") => IconName::Terminal,
        Some(
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff"
            | "avif" | "pnm" | "pbm" | "pgm" | "ppm" | "pam" | "qoi" | "tga" | "hdr" | "exr" | "ff",
        ) => IconName::FileImage,
        Some("zip" | "tar" | "gz" | "bz2" | "xz" | "zst" | "7z" | "rar" | "tgz") => {
            IconName::FileArchive
        }
        Some(
            "mp3" | "wav" | "flac" | "ogg" | "oga" | "opus" | "m4a" | "aac" | "wma" | "aiff"
            | "aif" | "amr",
        ) => IconName::Music,
        Some(
            "mp4" | "m4v" | "mkv" | "mov" | "webm" | "avi" | "ogv" | "mpg" | "mpeg" | "3gp" | "flv"
            | "wmv",
        ) => IconName::Video,
        Some("ttf" | "otf" | "woff" | "woff2" | "eot") => IconName::FileType,
        Some("pdf") => IconName::Book,
        Some("sql" | "db" | "sqlite" | "sqlite3") => IconName::Database,
        Some("pem" | "key" | "crt" | "cer" | "pub") => IconName::Key,
        Some("exe" | "dll" | "so" | "dylib" | "bin" | "wasm" | "o" | "a") => IconName::Box,
        Some("ipynb") => IconName::Notebook,
        Some("proto") => IconName::Workflow,
        _ => named_icon(path),
    }
}

/// The icon for a file whose name says what it is.
fn named_icon(path: &Path) -> IconName {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match name.as_str() {
        "makefile" | "justfile" | "rakefile" => IconName::Cog,
        "dockerfile" | "containerfile" => IconName::Container,
        "license" | "licence" | "copying" | "notice" => IconName::Book,
        "readme" | "changelog" | "authors" | "contributing" | "code_of_conduct" => {
            IconName::FileText
        }
        _ => IconName::File,
    }
}
