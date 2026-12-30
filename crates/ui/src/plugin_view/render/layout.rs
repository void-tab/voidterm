//! Layout and container renderers: columns, rows, grids, and sections.

use super::*;

impl PluginView {
    pub(super) fn render_container(
        &self,
        container: &Container,
        path: &str,
        row: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        mono: &SharedString,
    ) -> AnyElement {
        let children: Vec<AnyElement> = container
            .children
            .iter()
            .enumerate()
            .map(|(index, child)| {
                self.render_node(child, &format!("{path}.{index}"), window, cx, mono)
            })
            .collect();

        let mut el = if row {
            div().flex_row()
        } else {
            div().flex_col()
        };
        el = el
            .gap(px(container.gap.unwrap_or(8.0)))
            .when_some(container.align, align_items)
            .when_some(container.justify, justify_content);
        let id = self.element_id(path, "node", "");
        if container.scroll {
            let mut el = el.id(id);
            el = if row {
                el.overflow_x_scroll()
            } else {
                el.overflow_y_scroll().min_h_0()
            };
            el.children(children).into_any_element()
        } else {
            el.id(id).children(children).into_any_element()
        }
    }

    pub(super) fn render_grid(
        &self,
        grid: &Grid,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        mono: &SharedString,
    ) -> AnyElement {
        let children: Vec<AnyElement> = grid
            .children
            .iter()
            .enumerate()
            .map(|(index, child)| {
                self.render_node(child, &format!("{path}.{index}"), window, cx, mono)
            })
            .collect();
        div()
            .id(self.element_id(path, "grid", ""))
            .grid()
            .grid_cols(grid.columns as u16)
            .gap(px(8.0))
            .children(children)
            .into_any_element()
    }

    pub(super) fn render_section(
        &self,
        section: &Section,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        mono: &SharedString,
    ) -> AnyElement {
        let key = section.id.clone().unwrap_or_else(|| path.to_owned());
        let open = self
            .sections
            .get(&key)
            .copied()
            .unwrap_or_else(|| section.open.unwrap_or(true));
        let header = if section.collapsible {
            let weak = cx.weak_entity();
            let toggle_key = key.clone();
            let chevron = if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            primitives::tool_button(self.element_id(path, "section", &key))
                .icon(chevron)
                .label(section.title.clone())
                .compact()
                .on_click(move |_, window, cx| {
                    let toggle_key = toggle_key.clone();
                    emit(weak.clone(), window, cx, |this, _| {
                        let next = !this.sections.get(&toggle_key).copied().unwrap_or(true);
                        this.sections.insert(toggle_key.clone(), next);
                        None
                    });
                })
                .into_any_element()
        } else {
            Label::new(section.title.clone())
                .id(self.element_id(path, "section-label", ""))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(theme::text()))
                .into_any_element()
        };

        let mut card = primitives::card()
            .id(self.element_id(path, "section", ""))
            .child(primitives::card_header().child(header));
        if !section.collapsible || open {
            let body: Vec<AnyElement> = section
                .children
                .iter()
                .enumerate()
                .map(|(index, child)| {
                    self.render_node(child, &format!("{path}.{index}"), window, cx, mono)
                })
                .collect();
            card = card.child(
                primitives::card_body()
                    .child(div().w_full().flex().flex_col().gap(px(8.0)).children(body)),
            );
        }
        card.into_any_element()
    }
}
