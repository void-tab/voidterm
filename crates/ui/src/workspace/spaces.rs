//! Space rows: the window's spaces, their lifecycle, sidebar presentation, and the
//! watcher readings that keep them current.

use super::*;

use self::paths::restored_path_space_name;

mod actions;
mod disk;
mod paths;
mod rename;
mod sidebar;
mod terminal_spaces;

pub(super) use self::disk::DiskWatch;
pub(super) use self::paths::{normalize_path_space_names, path_space_name, same_path};

impl Workspace {
    /// The window's rows for a project: note spaces in name order, then the saved path
    /// spaces whose directories still exist.
    ///
    /// A path space is only ever a terminal root, so a root that is gone cannot be restored;
    /// its record is left alone until a path-space change rewrites the metadata.
    pub(super) fn spaces_from_project(project: &Project) -> Vec<SpaceEntry> {
        let root = project.root.clone();
        let mut spaces: Vec<SpaceEntry> = project
            .spaces()
            .iter()
            .map(|space| {
                let mut entry = SpaceEntry::note(space.clone(), root.clone());
                entry.subnotes = project.subnotes(&space.slug).to_vec();
                entry
            })
            .collect();
        for saved in project.path_spaces() {
            if !saved.root.is_dir() {
                continue;
            }
            // A renamed path space keeps its chosen name. An empty name or a suffix a run
            // of same-named spaces once left in the metadata falls back to the directory
            // name: the row's number is drawn from the list, so closing one of a pair
            // leaves the other bare.
            let name = restored_path_space_name(&saved.name, &saved.root);
            spaces.push(SpaceEntry::path(saved.root.clone(), name));
        }
        spaces
    }
}
