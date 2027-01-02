//! The tab strip: idle tabs are flat on the APP strip, and the active tab is a CONTENT page
//! tab that runs the full strip height and flares into the panel below through concave
//! fillets at its bottom corners.

use std::rc::Rc;

use gpui_kit::base::ScrollableMask;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Axis, ElementId, Entity, FontWeight, Hsla, IntoElement, KeyDownEvent,
    MouseButton, PathBuilder, Pixels, Point, ScrollHandle, SharedString, Window, canvas, div,
    point, px,
};

use crate::drag::{DragGhost, DragHoverAction, DropSlot, PaneDrag, drop_line, track_drag_hover};
use crate::status::CommandStatus;
use crate::theme::{self, color};
use gpui_kit::TestSupportExt as _;

/// What a tab holds; drives the icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabKind {
    Document,
    Terminal,
    Plugin,
    Code,
    Media,
    Audio,
}

/// A tab type the new-tab picker offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewTabKind {
    Terminal,
    Note,
    Code,
}

/// A picker choice callback.
pub(crate) type NewTabPick = Rc<dyn Fn(NewTabKind, &mut Window, &mut App)>;
/// The picker slot's hover callback.
pub(crate) type NewTabHover = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// The picker's callbacks and visibility, grouped to keep the builder small.
pub(crate) struct NewTabSlot {
    pub(crate) open: bool,
    pub(crate) can_note: bool,
    pub(crate) on_new: PlainAction,
    pub(crate) on_menu: PlainAction,
    pub(crate) on_kind: NewTabPick,
    pub(crate) on_hover: NewTabHover,
}

pub(crate) struct TabItem {
    pub index: usize,
    pub title: SharedString,
    pub active: bool,
    /// Whether this active tab wears the tab strip's keyboard-focus ring.
    pub focused: bool,
    /// Whether the tab strip holds the keyboard, so a click keeps the strip focused.
    pub strip_focused: bool,
    pub kind: TabKind,
    /// The tab holds a preview: the title is italic, and the next file opened
    /// takes this tab's place.
    pub preview: bool,
    /// The file in this tab has unsaved edits.
    pub modified: bool,
    /// The file changed on disk while this tab held unsaved edits.
    pub conflict: bool,
    /// The owning space's swatch color; a document tab draws it as a squircle.
    pub swatch: u32,
    /// A tab holding a note space's document is permanent.
    pub closable: bool,
    /// The unread outcome of the last command that finished in this tab while it was
    /// unfocused.
    pub status: Option<CommandStatus>,
    /// Whether this tab's terminal panes are selected for shared input.
    pub selected: bool,
    /// The page background the tab follows, when its terminals share one.
    pub background: Option<Hsla>,
    /// A terminal pane in this tab runs its foreground process with elevated privileges;
    /// the tab fill turns muted red while the terminal background stays unchanged.
    pub elevated: bool,
    /// The inline editor that replaces the title while this tab is being renamed.
    pub rename: Option<Entity<InputState>>,
}

pub(crate) type TabAction = Rc<dyn Fn(usize, &mut Window, &mut App)>;
/// A tab click; the boolean is whether Shift was held.
pub(crate) type TabSelect = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;

/// The payload a tab carries while it is dragged to a new position.
pub(crate) struct TabDrag {
    pub index: usize,
}

/// A right-click on a tab, at the pointer position.
pub(crate) type TabContext = Rc<dyn Fn(usize, Point<Pixels>, &mut Window, &mut App)>;
pub(crate) type TabMove = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;
/// A tab was picked up: the window watches the pointer, so a tab dragged out of the
/// window can open one of its own.
pub(crate) type TabDragStart = Rc<dyn Fn(usize, &mut Window, &mut App)>;
/// A pane was dropped on the strip. `None` means the empty part of the strip, after the tabs.
pub(crate) type PaneDrop = Rc<dyn Fn(&PaneDrag, Option<DropSlot>, &mut Window, &mut App)>;
type PlainAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// The callbacks the tab strip dispatches to.
pub(crate) struct TabStripActions {
    pub(crate) on_select: TabSelect,
    pub(crate) on_close: TabAction,
    pub(crate) on_pin: TabAction,
    pub(crate) new_tab: NewTabSlot,
    pub(crate) on_toggle_sidebar: PlainAction,
    pub(crate) on_move: TabMove,
    pub(crate) on_hover: DragHoverAction,
    pub(crate) on_pane_drop: PaneDrop,
    pub(crate) on_context: TabContext,
    pub(crate) on_rename_cancel: PlainAction,
    pub(crate) on_drag_start: TabDragStart,
}

/// The strip. `on_select` and `on_close` receive a tab index; `on_context` receives a tab index
/// and the pointer position from a right-click; `on_new` opens a terminal; `on_toggle_sidebar`
/// folds the sidebar away; `on_move` receives `(from, to)` on a drop; `on_hover` reports the
/// drop slot under a dragged tab; `marker` is the slot currently showing the insertion line;
/// `on_pane_drop` unsplits a dragged pane into a new tab; `on_rename_cancel` fires on Escape
/// while a title is being edited; `on_pin` keeps a preview tab open, and fires on a double
/// click; `on_drag_start` fires when a tab is picked up; `scroll` is the strip's scroll
/// position, so a strip with more tabs than fit scrolls sideways instead of running off the
/// window.
pub(crate) fn tab_strip(
    tabs: Vec<TabItem>,
    marker: Option<DropSlot>,
    scroll: &ScrollHandle,
    actions: TabStripActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let TabStripActions {
        on_select,
        on_close,
        on_pin,
        new_tab,
        on_toggle_sidebar,
        on_move,
        on_hover,
        on_pane_drop,
        on_context,
        on_rename_cancel,
        on_drag_start,
    } = actions;
    // A fillet is the page flaring out past the tab's own edge, so it belongs only
    // where the strip shows through. A filled neighbour (active, selected, or
    // elevated) already covers that corner: drawing over it would carve a notch
    // out of the neighbour's corner instead of merging the tab into the page.
    let filled: Vec<bool> = tabs
        .iter()
        .map(|tab| tab.active || tab.selected || tab.elevated)
        .collect();
    let mut items = Vec::with_capacity(tabs.len());
    for (index, tab) in tabs.into_iter().enumerate() {
        let sides = FilletSides {
            left: index == 0 || !filled[index - 1],
            right: index + 1 == filled.len() || !filled[index + 1],
        };
        items.push(tab_item(
            tab,
            marker,
            sides,
            TabHandlers {
                on_select: on_select.clone(),
                on_close: on_close.clone(),
                on_pin: on_pin.clone(),
                on_move: on_move.clone(),
                on_hover: on_hover.clone(),
                on_pane_drop: on_pane_drop.clone(),
                on_context: on_context.clone(),
                on_rename_cancel: on_rename_cancel.clone(),
                on_drag_start: on_drag_start.clone(),
            },
            window,
            cx,
        ));
    }
    let drop_pane = on_pane_drop.clone();

    div()
        .h(px(theme::TAB_STRIP_HEIGHT))
        .flex()
        .flex_row()
        .items_end()
        .child(
            div()
                .h_full()
                .pl_2()
                // The scroll viewport holds the tabs' flare at its edges. The
                // toggle gives up the 5 px it no longer needs, so the first tab
                // keeps the place it had.
                .pr(px(3.0))
                .flex()
                .items_center()
                .flex_shrink_0()
                .child(icon_button(
                    "toggle-sidebar",
                    IconName::PanelLeft,
                    13.0,
                    theme::muted(),
                    on_toggle_sidebar,
                    window,
                    cx,
                )),
        )
        // The tabs scroll: a strip with more tabs than fit scrolls sideways rather
        // than running off the window. The padding at either end holds the
        // active tab's flare, which reaches past the tab it belongs to.
        //
        // The viewport takes only the width the tabs need, so the new tab button
        // sits beside the last tab instead of against the window's edge. It
        // shrinks (and then scrolls) when the tabs are wider than the room
        // left over, which pins the button to the far side again.
        .child(
            div()
                .id("tab-strip-scroll")
                .flex_grow_0()
                .flex_shrink_1()
                .min_w_0()
                .h_full()
                .relative()
                .child(
                    div()
                        .id("tab-strip-viewport")
                        .h_full()
                        .flex()
                        .flex_row()
                        .items_end()
                        .px(px(theme::TAB_FILLET))
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(scroll)
                        .children(items),
                )
                // The mask is a sibling of the scroller, not a child: a child
                // would be painted with the scroll offset and slide away from
                // the viewport. It turns a plain wheel's vertical lines into
                // sideways movement.
                .child(ScrollableMask::vertical_wheel(scroll)),
        )
        .child(new_tab_slot(new_tab, window, cx))
        .on_drop::<PaneDrag>(move |drag, window, cx| drop_pane(drag, None, window, cx))
        .into_any_element()
}

/// The trailing tab-strip slot: the `+` button, or the revealed type picker.
///
/// The first choice occupies the exact place of the `+` button, so opening the
/// picker does not move the anchor the pointer is on.
fn new_tab_slot(slot_actions: NewTabSlot, window: &mut Window, cx: &mut App) -> AnyElement {
    let NewTabSlot {
        open,
        can_note,
        on_new,
        on_menu: on_new_menu,
        on_kind: on_new_kind,
        on_hover: on_new_hover,
    } = slot_actions;
    let mut slot = div()
        .id("new-tab-slot")
        .h_full()
        .px_2()
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .gap(px(2.0))
        .on_hover(move |hovered: &bool, window, cx| on_new_hover(*hovered, window, cx));
    if open {
        slot = slot
            .child(new_tab_choice(
                "new-tab-term",
                NewTabKind::Terminal,
                IconName::SquareTerminal,
                on_new_kind.clone(),
                window,
                cx,
            ))
            .when(can_note, |this| {
                this.child(new_tab_choice(
                    "new-tab-note",
                    NewTabKind::Note,
                    gpui_kit::assets::IconName::NotebookText,
                    on_new_kind.clone(),
                    window,
                    cx,
                ))
            })
            .child(new_tab_choice(
                "new-tab-code",
                NewTabKind::Code,
                gpui_kit::assets::IconName::Code,
                on_new_kind,
                window,
                cx,
            ));
    } else {
        let id = ElementId::from("new-tab");
        let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
        let menu_down = on_new_menu.clone();
        let menu_click = on_new_menu;
        slot = slot.child(
            div()
                .id(id)
                .w(px(28.0))
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(color(theme::surface()).opacity(hover))
                .on_hover(on_hover)
                .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                    cx.stop_propagation();
                    menu_down(window, cx);
                })
                .child(
                    Icon::new(IconName::Plus)
                        .size(px(14.0))
                        .text_color(color(theme::muted())),
                )
                .on_click(move |event, window, cx| {
                    if event.modifiers().shift {
                        menu_click(window, cx);
                    } else {
                        on_new(window, cx);
                    }
                }),
        );
    }
    slot.into_any_element()
}

/// One icon-only choice in the revealed new-tab picker.
fn new_tab_choice(
    id: &'static str,
    kind: NewTabKind,
    icon: impl Into<Icon> + 'static,
    on_pick: NewTabPick,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ElementId::from(id);
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    let ink = crate::primitives::mix(color(theme::muted()), color(theme::text()), hover);
    div()
        .id(id)
        .w(px(28.0))
        .h(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(color(theme::surface()).opacity(hover))
        .on_hover(on_hover)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(Icon::new(icon).size(px(14.0)).text_color(ink))
        .on_click(move |_, window, cx| on_pick(kind, window, cx))
        .into_any_element()
}

fn icon_button(
    id: &'static str,
    icon: IconName,
    size: f32,
    tint: u32,
    action: PlainAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ElementId::from(id);
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    div()
        .id(id)
        .w(px(28.0))
        .h(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(color(theme::surface()).opacity(hover))
        .on_hover(on_hover)
        .child(Icon::new(icon).size(px(size)).text_color(color(tint)))
        .on_click(move |_, window, cx| action(window, cx))
        .into_any_element()
}

/// The active tab's bottom fillets: the content flares into the panel below through a concave
/// quarter circle on each open side. They are painted as paths, not as a chrome disc over a
/// content square, so the strip behind them can stay translucent: the chrome is never painted
/// over the tab, and the fillet is the content itself.
fn tab_fillets(fill: Hsla, sides: FilletSides) -> AnyElement {
    let fillet = theme::TAB_FILLET;
    div()
        .absolute()
        .left(px(-fillet))
        .right(px(-fillet))
        .top_0()
        .bottom_0()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    // A cubic that traces a quarter circle to the pixel; the same constant SVG
                    // renderers use. Each fillet is the corner of the gutter square nearest the
                    // junction: the square minus the quarter disc at its outer corner.
                    const KAPPA: f32 = 0.552_284_8;
                    let f = px(fillet);
                    let k = px(fillet * KAPPA);
                    let bottom = bounds.bottom();
                    let top = bottom - f;
                    let right = bounds.right() - f;
                    let left = bounds.left() + f;
                    let mut path = PathBuilder::fill();

                    // Right fillet: from the tab's edge at (right, top), an arc centred on the
                    // outer corner (right + f, top) down to the panel at (right + f, bottom),
                    // then back along the panel and up the tab edge.
                    if sides.right {
                        path.move_to(point(right, top));
                        path.cubic_bezier_to(
                            point(right + f, bottom),
                            point(right, top + k),
                            point(right + f - k, bottom),
                        );
                        path.line_to(point(right, bottom));
                        path.close();
                    }

                    // Left fillet, mirrored.
                    if sides.left {
                        path.move_to(point(left, top));
                        path.cubic_bezier_to(
                            point(left - f, bottom),
                            point(left, top + k),
                            point(left - f + k, bottom),
                        );
                        path.line_to(point(left, bottom));
                        path.close();
                    }

                    if let Ok(path) = path.build() {
                        window.paint_path(path, fill);
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// The icon standing for a tab's kind.
fn tab_icon(kind: TabKind, swatch: u32) -> AnyElement {
    match kind {
        TabKind::Document => div()
            .size(px(10.0))
            .flex_shrink_0()
            .rounded(px(3.0))
            .bg(color(swatch))
            .into_any_element(),
        TabKind::Terminal => Icon::new(IconName::SquareTerminal)
            .size(px(12.0))
            .into_any_element(),
        TabKind::Plugin => Icon::new(gpui_kit::assets::IconName::Puzzle)
            .size(px(12.0))
            .into_any_element(),
        TabKind::Code => Icon::new(gpui_kit::assets::IconName::Code)
            .size(px(12.0))
            .into_any_element(),
        TabKind::Media => Icon::new(gpui_kit::assets::IconName::FileImage)
            .size(px(12.0))
            .into_any_element(),
        TabKind::Audio => Icon::new(gpui_kit::assets::IconName::FileMusic)
            .size(px(12.0))
            .into_any_element(),
    }
}

/// The close button shown on the active closable tab.
fn tab_close_button(
    close_id: ElementId,
    index: usize,
    elevated: bool,
    hover: f32,
    close_handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    close: TabAction,
) -> AnyElement {
    let rest_ink = if elevated {
        theme::text()
    } else {
        theme::dim()
    };
    let close_ink = crate::primitives::mix(color(rest_ink), color(theme::error()), hover);
    div()
        .id(close_id)
        .w(px(18.0))
        .h(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(hover))
        .on_hover(close_handler)
        .child(
            Icon::new(IconName::Close)
                .size(px(11.0))
                .text_color(close_ink),
        )
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            close(index, window, cx);
        })
        .into_any_element()
}

fn rename_field(input: Entity<InputState>, on_rename_cancel: PlainAction) -> AnyElement {
    div()
        .h(px(22.0))
        .w(px(150.0))
        .px_1()
        .flex()
        .items_center()
        .rounded(px(4.0))
        .bg(color(theme::surface()))
        .border_1()
        .border_color(color(theme::border()))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                on_rename_cancel(window, cx);
            }
        })
        .child(
            Input::new(&input)
                .appearance(false)
                .bordered(false)
                .w_full()
                .h_full()
                .text_size(px(13.0)),
        )
        .into_any_element()
}

/// The per-tab callbacks, grouped to keep the item builder's signature small.
struct TabHandlers {
    on_select: TabSelect,
    on_close: TabAction,
    on_pin: TabAction,
    on_move: TabMove,
    on_hover: DragHoverAction,
    on_pane_drop: PaneDrop,
    on_context: TabContext,
    on_rename_cancel: PlainAction,
    on_drag_start: TabDragStart,
}

/// The colors and opacities a tab paints with.
struct TabStyle {
    fill_color: Hsla,
    fill_opacity: f32,
    title_ink: gpui_kit::Rgba,
    icon_ink: gpui_kit::Rgba,
    page_fill: Hsla,
    elevated_fill: Hsla,
}

impl TabStyle {
    fn new(
        active: bool,
        selected: bool,
        elevated: bool,
        background: Option<Hsla>,
        active_t: f32,
        selected_t: f32,
        hover_t: f32,
    ) -> Self {
        let fill_alpha = active_t.max(selected_t);
        let page_fill: Hsla = background.unwrap_or_else(|| color(theme::content()).into());
        let elevated_fill: Hsla = color(theme::elevated_tab()).into();
        let fill_color = if elevated {
            elevated_fill
        } else if active || active_t > 0.0 {
            page_fill
        } else {
            color(theme::surface()).into()
        };
        let fill_opacity = if elevated { 1.0 } else { fill_alpha };
        let ink_alpha = if elevated { 1.0 } else { fill_alpha };
        let title_ink = {
            let settled =
                crate::primitives::mix(color(theme::muted()), color(theme::text()), ink_alpha);
            crate::primitives::mix(
                settled,
                color(theme::text()),
                if active { 0.0 } else { hover_t },
            )
        };
        let icon_ink = if selected {
            color(theme::accent())
        } else if elevated {
            color(theme::text())
        } else {
            let idle = crate::primitives::mix(color(theme::dim()), color(theme::muted()), hover_t);
            crate::primitives::mix(idle, color(theme::text()), active_t)
        };
        Self {
            fill_color,
            fill_opacity,
            title_ink,
            icon_ink,
            page_fill,
            elevated_fill,
        }
    }
}

/// The sides of a tab whose bottom fillet is drawn: the strip shows through there because no
/// neighbouring tab has a fill.
#[derive(Clone, Copy)]
struct FilletSides {
    left: bool,
    right: bool,
}

fn tab_item(
    tab: TabItem,
    marker: Option<DropSlot>,
    sides: FilletSides,
    handlers: TabHandlers,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let TabHandlers {
        on_select,
        on_close,
        on_pin,
        on_move,
        on_hover,
        on_pane_drop,
        on_context,
        on_rename_cancel,
        on_drag_start,
    } = handlers;
    let TabItem {
        index,
        title,
        active,
        focused,
        strip_focused,
        selected,
        kind,
        preview,
        modified,
        conflict,
        swatch,
        closable,
        status,
        rename,
        background,
        elevated,
    } = tab;
    let renamable = rename.is_none();
    let drag_title = title.clone();
    let close = on_close.clone();
    let marked = marker.filter(|slot| slot.index == index);

    let id = ElementId::from(("tab", index));
    let active_t = crate::primitives::prop_progress(&id, "active", active, window, cx);
    let selected_t = crate::primitives::prop_progress(&id, "selected", selected, window, cx);
    let focus_t = crate::primitives::prop_progress(&id, "focused", focused, window, cx);
    let (hover_t, hover_handler) = crate::primitives::hover_progress(&id, window, cx);
    let style = TabStyle::new(
        active, selected, elevated, background, active_t, selected_t, hover_t,
    );
    let fill_color = style.fill_color;
    let fill_opacity = style.fill_opacity;
    let title_ink = style.title_ink;
    let icon_ink = style.icon_ink;
    let page_fill = style.page_fill;
    let elevated_fill = style.elevated_fill;
    let mut item = div()
        .id(id)
        .relative()
        .h(px(theme::TAB_STRIP_HEIGHT))
        .flex()
        .flex_row()
        // A tab keeps its width: the strip scrolls rather than squeezing every
        // title down to its icon.
        .flex_shrink_0()
        .items_center()
        .gap(px(9.0))
        .px(px(14.0))
        .text_size(px(13.0))
        .rounded_t(px(theme::TAB_RADIUS))
        .border_1()
        .border_color(color(theme::accent()).opacity(focus_t))
        .bg(fill_color.opacity(fill_opacity))
        .on_hover(hover_handler)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            if strip_focused {
                cx.stop_propagation();
            }
        })
        .on_mouse_down(
            MouseButton::Right,
            move |event: &gpui_kit::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                on_context(index, event.position, window, cx);
            },
        );
    if active {
        item = item.font_weight(FontWeight::SEMIBOLD);
    }

    let move_tab = on_move.clone();
    item = item.on_drop::<TabDrag>(move |drag, window, cx| {
        move_tab(drag.index, index, window, cx);
    });
    item = item.on_drop::<PaneDrag>(move |drag, window, cx| {
        on_pane_drop(drag, marked, window, cx);
    });
    item = track_drag_hover::<TabDrag, _>(
        item,
        index,
        Axis::Horizontal,
        marked.is_some(),
        on_hover.clone(),
    );
    item =
        track_drag_hover::<PaneDrag, _>(item, index, Axis::Horizontal, marked.is_some(), on_hover);

    if renamable {
        let select = on_select.clone();
        let pin = on_pin.clone();
        let drag_start = on_drag_start.clone();
        item = item
            .on_click(move |event, window, cx| {
                let shift = event.modifiers().shift;
                // A double click keeps the tab: a preview the user picked twice is a
                // file they mean to keep open.
                if !shift && event.click_count() >= 2 {
                    pin(index, window, cx);
                } else {
                    select(index, shift, window, cx);
                }
            })
            .on_drag(TabDrag { index }, move |_, offset, window, cx| {
                // The window watches the pointer from here: a tab let go of outside the
                // window opens a window of its own.
                drag_start(index, window, cx);
                cx.new(|_| DragGhost {
                    title: drag_title.clone(),
                    cursor_offset: offset,
                })
            });
    }

    let title_element: AnyElement = match rename {
        Some(input) => rename_field(input, on_rename_cancel),
        None => div()
            .min_w_0()
            .max_w(px(200.0))
            .text_ellipsis()
            .text_color(title_ink)
            // A preview wears its title in italic, the way VS Code marks the tab
            // the next file will replace.
            .when(preview, |this| this.italic())
            .child(title)
            .into_any_element(),
    };

    item = item
        .child(
            div()
                .flex()
                .items_center()
                .text_color(icon_ink)
                .child(tab_icon(kind, swatch)),
        )
        .child(title_element)
        .when(modified || conflict, |this| {
            this.child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(color(if conflict {
                        theme::error()
                    } else {
                        theme::muted()
                    })),
            )
        })
        .when_some(status, |this, status| {
            this.child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(color(status.tint())),
            )
        })
        .when((active || selected) && closable, |this| {
            let close_id = ElementId::from(("tab-close", index));
            let (hover, close_handler) = crate::primitives::hover_progress(&close_id, window, cx);
            this.child(tab_close_button(
                close_id,
                index,
                elevated,
                hover,
                close_handler,
                close,
            ))
        });

    if active && (sides.left || sides.right) {
        item = item.child(tab_fillets(
            if elevated { elevated_fill } else { page_fill },
            sides,
        ));
    }
    if let Some(slot) = marked {
        item = item.child(drop_line(slot.after, Axis::Horizontal));
    }

    item.test_support().into_any_element()
}
