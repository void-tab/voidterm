//! Space rows: the sidebar's local, terminal-mode, and remote space lists, with the
//! duplicate-name badges and the broadcast selection flag each row carries.

use super::super::space_set::TerminalSpaces;
use super::super::spaces::same_path;
use super::super::*;

impl Workspace {
    /// The local spaces, in list order. Remote spaces live under Remotes instead.
    ///
    /// Spaces that share a name carry the number of their place among that name, in
    /// list order: two path spaces on the same directory read `1` and `2`, and a row
    /// whose name stands alone carries none.
    pub(in crate::workspace) fn space_rows(&self, cx: &App) -> Vec<SpaceRow> {
        let spaces = self.project_spaces().read(cx);
        let mut names: HashMap<&str, usize> = HashMap::new();
        for entry in spaces.iter().filter(|entry| !entry.is_remote()) {
            *names.entry(entry.name()).or_default() += 1;
        }
        let mut seen: HashMap<&str, u32> = HashMap::new();
        spaces
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.is_remote())
            .map(|(index, entry)| {
                let name = entry.name();
                let badge = (names.get(name).copied().unwrap_or(0) > 1).then(|| {
                    let number = seen.entry(name).or_default();
                    *number += 1;
                    *number
                });
                SpaceRow {
                    index,
                    name: name.to_owned(),
                    mark: if entry.is_topical() {
                        SpaceMark::Note
                    } else {
                        SpaceMark::Path
                    },
                    status: entry.status,
                    status_detail: entry.status_detail.clone(),
                    swatch: entry.swatch(),
                    badge,
                    selected: entry.tabs.iter().any(|tab| {
                        tab.terminals()
                            .iter()
                            .any(|terminal| self.broadcast.contains(terminal))
                    }),
                }
            })
            .collect()
    }

    /// Path spaces that belong to the app's terminal-mode set and are rooted inside the
    /// open project's directory. A project window draws them with a dashed circle so the
    /// user can see, view, rename, close or import them without leaving the project.
    pub(in crate::workspace) fn terminal_space_rows(&self, cx: &App) -> Vec<SpaceRow> {
        let Some(project) = self.project.as_ref() else {
            return Vec::new();
        };
        let Some(spaces) = TerminalSpaces::peek(cx) else {
            return Vec::new();
        };
        let spaces = spaces.read(cx);
        let matching: Vec<(usize, &SpaceEntry)> = spaces
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.is_local_path()
                    && (entry.root().starts_with(&project.root)
                        || same_path(entry.root(), &project.root))
            })
            .collect();
        let mut names: HashMap<&str, usize> = HashMap::new();
        for (_, entry) in &matching {
            *names.entry(entry.name()).or_default() += 1;
        }
        let mut seen: HashMap<&str, u32> = HashMap::new();
        matching
            .into_iter()
            .map(|(index, entry)| {
                let name = entry.name();
                let badge = (names.get(name).copied().unwrap_or(0) > 1).then(|| {
                    let number = seen.entry(name).or_default();
                    *number += 1;
                    *number
                });
                SpaceRow {
                    index,
                    name: name.to_owned(),
                    mark: SpaceMark::PathDashed,
                    status: entry.status,
                    status_detail: entry.status_detail.clone(),
                    swatch: entry.swatch(),
                    badge,
                    selected: entry.tabs.iter().any(|tab| {
                        tab.terminals()
                            .iter()
                            .any(|terminal| self.broadcast.contains(terminal))
                    }),
                }
            })
            .collect()
    }

    /// Connected remote spaces, in list order. They are terminal-only, so the mark is the
    /// remote pentagon regardless of the entry's inert local root.
    pub(in crate::workspace) fn remote_space_rows(&self, cx: &App) -> Vec<SpaceRow> {
        self.project_spaces()
            .read(cx)
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.is_remote())
            .map(|(index, entry)| SpaceRow {
                index,
                name: entry.name().to_owned(),
                mark: SpaceMark::Remote,
                status: entry.status,
                status_detail: entry.status_detail.clone(),
                swatch: entry.swatch(),
                badge: None,
                selected: entry.tabs.iter().any(|tab| {
                    tab.terminals()
                        .iter()
                        .any(|terminal| self.broadcast.contains(terminal))
                }),
            })
            .collect()
    }
}
