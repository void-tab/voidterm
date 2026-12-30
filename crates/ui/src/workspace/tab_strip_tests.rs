//! The tab strip's scroll behaviour: a strip with more tabs than fit scrolls sideways, the
//! active tab is brought into view, and the wheel moves the strip.

use gpui_kit::{
    AnyWindowHandle, Entity, HeadlessAppContext, PlatformInput, ScrollDelta, ScrollEvent, point, px,
};

use super::{Tab, Workspace};

/// The files a strip project holds: the space, and the project's metadata.
const PROJECT_FILES: &[(&str, &str)] = &[
    ("enumeration.md", "# Enumeration\n\nScope.\n"),
    ("voidterm.toml", "[project]\n"),
];

fn wheel(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, x: f32, y: f32, lines: f32) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position: point(px(x), px(y)),
                delta: ScrollDelta::Lines(point(0.0, lines)),
                ..Default::default()
            }),
            cx,
        )
    })
    .expect("wheel");
}

/// The strip's viewport and the tabs in it, as the workspace sees them.
struct Strip {
    viewport: gpui_kit::Bounds<gpui_kit::Pixels>,
    offset: gpui_kit::Pixels,
    max_offset: gpui_kit::Pixels,
    tabs: Vec<gpui_kit::Bounds<gpui_kit::Pixels>>,
}

fn read_strip(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> Strip {
    workspace.read_with(cx, |workspace, cx| {
        let scroll = &workspace.tabs.scroll;
        let tabs = (0..workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space")
            .tabs
            .len())
            .map(|index| scroll.bounds_for_item(index).expect("a tab in the strip"))
            .collect();
        Strip {
            viewport: scroll.bounds(),
            offset: scroll.offset().x,
            max_offset: scroll.max_offset().x,
            tabs,
        }
    })
}

/// The tabs in the active space.
fn tab_count(workspace: &Entity<Workspace>, cx: &HeadlessAppContext) -> usize {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .spaces
            .set
            .read(cx)
            .get(workspace.spaces.active.expect("a space"))
            .expect("a space")
            .tabs
            .len()
    })
}

/// Where the new tab button sits: the strip's viewport holds the tabs, and the
/// button stands just past its right edge.
fn new_tab_button_x(strip: &Strip) -> f32 {
    (strip.viewport.right() + px(22.0)).as_f32()
}

#[test]
fn the_strip_scrolls_and_shows_the_active_tab() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-strip", "strip", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // More tabs than the window can show.
    let count = 30;
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return;
            };
            for _ in 0..count {
                entry.tabs.push(Tab::document());
            }
        });
        workspace.set_active_tab(space, workspace.tabs_in(space, cx) - 1);
        cx.notify();
    });
    crate::test_support::render_frames(&mut cx, handle, 10);

    let strip = read_strip(&workspace, &cx);
    assert!(
        strip.max_offset > px(0.0),
        "the strip does not scroll: the tabs fit in the window (max offset {:?})",
        strip.max_offset
    );

    // The active tab is the last one, and it is inside the viewport.
    let active = strip.tabs.len() - 1;
    let bounds = strip.tabs[active];
    let left = bounds.left() + strip.offset;
    let right = bounds.right() + strip.offset;
    assert!(
        left >= strip.viewport.left() && right <= strip.viewport.right(),
        "the active tab is not in the viewport: it sits at {left:?}..{right:?} in {:?}",
        strip.viewport
    );

    // The wheel moves the strip sideways. The strip sits at its end, so the
    // wheel scrolls it back towards the first tab.
    let before = strip.offset;
    wheel(&mut cx, handle, 600.0, 17.0, 1.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let strip = read_strip(&workspace, &cx);
    assert!(
        strip.offset > before,
        "the wheel did not scroll the strip: {before:?} -> {:?}",
        strip.offset
    );

    // A tab that is on screen can still be clicked: the scroll mask does not
    // swallow the pointer.
    let strip = read_strip(&workspace, &cx);
    let active = strip.tabs.len() - 1;
    let target = strip
        .tabs
        .iter()
        .enumerate()
        .position(|(index, bounds)| {
            index != active
                && bounds.left() + strip.offset >= strip.viewport.left()
                && bounds.right() + strip.offset <= strip.viewport.right()
        })
        .expect("a tab on screen");
    let bounds = strip.tabs[target];
    let x = (bounds.left() + strip.offset).as_f32() + 4.0;
    workspace.update(&mut cx, |workspace, _cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace.set_active_tab(space, usize::MAX);
    });
    crate::test_support::click(&mut cx, handle, x, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    let active = workspace.read_with(&cx, |workspace, cx| {
        workspace.active_tab_of(workspace.spaces.active.expect("a space"), cx)
    });
    assert_eq!(
        active, target,
        "the click did not select the tab under the pointer"
    );
}

#[test]
fn switching_tabs_brings_the_new_tab_into_view() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-strip", "reveal", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    let count = 30;
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return;
            };
            for _ in 0..count {
                entry.tabs.push(Tab::document());
            }
        });
        workspace.set_active_tab(space, 0);
        cx.notify();
    });
    crate::test_support::render_frames(&mut cx, handle, 10);

    // The last tab is off the viewport; selecting it brings it into view.
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace.set_active_tab(space, workspace.tabs_in(space, cx) - 1);
        cx.notify();
    });
    crate::test_support::render_frames(&mut cx, handle, 10);

    let strip = read_strip(&workspace, &cx);
    let active = strip.tabs.len() - 1;
    let bounds = strip.tabs[active];
    let left = bounds.left() + strip.offset;
    let right = bounds.right() + strip.offset;
    assert!(
        left >= strip.viewport.left() && right <= strip.viewport.right(),
        "the tab the user selected is not in the viewport: it sits at {left:?}..{right:?} in {:?}",
        strip.viewport
    );
}

/// The new tab button stands beside the last tab while the tabs fit in the
/// strip, and pins itself to the far side once they do not.
#[test]
fn the_new_tab_button_follows_the_last_tab() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-strip", "plus", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // The tabs fit, so the strip does not stretch to the window's edge and the
    // button stands next to the last tab.
    let strip = read_strip(&workspace, &cx);
    let last = strip.tabs.last().expect("a tab").right() + strip.offset;
    assert_eq!(
        strip.viewport.right(),
        last + px(crate::theme::TAB_FILLET),
        "the viewport does not end with the tabs: {:?}",
        strip.viewport
    );
    let button = new_tab_button_x(&strip);
    assert!(
        button < 1200.0,
        "the new tab button is pinned to the window's edge: {button:?}"
    );

    let before = tab_count(&workspace, &cx);
    crate::test_support::click(&mut cx, handle, button, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert_eq!(
        tab_count(&workspace, &cx),
        before + 1,
        "the new tab button is not beside the last tab"
    );

    // More tabs than fit: the strip takes the room it can and the button pins
    // itself to the far side again.
    workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return;
            };
            for _ in 0..30 {
                entry.tabs.push(Tab::document());
            }
        });
        cx.notify();
    });
    crate::test_support::render_frames(&mut cx, handle, 10);

    let strip = read_strip(&workspace, &cx);
    assert!(
        strip.max_offset > px(0.0),
        "the strip does not scroll: the tabs fit in the window (max offset {:?})",
        strip.max_offset
    );
    let button = new_tab_button_x(&strip);
    assert!(
        button > 1250.0,
        "the new tab button is not pinned to the far side: {button:?}"
    );

    let before = tab_count(&workspace, &cx);
    crate::test_support::click(&mut cx, handle, button, 17.0);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert_eq!(
        tab_count(&workspace, &cx),
        before + 1,
        "the new tab button did not open a tab from the far side"
    );
}

/// A tab filled for a reason other than being the page (an elevated terminal) keeps its
/// corner where the active tab's fillet would otherwise cut into it.
#[test]
fn the_active_tab_fillet_does_not_cut_a_filled_neighbour() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-strip", "fillet", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // Two terminal tabs, the second active, beside each other.
    for _ in 0..2 {
        cx.update_window(handle, |_, window, cx| {
            workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
        })
        .expect("open a terminal tab");
    }
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // The tab left of the active one runs its terminal elevated, so it is filled.
    let count = workspace.update(&mut cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        let count = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        let terminal = workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(count - 2))
            .and_then(|tab| tab.terminals().first().cloned())
            .expect("a terminal in the tab left of the active one");
        terminal.update(cx, |view, cx| view.set_elevated_for_test(true, cx));
        count
    });
    crate::test_support::render_frames(&mut cx, handle, 10);

    let strip = read_strip(&workspace, &cx);
    let active = strip.tabs[count - 1];
    let image = cx.capture_screenshot(handle).expect("capture");
    let scale = image.dimensions().0 as f32 / 1280.0;
    let fill = crate::theme::elevated_tab();
    let want = [
        ((fill >> 16) & 0xff) as u8,
        ((fill >> 8) & 0xff) as u8,
        (fill & 0xff) as u8,
    ];
    let left = active.left().as_f32();
    let bottom = active.bottom().as_f32();
    // The corner square the fillet would paint in, just left of the active tab's edge:
    // the filled tab keeps every pixel of it.
    for row in 1..6 {
        for column in 1..6 {
            let x = left - column as f32;
            let y = bottom - row as f32;
            let pixel = image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
            assert!(
                pixel[..3]
                    .iter()
                    .zip(want)
                    .all(|(got, want)| got.abs_diff(want) <= 2),
                "the active tab's fillet cut into the filled tab at ({x}, {y}): {pixel:?}, not {want:?}"
            );
        }
    }
}
