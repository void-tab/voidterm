//! Project data for the switcher: display names, deterministic swatches, the stable
//! alphabetical order, and the known/all/archived rows the panel draws.

use super::super::spaces::same_path;
use super::super::*;
use super::{SwitcherProject, SwitcherProps};

/// The most rows the Projects list shows, including the Terminal mode row. Projects beyond
/// the cap stay reachable under the "All projects" group.
const PROJECT_ROW_LIMIT: usize = 10;

/// The display name for a project directory.
fn project_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| display_path(path))
}

/// The deterministic color a project directory wears.
fn project_swatch(path: &Path) -> u32 {
    theme::swatch(&path.display().to_string())
}

/// Work out the stable project order: alphabetical by name, then path.
fn sort_projects(paths: &mut [PathBuf]) {
    paths.sort_by(|a, b| {
        project_name(a)
            .to_lowercase()
            .cmp(&project_name(b).to_lowercase())
            .then_with(|| a.cmp(b))
    });
}

fn project_entry(path: PathBuf, remote: bool) -> SwitcherProject {
    let swatch = project_swatch(&path);
    SwitcherProject {
        name: project_name(&path),
        path,
        swatch,
        remote,
    }
}

impl Workspace {
    /// Add a just-opened project to the switcher's known list without touching the disk.
    pub(in crate::workspace) fn remember_switcher_project(&mut self, root: &Path) {
        if self.settings.store().is_archived(root) {
            self.switcher.projects.retain(|path| !same_path(path, root));
            if !self
                .switcher
                .archived
                .iter()
                .any(|path| same_path(path, root))
            {
                self.switcher.archived.push(root.to_path_buf());
                sort_projects(&mut self.switcher.archived);
            }
            return;
        }
        if self
            .switcher
            .projects
            .iter()
            .any(|path| same_path(path, root))
        {
            return;
        }
        self.switcher.projects.push(root.to_path_buf());
        sort_projects(&mut self.switcher.projects);
    }

    /// Read the known projects from the settings store for the switcher panel.
    pub(in crate::workspace) fn refresh_switcher_projects(&mut self) {
        let store = self.settings.store();
        let archived = store.archived();
        let is_archived = |path: &Path| archived.iter().any(|candidate| same_path(candidate, path));
        let mut projects: Vec<PathBuf> = store
            .projects()
            .into_iter()
            .map(|entry| entry.work_dir)
            .filter(|path| path.is_dir() && !is_archived(path))
            .collect();
        for path in &self.settings.recent_projects {
            if path.is_dir()
                && !is_archived(path)
                && !projects.iter().any(|known| same_path(known, path))
            {
                projects.push(path.clone());
            }
        }
        for record in &self.remote_projects_store.projects {
            let id = RemoteId::stored(record.remote_id.clone());
            let Ok(path) = crate::file_service::mirror_path(&id, &record.root) else {
                continue;
            };
            if !is_archived(&path) && !projects.iter().any(|known| same_path(known, &path)) {
                projects.push(path);
            }
        }
        sort_projects(&mut projects);
        let mut archived_projects: Vec<PathBuf> =
            archived.into_iter().filter(|path| path.is_dir()).collect();
        sort_projects(&mut archived_projects);
        archived_projects.dedup_by(|a, b| same_path(a, b));
        self.switcher.projects = projects;
        self.switcher.archived = archived_projects;
    }

    /// The panel's rows, as of the window's current project and settings.
    pub(in crate::workspace) fn switcher_props(&self) -> SwitcherProps {
        let open_root = self.project.as_ref().map(|project| project.root.clone());
        let is_archived = |path: &Path| {
            self.switcher
                .archived
                .iter()
                .any(|archived| same_path(archived, path))
        };
        let mut listed: Vec<PathBuf> = Vec::new();
        if let Some(root) = &open_root
            && !is_archived(root)
        {
            listed.push(root.clone());
        }
        for path in &self.settings.recent_projects {
            if !is_archived(path)
                && self
                    .switcher
                    .projects
                    .iter()
                    .any(|known| same_path(known, path))
                && !listed.iter().any(|known| same_path(known, path))
            {
                listed.push(path.clone());
            }
        }
        // Remembered remote projects are always first-class rows, even when they are
        // not in the recent local-project list.
        for record in &self.remote_projects_store.projects {
            let id = RemoteId::stored(record.remote_id.clone());
            let Ok(path) = crate::file_service::mirror_path(&id, &record.root) else {
                continue;
            };
            if !is_archived(&path)
                && self
                    .switcher
                    .projects
                    .iter()
                    .any(|known| same_path(known, &path))
                && !listed.iter().any(|known| same_path(known, &path))
            {
                listed.push(path);
            }
        }
        sort_projects(&mut listed);
        let max_projects = PROJECT_ROW_LIMIT.saturating_sub(1);
        if listed.len() > max_projects {
            // Keep the open project in the list even when it sorts past the cap.
            if let Some(index) = open_root
                .as_ref()
                .and_then(|root| listed.iter().position(|path| same_path(path, root)))
                && index >= max_projects
            {
                listed.swap(index, max_projects - 1);
            }
            listed.truncate(max_projects);
        }
        let projects: Vec<SwitcherProject> = listed
            .into_iter()
            .map(|path| {
                let remote = self.remote_project_for_root(&path).is_some();
                project_entry(path, remote)
            })
            .collect();
        let mut all_paths: Vec<PathBuf> = self
            .switcher
            .projects
            .iter()
            .filter(|path| {
                !projects
                    .iter()
                    .any(|project| same_path(&project.path, path))
            })
            .cloned()
            .collect();
        sort_projects(&mut all_paths);
        let all = all_paths
            .into_iter()
            .map(|path| {
                let remote = self.remote_project_for_root(&path).is_some();
                project_entry(path, remote)
            })
            .collect();
        let archived = self
            .switcher
            .archived
            .iter()
            .cloned()
            .map(|path| {
                let remote = self.remote_project_for_root(&path).is_some();
                project_entry(path, remote)
            })
            .collect();
        SwitcherProps {
            terminal_active: self.project.is_none(),
            projects,
            active: open_root,
            all,
            all_expanded: self.switcher.all_expanded,
            archived,
            archived_expanded: self.switcher.archived_expanded,
            selected: self.switcher.selected.clone(),
            cursor: self.switcher.cursor.clone(),
        }
    }
}
