//! Hover behaviour under the app's floating context menu.

use super::*;

/// A row that reports its hover state, with the app's context menu floating over it.
struct HoverProbe {
    /// Whether the row is under the pointer.
    hovered: Rc<Cell<bool>>,
    /// Whether the context menu is showing over the row.
    menu_open: Rc<Cell<bool>>,
}

impl Render for HoverProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let hovered = self.hovered.clone();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("probe-row")
                    .absolute()
                    .left(px(20.0))
                    .top(px(20.0))
                    .w(px(200.0))
                    .h(px(40.0))
                    .bg(color(theme::surface()))
                    .on_hover(move |is_hovered, _, _| hovered.set(*is_hovered))
                    .child("row"),
            )
            .when(self.menu_open.get(), |this| {
                this.child(crate::context_menu::context_menu(
                    point(px(40.0), px(30.0)),
                    vec![MenuItem {
                        label: "Pick".into(),
                        icon: IconName::Plus,
                        action: 0,
                        separator_before: false,
                        shortcut: None,
                    }],
                    Rc::new(|_, _, _| {}),
                ))
            })
    }
}

#[test]
fn an_open_context_menu_clears_the_hover_underneath() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let hovered = Rc::new(Cell::new(false));
    let menu_open = Rc::new(Cell::new(false));
    let slot = Rc::new(RefCell::new(None));
    let handle = cx
        .open_window(size(px(400.0), px(300.0)), {
            let hovered = hovered.clone();
            let menu_open = menu_open.clone();
            let slot = slot.clone();
            move |_window, cx| {
                let probe = cx.new(|_| HoverProbe {
                    hovered: hovered.clone(),
                    menu_open: menu_open.clone(),
                });
                *slot.borrow_mut() = Some(probe.clone());
                probe
            }
        })
        .expect("window");
    let handle: AnyWindowHandle = handle.into();
    let probe: Entity<HoverProbe> = slot.borrow().clone().expect("probe");
    cx.run_until_parked();
    crate::test_support::render_frames(&mut cx, handle, 10);

    // The row under the pointer lights up.
    crate::test_support::mouse_move(&mut cx, handle, 60.0, 40.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(hovered.get(), "the row did not report the hover");

    // The menu opens over the row.
    probe.update(&mut cx, |_probe, cx| {
        menu_open.set(true);
        cx.notify();
    });
    crate::test_support::render_frames(&mut cx, handle, 5);

    // The pointer moves onto the menu: the row underneath must not light up any more.
    crate::test_support::mouse_move(&mut cx, handle, 60.0, 45.0, None);
    crate::test_support::render_frames(&mut cx, handle, 5);
    assert!(
        !hovered.get(),
        "the row under the open menu still reports the hover"
    );
}
