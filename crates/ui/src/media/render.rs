//! Rendering for the media viewer pane: header, status row, read-only content, and the
//! top-level render tree.

use super::*;

impl MediaView {
    /// The media title bar: main controls on the left, centered file identity, file
    /// actions on the right.
    pub(super) fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let directory = self
            .path
            .parent()
            .map(|parent| SharedString::from(crate::settings::display_path(parent)))
            .unwrap_or_default();
        let left = match &self.content {
            Content::Image(_) => self.render_image_main_controls(cx),
            _ => div().into_any_element(),
        };
        let right = match &self.content {
            Content::Image(doc) if doc.is_raster() => self.render_image_actions(cx),
            _ => div().into_any_element(),
        };
        let centered = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(
                Icon::new(crate::file_icon::file_icon(&self.path))
                    .size(px(12.0))
                    .text_color(color(theme::dim())),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(13.5))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(color(theme::text()))
                    .child(self.name()),
            )
            .child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(px(12.0))
                    .text_color(color(theme::dim()))
                    .child(directory),
            );
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(34.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .child(left)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(centered.min_w_0()),
            )
            .child(right)
            .into_any_element()
    }

    pub(super) fn render_status_row(&self) -> Option<AnyElement> {
        let (icon, message, tint) = if let Some(error) = &self.error {
            (IconName::CircleAlert, error.clone(), theme::error())
        } else if let Some(busy) = &self.busy {
            (IconName::LoaderCircle, busy.clone(), theme::dim())
        } else if let Some(notice) = &self.notice {
            (IconName::Check, notice.clone(), theme::accent())
        } else {
            return None;
        };
        Some(status_card(icon, message, tint))
    }

    pub(super) fn render_read_only_body(&self, kind: ReadOnlyKind) -> AnyElement {
        let hint = match kind {
            ReadOnlyKind::Animated => "Animated image — playback is shown; editing is unavailable",
        };
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                img(self.path.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
            .child(floating_top(vec![status_card(
                IconName::Info,
                hint,
                theme::muted(),
            )]))
            .into_any_element()
    }
}

impl Render for MediaView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root =
            div()
                .id(("media-view", self.id))
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .rounded(px(theme::PANEL_RADIUS))
                .overflow_hidden()
                .bg(color(theme::content()))
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                    view.on_key(event, window, cx)
                }));

        let body = match &self.content {
            Content::Loading(message) => primitives::empty_state(
                IconName::LoaderCircle,
                "Loading",
                message.clone(),
                theme::muted(),
            )
            .into_any_element(),
            Content::Failed(message) => primitives::empty_state(
                IconName::CircleAlert,
                "Could not open the file",
                message.clone(),
                theme::error(),
            )
            .into_any_element(),
            Content::ReadOnly(kind) => self.render_read_only_body(*kind),
            Content::Image(_) => {
                let area = div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_image_body(cx));
                let mut top = Vec::new();
                if let Some(row) = self.render_adjust_row(cx) {
                    top.push(row);
                }
                if let Some(row) = self.render_crop_row(cx) {
                    top.push(row);
                }
                if let Some(row) = self.render_status_row() {
                    top.push(row);
                }
                let area = if top.is_empty() {
                    area
                } else {
                    area.child(floating_top(top))
                };
                area.into_any_element()
            }
            Content::Video(_) => {
                let mut view = div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_video_body());
                if let Some(row) = self.render_status_row() {
                    view = view.child(floating_top(vec![row]));
                }
                let bottom = vec![
                    self.render_video_trim_row(cx),
                    self.render_video_play_row(cx),
                ];
                view.child(floating_bottom(bottom)).into_any_element()
            }
            Content::Audio(_) => {
                let mut view = div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.render_audio_body());
                if let Some(row) = self.render_status_row() {
                    view = view.child(floating_top(vec![row]));
                }
                view.child(floating_bottom(vec![self.render_audio_transport(cx)]))
                    .into_any_element()
            }
        };
        let header = self.render_header(cx);
        root.child(body).child(header).into_any_element()
    }
}
