//! Pane splitting, divider dragging, and dropping tabs or panes onto splits and the strip.

use super::*;

impl Workspace {
    /// Drag a divider: the pointer's share of the split becomes that split's ratio.
    pub(in crate::workspace) fn drag_split(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.tabs.split_drag.as_ref() else {
            return;
        };
        let (axis, path) = (drag.axis, drag.path.clone());
        let Some(bounds) = self.tabs.split_bounds.get(&path).cloned() else {
            return;
        };
        let (offset, extent) = match axis {
            Axis::Horizontal => (
                (position.x - bounds.origin.x).as_f32(),
                bounds.size.width.as_f32(),
            ),
            Axis::Vertical => (
                (position.y - bounds.origin.y).as_f32(),
                bounds.size.height.as_f32(),
            ),
        };
        if extent <= DIVIDER_SIZE {
            return;
        }
        // The divider's center, not its leading edge, should sit under the pointer.
        let offset = offset - DIVIDER_SIZE / 2.0;
        let extent = extent - DIVIDER_SIZE;
        let floor = (MIN_PANE / extent).min(0.5);
        let ratio = (offset / extent)
            .clamp(floor, 1.0 - floor)
            .clamp(0.05, 0.95);
        let Some(space) = self.spaces.active else {
            return;
        };
        let active = self.active_tab_of(space, cx);
        let changed = self.spaces.set.update(cx, |spaces, _| {
            spaces
                .get_mut(space)
                .and_then(|entry| entry.tabs.get_mut(active))
                .is_some_and(|tab| tab.root.set_ratio(&path, ratio))
        });
        if changed {
            cx.notify();
        }
    }

    /// Mouse-up anywhere: end a divider drag and clear any insertion line.
    pub(in crate::workspace) fn end_drag(&mut self, cx: &mut Context<Self>) {
        let split = self.tabs.split_drag.take().is_some();
        let drop = self.tabs.drop_mark.take().is_some();
        let pane = self.tabs.pane_drop.take().is_some();
        let space = self.tabs.pane_space_target.take().is_some();
        // A tab let go of inside the window stays where it was.
        let tab = self.tabs.dragging.take().is_some();
        let tree_target = self.content.tree.drop_target.take().is_some();
        if split || drop || pane || space || tab || tree_target {
            cx.notify();
        }
    }

    pub(in crate::workspace) fn split(
        &mut self,
        axis: Axis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        self.clear_shared_selection(cx);
        // Any pane can be split, the document included. With no focused pane, split the
        // tab's first one.
        let target = self
            .focused_pane(window, cx)
            .or_else(|| self.active_tab(cx).and_then(|tab| tab.root.first_pane()));
        let Some(target) = target else {
            return;
        };
        let Some(path) = self
            .active_tab(cx)
            .and_then(|tab| tab.root.path_of(&target))
        else {
            return;
        };
        let Some(fresh) = self.new_terminal_for_space(space, window, cx) else {
            return;
        };
        let active = self.active_tab_of(space, cx);
        self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return;
            };
            if let Some(tab) = entry.tabs.get_mut(active) {
                tab.root.split_at(&path, Pane::Terminal(fresh), axis, false);
            }
        });
        self.overlays.menu = None;
        cx.notify();
    }

    /// Activate the tab at `index`, then split its focused pane.
    pub(in crate::workspace) fn split_tab(
        &mut self,
        index: usize,
        axis: Axis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(index, window, cx);
        self.split(axis, window, cx);
    }

    /// A tab was dropped on a pane: remove it from the strip and split that pane with its
    /// content. The target tab stays active.
    pub(in crate::workspace) fn drop_tab_on_pane(
        &mut self,
        source: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drop) = self.tabs.pane_drop.take() else {
            cx.notify();
            return;
        };
        self.tabs.drop_mark = None;
        let Some(space) = self.spaces.active else {
            cx.notify();
            return;
        };
        // The tab the pane came from keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        if source >= count || drop.tab >= count || source == drop.tab {
            cx.notify();
            return;
        }
        let target = if source < drop.tab {
            drop.tab - 1
        } else {
            drop.tab
        };
        let focus = self.spaces.set.update(cx, |spaces, _| {
            let entry = spaces.get_mut(space)?;
            let tab = entry.tabs.remove(source);
            let focus = tab.root.first_pane();
            if let Some(target_tab) = entry.tabs.get_mut(target) {
                target_tab
                    .root
                    .split_at_node(&drop.path, tab.root, drop.axis, drop.before);
            }
            focus
        });
        self.set_active_tab(space, target);
        self.overlays.menu = None;
        // Focus the pane that just joined the tab.
        self.focus_pane(focus.as_ref(), window, cx);
        cx.notify();
    }

    /// A pane was dropped on the strip: pull it out of its split and make it a tab of its own
    /// at the insertion line. `None` appends after the last tab.
    pub(in crate::workspace) fn unsplit_pane(
        &mut self,
        drag: &PaneDrag,
        slot: Option<DropSlot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The strip's background reports no slot: fall back to the line the tab items painted.
        let slot = slot.or(match self.tabs.drop_mark {
            Some(DropMark::Tab(slot)) => Some(slot),
            _ => None,
        });
        self.tabs.drop_mark = None;
        self.tabs.pane_drop = None;
        let Some(space) = self.spaces.active else {
            cx.notify();
            return;
        };
        if drag.path.is_empty() {
            cx.notify();
            return;
        }
        if !self
            .spaces
            .set
            .read(cx)
            .get(space)
            .is_some_and(|entry| entry.id == drag.space_id)
        {
            cx.notify();
            return;
        }
        // The tab the pane left keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let active = self.active_tab_of(space, cx);
        if drag.tab != active {
            cx.notify();
            return;
        }
        let dropped = self.spaces.set.update(cx, |spaces, _| {
            let entry = spaces.get_mut(space)?;
            let tab = entry.tabs.get_mut(drag.tab)?;
            let pane = tab.root.remove_at(&drag.path)?;
            let insert = slot
                .map(|slot| (slot.index + usize::from(slot.after)).min(entry.tabs.len()))
                .unwrap_or(entry.tabs.len());
            entry.tabs.insert(insert, Tab::pane(pane.clone()));
            Some((pane, insert))
        });
        let Some((pane, insert)) = dropped else {
            cx.notify();
            return;
        };
        self.set_active_tab(space, insert);
        self.overlays.menu = None;
        self.focus_pane(Some(&pane), window, cx);
        cx.notify();
    }

    /// The pane under a dragged tab: preview the split it would make.
    pub(in crate::workspace) fn pane_drag_hover(
        &mut self,
        tab: usize,
        path: &[usize],
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        source: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let next = if bounds.contains(&position) && source != Some(tab) {
            let dx = ((position.x - bounds.origin.x).as_f32()
                / bounds.size.width.as_f32().max(1.0))
                * 2.0
                - 1.0;
            let dy = ((position.y - bounds.origin.y).as_f32()
                / bounds.size.height.as_f32().max(1.0))
                * 2.0
                - 1.0;
            let (axis, before) = if dx.abs() >= dy.abs() {
                (Axis::Horizontal, dx < 0.0)
            } else {
                (Axis::Vertical, dy < 0.0)
            };
            Some(PaneDrop {
                tab,
                path: path.to_vec(),
                axis,
                before,
            })
        } else if self
            .tabs
            .pane_drop
            .as_ref()
            .is_some_and(|drop| drop.tab == tab && drop.path == path)
        {
            None
        } else {
            self.tabs.pane_drop.clone()
        };
        if self.tabs.pane_drop != next {
            self.tabs.pane_drop = next;
            cx.notify();
        }
    }
}
