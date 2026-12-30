//! A tab dragged out of the window: it opens a window of its own.
//!
//! A tab let go of outside the window opens a window that shows the same spaces. The tab
//! stays in the shared set, so the window it came from keeps it too; the new window shows
//! the tab that was let go of. The session the window the user opened writes stays that
//! window's session.

use super::*;

/// What a window a tab was dragged into is made of.
pub(super) struct DetachedState {
    /// The project the window shows.
    pub(super) project: Option<Project>,
    /// The settings the window applies.
    pub(super) settings: Settings,
    /// The shell new terminals start.
    pub(super) shell: String,
    /// Where terminals start.
    pub(super) work_dir: PathBuf,
    /// The space the tab came from.
    pub(super) space: usize,
    /// The tab that was let go of: the one the new window shows.
    pub(super) tab: usize,
    /// Whether the sidebar was showing in the window the tab came from.
    pub(super) sidebar: bool,
}

impl Workspace {
    /// A tab was picked up: the window watches for the pointer leaving it.
    pub(super) fn tab_drag_started(&mut self, tab: usize, cx: &mut Context<Self>) {
        let Some(space) = self.spaces.active else {
            return;
        };
        if self.tabs.dragging.is_some() {
            return;
        }
        self.tabs.dragging = Some(DraggedTab { space, tab });
        cx.notify();
    }

    /// The pointer was let go of outside the window: the tab opens a window of its own,
    /// where it was let go of.
    pub(super) fn tab_drag_ended_outside(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = detached_bounds(position, window, cx);
        self.detach_dragged_tab(bounds, window, cx);
    }

    /// The pointer left the window with a tab in tow: the tab opens a window of its own.
    ///
    /// A platform that keeps the button grabbed while the pointer is outside the window
    /// delivers the release, and the tab waits for it. A platform that does not delivers
    /// nothing, and the tab leaves as the pointer goes: the window opens outside the
    /// edge the pointer left through.
    pub(super) fn pointer_left_the_window(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A divider drag that leaves the window has no release delivered here; end it
        // now so the divider cannot keep following the pointer when it returns.
        self.end_drag(cx);
        let bounds = detached_bounds_after_exit(position, window, cx);
        self.detach_dragged_tab(bounds, window, cx);
    }

    /// The dragged tab leaves this window for a window of its own.
    fn detach_dragged_tab(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dragging) = self.tabs.dragging.take() else {
            return;
        };
        // The divider drag and the insertion line end as they do inside the window.
        self.end_drag(cx);
        // The platform may never deliver the release: the drag ends here.
        cx.stop_active_drag(window);
        self.detach_tab(dragging, bounds, cx);
    }

    /// The tab opens a window of its own, where it was let go of.
    fn detach_tab(&mut self, dragging: DraggedTab, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let space = dragging.space;
        if self.spaces.active != Some(space) {
            return;
        }
        // The tab stays in the shared set: both windows show it, and the window the tab
        // came from keeps the tab it was showing. The new window is the one that shows
        // the tab that was let go of.
        let state = DetachedState {
            project: self.project.clone(),
            settings: self.settings.clone(),
            shell: self.shell.clone(),
            work_dir: self.work_dir.clone(),
            space,
            tab: dragging.tab,
            // The new window keeps the shape the window it came from had.
            sidebar: self.sidebar_visible,
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui_kit::TitlebarOptions {
                title: Some("voidterm".into()),
                ..gpui_kit::TitlebarOptions::default()
            }),
            window_background: window_background_appearance(),
            ..WindowOptions::default()
        };
        cx.open_window(options, move |window, cx| {
            let workspace = cx.new(|cx| Workspace::detached(state, window, cx));
            workspace_root(workspace, window, cx)
        })
        .detach_and_log_err(cx);
    }
}

/// Where the window a tab was dragged into opens when the pointer left the window
/// without a release to place it.
///
/// The pointer left through one of the window's edges: the window opens outside that
/// edge, so it does not cover the window the tab came from.
fn detached_bounds_after_exit(
    position: Point<Pixels>,
    window: &Window,
    cx: &App,
) -> Bounds<Pixels> {
    let viewport = window.viewport_size();
    let sideways = position.x.min(viewport.width - position.x);
    let downwards = position.y.min(viewport.height - position.y);
    let (x, y) = if sideways <= downwards {
        if position.x <= viewport.width / 2.0 {
            (-viewport.width, position.y)
        } else {
            (viewport.width, position.y)
        }
    } else if position.y <= viewport.height / 2.0 {
        (position.x, -viewport.height)
    } else {
        (position.x, viewport.height)
    };
    detached_bounds(point(x, y), window, cx)
}

/// Where the window a tab was dragged into opens: where the tab was let go of.
///
/// The window keeps to the display the pointer is on, so a tab let go of at the edge of a
/// screen does not open a window nobody can reach.
fn detached_bounds(position: Point<Pixels>, window: &Window, cx: &App) -> Bounds<Pixels> {
    let origin = window.bounds().origin;
    let drop = point(origin.x + position.x, origin.y + position.y);
    let displays = cx.displays();
    let area = displays
        .iter()
        .find(|display| display.bounds().contains(&drop))
        .map(|display| display.bounds())
        .or_else(|| displays.first().map(|display| display.bounds()));
    let Some(area) = area else {
        return Bounds::new(drop, window.viewport_size());
    };
    let size = size(
        window.viewport_size().width.min(area.size.width),
        window.viewport_size().height.min(area.size.height),
    );
    let x = drop
        .x
        .clamp(area.left(), (area.right() - size.width).max(area.left()));
    let y = drop
        .y
        .clamp(area.top(), (area.bottom() - size.height).max(area.top()));
    Bounds::new(point(x, y), size)
}
