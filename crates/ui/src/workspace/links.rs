//! Links in a note: the wiki links that name another note, and the ordinary links that
//! name something outside the window.

use super::*;

impl Workspace {
    /// A wiki link in a note was clicked: open the note it names, creating that note when
    /// the project does not have it yet.
    ///
    /// A link names a note by its title, the way Obsidian does: `[[Foothold]]` opens the
    /// note whose heading is `Foothold`, and `[[Foothold|next steps]]` opens the same note
    /// under another name. A note that does not exist yet is created, so a link is a way to
    /// write the outline of a document as you go.
    #[cfg(test)]
    pub(super) fn open_wiki_link(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.spaces.active.unwrap_or(0);
        self.open_wiki_link_from(source, target, window, cx);
    }

    /// A wiki link clicked in a note belonging to `source_space`.
    ///
    /// The link names either a master note or a subnote by its title or slug.
    /// A missing target becomes a subnote of the source note space.
    pub(super) fn open_wiki_link_from(
        &mut self,
        source_space: usize,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = target.trim();
        if name.is_empty() {
            return;
        }
        // Only a project holds notes: a path space has no Markdown to link to.
        if self.project.is_none() {
            tracing::debug!(target, "wiki link: the window has no project");
            return;
        }
        let wanted_slug = slugify(name);
        let existing = self.spaces.set.read(cx).iter().position(|entry| {
            entry.topical().is_some_and(|space| {
                space.slug.eq_ignore_ascii_case(&wanted_slug)
                    || space.name.eq_ignore_ascii_case(name)
            })
        });
        if let Some(index) = existing {
            self.activate(index, window, cx);
            self.open_document(window, cx);
            return;
        }
        let subnote = self
            .spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .find_map(|(index, entry)| {
                entry
                    .subnotes
                    .iter()
                    .find(|note| {
                        note.slug.eq_ignore_ascii_case(&wanted_slug)
                            || note.name.eq_ignore_ascii_case(name)
                    })
                    .map(|note| (index, note.slug.clone()))
            });
        if let Some((index, slug)) = subnote {
            self.open_subnote(index, &slug, window, cx);
            return;
        }
        // A missing target linked from a note space becomes a subnote of it.
        let source_master = self
            .spaces
            .set
            .read(cx)
            .get(source_space)
            .and_then(|entry| entry.topical())
            .cloned();
        if let Some(master) = source_master {
            let created = match self.project.as_mut() {
                Some(project) => project.create_subnote(&master.slug, name),
                None => return,
            };
            match created {
                Ok(note) => {
                    let note_path = note.path.clone();
                    self.spaces.set.update(cx, |spaces, _| {
                        if let Some(entry) = spaces.get_mut(source_space) {
                            entry.subnotes.push(note.clone());
                            entry.subnotes.sort_by_key(|note| note.name.to_lowercase());
                        }
                    });
                    self.remote_note_created(&note_path, cx);
                    self.open_subnote(source_space, &note.slug, window, cx);
                }
                Err(problem) => {
                    tracing::error!(%problem, "wiki link: could not create the subnote");
                    self.overlays.error = Some(SharedString::from(problem.to_string()));
                    cx.notify();
                }
            }
            return;
        }
        let created = match self.project.as_mut() {
            Some(project) => project.create_space(name),
            None => return,
        };
        let index = match created {
            Ok(space) => {
                let root = self
                    .project
                    .as_ref()
                    .map(|project| project.root.clone())
                    .unwrap_or_else(|| self.work_dir.clone());
                let note_path = space.path.clone();
                let index = self.spaces.set.update(cx, |spaces, _| {
                    spaces.push(SpaceEntry::note(space, root));
                    spaces.len() - 1
                });
                self.remote_note_created(&note_path, cx);
                index
            }
            Err(problem) => {
                tracing::error!(%problem, "wiki link: could not create the note");
                self.overlays.error = Some(SharedString::from(problem.to_string()));
                cx.notify();
                return;
            }
        };
        self.activate(index, window, cx);
        self.open_document(window, cx);
    }

    /// A link in a note was clicked: the desktop opens it.
    pub(super) fn open_external_link(&mut self, url: &str) {
        crate::open::open_uri(url);
    }
}
