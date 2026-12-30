//! Snapshotting the live window into the session's saved shape.

use std::collections::BTreeMap;

use crate::workspace::spaces::path_space_name;

use super::*;

/// A split tree as the session holds it. A pane that is never restored — a quickshell — is
/// left out, and a split that loses a side collapses into the side that is left.
fn snapshot_node(node: &PaneNode, cx: &App) -> Option<SessionNode> {
    match node {
        PaneNode::Leaf(Pane::Terminal(terminal)) => {
            let terminal = terminal.read(cx);
            Some(SessionNode::Terminal {
                // A remote shell's directory is on the remote host: it is never a local root.
                cwd: terminal.cwd().map(PathBuf::from),
                title: terminal.user_title().map(str::to_owned),
            })
        }
        PaneNode::Leaf(Pane::Quickshell(_)) => None,
        PaneNode::Leaf(Pane::Document) => Some(SessionNode::Document),
        PaneNode::Leaf(Pane::Code(view)) => view
            .read(cx)
            .path
            .clone()
            .map(|path| SessionNode::Code { path }),
        PaneNode::Leaf(Pane::Markdown(view)) => Some(SessionNode::Code {
            path: view.read(cx).path.clone(),
        }),
        PaneNode::Leaf(Pane::Media(view)) => Some(SessionNode::Code {
            path: view.read(cx).path.clone(),
        }),
        PaneNode::Leaf(Pane::Plugin {
            plugin,
            pane,
            title,
            ..
        }) => Some(SessionNode::Plugin {
            plugin: plugin.clone(),
            pane: pane.clone(),
            title: Some(title.to_string()),
        }),
        PaneNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let first = snapshot_node(first, cx);
            let second = snapshot_node(second, cx);
            match (first, second) {
                (Some(first), Some(second)) => Some(SessionNode::Split {
                    axis: (*axis).into(),
                    ratio: *ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (Some(side), None) | (None, Some(side)) => Some(side),
                (None, None) => None,
            }
        }
    }
}

impl Workspace {
    /// The window as it is now.
    pub(in crate::workspace) fn session_snapshot(&self, cx: &App) -> SessionFile {
        let (spaces, active, active_tabs) = match &self.spaces.borrowed {
            Some(borrowed) => (
                &borrowed.project_spaces,
                borrowed.project_active,
                &borrowed.project_active_tabs,
            ),
            None => (
                &self.spaces.set,
                self.spaces.active,
                &self.spaces.active_tabs,
            ),
        };
        let spaces = spaces.read(cx);
        SessionFile {
            version: SESSION_VERSION,
            root: Some(match &self.project {
                Some(project) => project.root.clone(),
                None => PathBuf::from(session_root(&self.work_dir)),
            }),
            sidebar: self.sidebar_visible,
            // A remote space is runtime state: it is not part of the window's shape, so
            // neither it nor an active pointer at it is saved.
            active: active
                .and_then(|index| spaces.get(index))
                .filter(|entry| !entry.is_remote())
                .map(|entry| self.session_key(entry)),
            spaces: spaces
                .iter()
                .enumerate()
                .filter(|(_, entry)| !entry.is_remote())
                .map(|(space, entry)| {
                    let key = self.session_key(entry);
                    let tabs: Vec<SessionTab> = entry
                        .tabs
                        .iter()
                        .filter_map(|tab| {
                            Some(SessionTab {
                                focus: tab.focused.as_ref().and_then(|pane| tab.root.path_of(pane)),
                                root: snapshot_node(&tab.root, cx)?,
                                startup: None,
                                env: BTreeMap::new(),
                                cwd: None,
                                shared: tab
                                    .terminals()
                                    .iter()
                                    .any(|terminal| self.broadcast.contains(terminal)),
                                notify_on_finish: tab.notify_on_finish,
                            })
                        })
                        .collect();
                    let name = match &entry.kind {
                        SpaceKind::Path { name, root, .. }
                            if !entry.is_remote() && name.as_str() != path_space_name(root) =>
                        {
                            Some(name.clone())
                        }
                        SpaceKind::Path { .. } | SpaceKind::Topical { .. } => None,
                    };
                    SessionSpace {
                        active: active_tabs
                            .get(&space)
                            .copied()
                            .unwrap_or(0)
                            .min(tabs.len().saturating_sub(1)),
                        key,
                        name,
                        tabs,
                    }
                })
                .collect(),
        }
    }

    /// What identifies `entry` across restarts.
    ///
    /// A note is named by the ULID the project metadata gives it, so a rename that moves
    /// the file keeps the session; a note with no id yet falls back to its slug. A note
    /// stays a note even when its terminals run on a remote host: the session restores
    /// it by the note it holds.
    fn session_key(&self, entry: &SpaceEntry) -> SpaceId {
        match &entry.kind {
            SpaceKind::Topical { space, .. } => SpaceId::Note {
                id: self
                    .project
                    .as_ref()
                    .and_then(|project| project.space_id(&space.slug))
                    .map(str::to_owned),
                slug: space.slug.clone(),
            },
            SpaceKind::Path { root, .. } => match entry.remote_host() {
                Some(host) => SpaceId::Remote {
                    host: host.to_owned(),
                },
                None => SpaceId::Path { root: root.clone() },
            },
        }
    }
}
