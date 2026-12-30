//! Which windows are in the middle of a layout animation.
//!
//! A terminal pane reads its bounds during prepaint and sizes its grid and PTY to fit. While the
//! sidebar is animating, the panel's width changes every frame; resizing the PTY on each one would
//! flood the shell with SIGWINCH and reflow. The layout owner marks the window busy while the
//! motion runs, so the terminal keeps its current grid until the final frame fits once.

use std::cell::RefCell;
use std::collections::HashSet;

use gpui_kit::{Window, WindowId};

thread_local! {
    static ANIMATING: RefCell<HashSet<WindowId>> = RefCell::new(HashSet::new());
}

/// Mark `window` as animating layout (or settled).
pub(crate) fn set(window: &Window, animating: bool) {
    let id = window.window_handle().window_id();
    ANIMATING.with(|windows| {
        let mut windows = windows.borrow_mut();
        if animating {
            windows.insert(id);
        } else {
            windows.remove(&id);
        }
    });
}

/// Whether `window` is currently animating layout.
pub(crate) fn animating(window: &Window) -> bool {
    let id = window.window_handle().window_id();
    ANIMATING.with(|windows| windows.borrow().contains(&id))
}
