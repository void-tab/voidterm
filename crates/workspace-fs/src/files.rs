//! Directory listing and the binary-file probe both trees and editors use.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

/// How many leading bytes decide whether a file is text.
const SNIFF_BYTES: usize = 4096;

/// One entry the file prompt offers: a file to open, or a directory to step into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// The entry on disk.
    pub path: PathBuf,
    /// The entry's name, the row's title.
    pub name: String,
    /// Whether the row is a directory.
    pub is_dir: bool,
}

/// Whether the file holds bytes an editor cannot show.
///
/// The first bytes of the file decide it: a file that starts as text is text.
pub fn is_binary(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut bytes = [0u8; SNIFF_BYTES];
    let Ok(read) = file.read(&mut bytes) else {
        return false;
    };
    is_binary_bytes(&bytes[..read])
}

/// Whether the bytes hold text.
pub fn is_binary_bytes(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return true;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => false,
        // The read may have cut a character in half at the end: that is not a
        // binary marker, the file may still be text.
        Err(error) => error.error_len().is_some(),
    }
}

/// The entries in `dir`: directories first, then files, each in name order.
///
/// A dot file stays out unless `include_hidden` says otherwise. A directory that cannot
/// be read says so: the caller decides what an unreadable directory means.
pub fn read_directory(dir: &Path, include_hidden: bool) -> std::io::Result<Vec<FileEntry>> {
    let read = std::fs::read_dir(dir)?;
    let mut entries: Vec<FileEntry> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !include_hidden && name.starts_with('.') {
                return None;
            }
            let path = entry.path();
            // The directory's own answer says whether the entry is a directory,
            // and costs nothing to ask: the listing does not stat every entry
            // it shows.
            let is_dir = is_directory(&entry, &path);
            Some(FileEntry { path, name, is_dir })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Whether the entry is a directory.
///
/// A link is followed, as it was before: a link to a directory is a directory
/// the tree steps into.
fn is_directory(entry: &std::fs::DirEntry, path: &Path) -> bool {
    match entry.file_type() {
        Ok(kind) if kind.is_symlink() => std::fs::metadata(path).is_ok_and(|meta| meta.is_dir()),
        Ok(kind) => kind.is_dir(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_entries_stay_out_unless_asked_for() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("sub")).expect("dir");
        std::fs::write(dir.path().join("alpha.txt"), "alpha").expect("file");
        std::fs::write(dir.path().join(".hidden"), "hidden").expect("file");
        let visible: Vec<String> = read_directory(dir.path(), false)
            .expect("list")
            .into_iter()
            .map(|entry| entry.name)
            .collect();
        assert_eq!(visible, ["sub", "alpha.txt"]);
        let all = read_directory(dir.path(), true).expect("list");
        assert!(all.iter().any(|entry| entry.name == ".hidden"));
    }

    #[test]
    fn a_leading_nul_marks_a_binary_file() {
        assert!(is_binary_bytes(b"abc\0def"));
        assert!(!is_binary_bytes("plain text".as_bytes()));
        // A cut UTF-8 sequence at the end is not a binary marker.
        assert!(!is_binary_bytes(&[b'a', 0xc3]));
    }
}
