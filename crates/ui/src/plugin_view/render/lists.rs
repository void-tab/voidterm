//! List and table renderers.

use super::*;

impl PluginView {
    pub(super) fn render_list(
        &self,
        list: &ListView,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.lists.get(&list.id).cloned().flatten();
        let rows: Vec<AnyElement> = list
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                self.render_list_item(
                    list,
                    item,
                    selected.as_deref() == Some(item.id.as_str()),
                    &format!("{path}.{index}"),
                    cx,
                )
            })
            .collect();

        div()
            .id(self.element_id(path, "list", &list.id))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .rounded(px(theme::RADIUS + 2.0))
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::surface()))
            .children(rows)
            .into_any_element()
    }

    fn render_list_item(
        &self,
        list: &ListView,
        item: &ListItem,
        selected: bool,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut details = Vec::new();
        details.push(
            div()
                .min_w_0()
                .text_ellipsis()
                .text_size(px(13.5))
                .text_color(color(theme::text()))
                .child(item.title.clone())
                .into_any_element(),
        );
        if let Some(subtitle) = &item.subtitle {
            details.push(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(color(theme::muted()))
                    .child(subtitle.clone())
                    .into_any_element(),
            );
        }
        if let Some(badge) = &item.badge {
            details.push(
                div()
                    .flex()
                    .flex_row()
                    .pt(px(2.0))
                    .child(self.badge(badge, item.status, path))
                    .into_any_element(),
            );
        }

        // The mark, the way a space row carries one: the shape in the row's own color.
        let mut leading = Vec::new();
        if let Some(mark) = &item.mark {
            let shape = match mark.shape {
                plugin::view::MarkShape::Circle => MarkShape::Circle,
                plugin::view::MarkShape::Square => MarkShape::Square,
                plugin::view::MarkShape::Triangle => MarkShape::Triangle,
                plugin::view::MarkShape::Pentagon => MarkShape::Pentagon,
            };
            let slug = mark.swatch.as_deref().unwrap_or(item.id.as_str());
            leading.push(
                div()
                    .id(self.element_id(path, "mark", &item.id))
                    .flex_shrink_0()
                    .test_support()
                    .child(crate::marks::row_mark(shape, theme::swatch(slug), 12.0))
                    .into_any_element(),
            );
        }
        if let Some(icon) = &item.icon
            && let Some(icon) = icon_for(icon, 14.0, theme::muted())
        {
            leading.push(icon.into_any_element());
        }

        let actions: Vec<AnyElement> = item
            .actions
            .iter()
            .enumerate()
            .map(|(index, action)| {
                let weak = cx.weak_entity();
                let list_id = list.id.clone();
                let item_id = item.id.clone();
                let action_id = action.id.clone();
                let label = action.label.clone();
                let mut button = plugin_button(
                    self.element_id(&format!("{path}.a{index}"), "action", &action.id),
                    action.variant,
                    true,
                )
                .label(label);
                if let Some(icon) = &action.icon
                    && let Some(icon) = icon_for(icon, 12.0, button_icon_tint(action.variant))
                {
                    button = button.leading(icon);
                }
                button
                    .on_click(emit_click(weak, move |this| ViewEvent::ListAction {
                        pane: this.prefix.clone(),
                        element: list_id.clone(),
                        item: item_id.clone(),
                        action: action_id.clone(),
                    }))
                    .into_any_element()
            })
            .collect();

        let action_group = if actions.is_empty() {
            None
        } else {
            Some(
                div()
                    .flex()
                    .gap(px(4.0))
                    .children(actions)
                    .into_any_element(),
            )
        };

        // The status dot sits at the end of the row, the way a space row carries one.
        let status_dot = item.status.map(|status| {
            div()
                .size(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(color(tone_color(Some(status))))
                .into_any_element()
        });

        let row = div()
            .w_full()
            .min_h(px(46.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(theme::RADIUS))
            .cursor_pointer()
            .when(selected, |row| row.bg(color(theme::surface_hover())))
            .hover(move |style| style.bg(color(theme::surface_hover())));

        let list_id = list.id.clone();
        let item_id = item.id.clone();
        let weak = cx.weak_entity();
        row.id(self.element_id(path, "item", &item.id))
            .on_click(move |_, window, cx| {
                let list_id = list_id.clone();
                let item_id = item_id.clone();
                emit(weak.clone(), window, cx, move |this, _| {
                    this.lists.insert(list_id.clone(), Some(item_id.clone()));
                    Some(ViewEvent::ListSelect {
                        pane: this.prefix.clone(),
                        element: list_id.clone(),
                        item: item_id.clone(),
                    })
                });
            })
            .children(leading)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(details),
            )
            .children(status_dot)
            .children(action_group)
            .into_any_element()
    }

    pub(super) fn render_table(
        &self,
        table: &TableView,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header_cells: Vec<AnyElement> = table
            .columns
            .iter()
            .map(|column| {
                let cell = table_cell()
                    .text_size(px(theme::SMALL_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(theme::muted()))
                    .child(column.title.clone());
                align_cell(table_cell_width(cell, column.width), column.align).into_any_element()
            })
            .collect();

        let mut rows = Vec::new();
        for (row_index, row) in table.rows.iter().enumerate() {
            let mut cells = Vec::new();
            for (column_index, value) in row.iter().enumerate() {
                let column = &table.columns[column_index];
                let cell = table_cell()
                    .text_size(px(theme::UI_SIZE))
                    .text_color(color(theme::text()))
                    .child(value.clone());
                let cell = align_cell(table_cell_width(cell, column.width), column.align);
                let weak = cx.weak_entity();
                let table_id = table.id.clone();
                let column_id = column.id.clone();
                cells.push(
                    cell.id(self.element_id(
                        &format!("{path}.r{row_index}.c{column_index}"),
                        "cell",
                        &column.id,
                    ))
                    .cursor_pointer()
                    .on_click(emit_click(weak, move |this| ViewEvent::TableSelect {
                        pane: this.prefix.clone(),
                        element: table_id.clone(),
                        row: row_index,
                        column: column_id.clone(),
                    }))
                    .into_any_element(),
                );
            }
            rows.push(
                div()
                    .id(self.element_id(path, "row", &row_index.to_string()))
                    .w_full()
                    .flex()
                    .border_b_1()
                    .border_color(color(theme::border()))
                    .hover(|style| style.bg(color(theme::surface_hover())))
                    .children(cells)
                    .into_any_element(),
            );
        }

        div()
            .id(self.element_id(path, "table", &table.id))
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS + 2.0))
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::surface()))
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .flex()
                    .bg(color(theme::doc_table_head()))
                    .border_b_1()
                    .border_color(color(theme::border()))
                    .children(header_cells),
            )
            .children(rows)
            .into_any_element()
    }
}
