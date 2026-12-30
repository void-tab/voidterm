//! Scanning the project's notes and tracking the reading in flight.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use super::{ScannedNote, SpaceReading, SpaceScan, text::space_name};

/// The watcher: the reading of the notes it is waiting for.
///
/// The notes are read off the UI thread. A reading that lands after a newer one is
/// dropped: the project never falls back to an older reading of its notes. A reading
/// that lands after the project changed is dropped too: it is about the project as it
/// was when it started.
#[derive(Clone, Debug, Default)]
pub(super) struct Watch {
    /// The number of the reading in flight.
    request: u64,
}

impl Watch {
    /// The number of the reading that starts now.
    pub(super) fn begin(&mut self) -> u64 {
        self.request += 1;
        self.request
    }

    /// The project changed under a reading in flight: it is about the project as it
    /// was, so it is dropped when it lands.
    pub(super) fn invalidate(&mut self) {
        self.request += 1;
    }

    /// Whether the reading that carries `request` is the one the watcher waits for.
    pub(super) fn is_current(&self, request: u64) -> bool {
        self.request == request
    }
}

impl SpaceReading {
    /// Read the notes.
    ///
    /// The reading is meant to happen off the UI thread: the notes are the project's
    /// files, and a project with many of them takes the window with it while they are
    /// read.
    pub fn read(&self) -> io::Result<SpaceScan> {
        scan_notes(&self.root, &self.ignore)
    }
}

/// Read the root's Markdown filenames and slugs, applying the ignore list.
///
/// The files are only listed here: reading each one is [`scan_notes`]'s work.
fn scan_dir(root: &Path, ignore: &[String]) -> io::Result<Vec<(String, PathBuf)>> {
    let entries = fs::read_dir(root)?;
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        // A symlinked note is repository data pointing elsewhere: never read it as a note.
        let is_regular = entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false);
        if !is_regular || path.extension().and_then(|ext| ext.to_str()) != Some("md") {
            continue;
        }
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if ignore.iter().any(|ignored| ignored == &file_name) {
            continue;
        }
        let Some(slug) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        files.push((slug, path));
    }
    Ok(files)
}

/// Read the project's notes: their slugs, their paths, and the names in them.
///
/// Every file is read on each call: mtime/len stamps miss same-length edits inside one
/// filesystem timestamp tick, and a wrong name is worse than re-reading a few small
/// files. Only the head of a note is read, because the name is the heading at the top of
/// it.
pub(super) fn scan_notes(root: &Path, ignore: &[String]) -> io::Result<SpaceScan> {
    let mut scan = SpaceScan::default();
    for (slug, path) in scan_dir(root, ignore)? {
        match space_name(&path) {
            Ok(name) => scan.notes.push(ScannedNote {
                slug: slug.clone(),
                path,
                name,
                parent: None,
            }),
            // A note that cannot be read is not gone: it keeps the name it had.
            Err(_) => {
                scan.unreadable.push(slug.clone());
                continue;
            }
        }
        let sub_dir = root.join(&slug);
        if !sub_dir.is_dir() {
            continue;
        }
        for (sub_slug, sub_path) in scan_dir(&sub_dir, ignore)? {
            if let Ok(name) = space_name(&sub_path) {
                scan.notes.push(ScannedNote {
                    slug: sub_slug,
                    path: sub_path,
                    name,
                    parent: Some(slug.clone()),
                });
            }
        }
    }
    Ok(scan)
}
