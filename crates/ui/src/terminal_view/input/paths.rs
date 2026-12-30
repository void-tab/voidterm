//! Links and paths under the pointer: the target a Ctrl+click opens, and the underline a
//! held Ctrl paints across the link the pointer rests on.

use super::super::*;

impl TerminalView {
    /// The file a path under `point` names, when it names one this machine holds.
    ///
    /// A relative path is resolved against the directory the foreground command runs
    /// in: the shell already moved there, whether or not it reports its cwd.
    pub(in crate::terminal_view) fn path_target(
        &self,
        point: SelectionPoint,
    ) -> Option<links::PathTarget> {
        if self.remote.is_some() {
            let cwd = self.remote_cwd();
            return links::remote_path_hit_at(self.session.terminal(), point, cwd.as_deref())
                .map(|hit| hit.target);
        }
        if self.is_remote() {
            return None;
        }
        let base = self.link_base();
        links::path_hit_at(self.session.terminal(), point, base.as_deref()).map(|hit| hit.target)
    }

    /// The directory a relative path in the output is resolved against.
    pub(in crate::terminal_view) fn link_base(&self) -> Option<PathBuf> {
        self.foreground_cwd()
            .or_else(|| self.cwd().map(PathBuf::from))
            .or_else(|| self.spawn_cwd.clone())
    }

    /// The foreground process's working directory, as the kernel holds it.
    pub(in crate::terminal_view) fn foreground_cwd(&self) -> Option<PathBuf> {
        let pgid = self.session.foreground_pgid()?;
        std::fs::read_link(format!("/proc/{pgid}/cwd")).ok()
    }

    /// The link the held Ctrl underlines, when the pointer is on one.
    pub(in crate::terminal_view) fn hover_span(&self) -> Option<links::Span> {
        if !self.control {
            return None;
        }
        let pointer = self.pointer?;
        if !self.canvas.contains(&pointer) {
            return None;
        }
        let point = self.screen_point(pointer);
        let (start, end) = links::link_hit_at(self.session.terminal(), point)
            .map(|hit| (hit.start, hit.end))
            .or_else(|| {
                if self.remote.is_some() {
                    let cwd = self.remote_cwd();
                    return links::remote_path_hit_at(
                        self.session.terminal(),
                        point,
                        cwd.as_deref(),
                    )
                    .map(|hit| (hit.start, hit.end));
                }
                if self.is_remote() {
                    return None;
                }
                let base = self.link_base();
                links::path_hit_at(self.session.terminal(), point, base.as_deref())
                    .map(|hit| (hit.start, hit.end))
            })?;
        Some(links::Span {
            screen_row: point.y,
            start,
            end,
        })
    }

    /// Recompute the underlined link and repaint when it changed.
    pub(in crate::terminal_view) fn refresh_hover_link(&mut self, cx: &mut Context<Self>) {
        let span = self.hover_span();
        if span != self.hover_link {
            self.hover_link = span;
            cx.notify();
        }
    }

    /// Ctrl changed: underline the link under the pointer, or take the underline away.
    pub(in crate::terminal_view) fn on_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        cx: &mut Context<Self>,
    ) {
        let control = event.modifiers.control;
        if control == self.control {
            return;
        }
        self.control = control;
        self.refresh_hover_link(cx);
    }
}
