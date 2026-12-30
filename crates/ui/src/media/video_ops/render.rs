//! The video viewer's controls: the play row, the trim row, and the frame body.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn render_video_play_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let Content::Video(doc) = &self.content else {
            return div().into_any_element();
        };
        let duration = doc.meta.duration;
        let display_position = doc.scrub.unwrap_or(doc.position);
        let play_label = if doc.playing { "Pause" } else { "Play" };
        let play_icon = if doc.playing {
            IconName::Pause
        } else {
            IconName::Play
        };
        let timeline_bounds = self.video.timeline_bounds.clone();
        let accent = Hsla::from(color(theme::accent()));
        let track_color = Hsla::from(color(theme::border()));
        let mut transparent = accent;
        transparent.a = 0.0;
        let mut trim_fill = accent;
        trim_fill.a = 0.18;
        let clip_in = doc.clip_in;
        let clip_out = doc.clip_out;
        let timeline = canvas(
            move |bounds, _, _| {
                timeline_bounds.set(Some(bounds));
            },
            move |bounds, _, window, _| {
                paint_timeline(
                    window,
                    bounds,
                    TimelinePaint {
                        duration,
                        position: display_position,
                        selection: Some((clip_in, clip_out)),
                        accent,
                        track_color,
                        transparent,
                        trim_fill,
                    },
                );
            },
        )
        .size_full();
        floating_controls()
            .w_full()
            .max_w(px(760.0))
            .child(
                primitives::tool_button(("media-play", self.id))
                    .icon(play_icon)
                    .label(play_label)
                    .floating()
                    .disabled(duration <= 0.0)
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, _, cx| view.toggle_video_play(cx)),
                    ),
            )
            .child(
                primitives::tool_button(("media-back", self.id))
                    .icon(IconName::SkipBack)
                    .floating()
                    .tooltip("Back 5 seconds (Left)")
                    .disabled(duration <= 0.0)
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, _, cx| view.video_step(-SEEK_STEP, cx)),
                    ),
            )
            .child(
                primitives::tool_button(("media-forward", self.id))
                    .icon(IconName::SkipForward)
                    .floating()
                    .tooltip("Forward 5 seconds (Right)")
                    .disabled(duration <= 0.0)
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, _, cx| view.video_step(SEEK_STEP, cx)),
                    ),
            )
            .child(
                floating_readout(format!(
                    "{} / {}",
                    video::format_time_precise(display_position),
                    video::format_time_precise(duration)
                ))
                .min_w(px(126.0)),
            )
            .child(
                floating_pill().flex_1().min_w(px(160.0)).child(
                    div()
                        .id(("media-timeline", self.id))
                        .relative()
                        .flex_1()
                        .min_w(px(100.0))
                        .h(px(TIMELINE_HEIGHT))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|view, event: &MouseDownEvent, window, cx| {
                                view.on_timeline_down(event, window, cx)
                            }),
                        )
                        .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                            view.on_timeline_move(event, cx)
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|view, event: &MouseUpEvent, _, cx| {
                                view.on_timeline_up(event, cx)
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|view, _: &MouseUpEvent, _, cx| {
                                view.finish_timeline_scrub(cx)
                            }),
                        )
                        .child(timeline),
                ),
            )
            .child(floating_pill().child(self.render_volume_control()))
            .into_any_element()
    }

    pub(in crate::media) fn render_video_trim_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let Content::Video(doc) = &self.content else {
            return div().into_any_element();
        };
        let duration = doc.meta.duration;
        let busy = self.busy.is_some();
        let clip_len = (doc.clip_out - doc.clip_in).max(0.0);
        let trimmed = doc.clip_in > 0.001 || doc.clip_out < duration - 0.001;
        let can_trim = duration > 0.0 && !busy;
        let time_chip = |seconds: f64| {
            floating_chip(video::format_time_precise(seconds))
                .font_family(crate::terminal_view::NERD_FAMILY)
                .text_color(color(theme::text()))
        };
        floating_controls()
            .w_full()
            .max_w(px(1040.0))
            .flex_wrap()
            .child(
                floating_pill()
                    .gap(px(6.0))
                    .child(
                        div()
                            .size(px(22.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .bg(color(theme::accent()).opacity(0.12))
                            .child(
                                Icon::new(IconName::Scissors)
                                    .size(px(12.0))
                                    .text_color(color(theme::accent())),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(color(theme::muted()))
                            .child("Clip"),
                    ),
            )
            .child(
                primitives::tool_button(("media-set-in", self.id))
                    .label("Start here")
                    .floating()
                    .disabled(!can_trim)
                    .tooltip("Set the clip start at the playhead (I or [)")
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.video_set_in(cx))),
            )
            .child(time_chip(doc.clip_in))
            .child(
                floating_pill().child(
                    div()
                        .text_size(px(11.0))
                        .text_color(color(theme::muted()))
                        .child("→"),
                ),
            )
            .child(
                primitives::tool_button(("media-set-out", self.id))
                    .label("End here")
                    .floating()
                    .disabled(!can_trim)
                    .tooltip("Set the clip end at the playhead (O or ])")
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.video_set_out(cx))),
            )
            .child(time_chip(doc.clip_out))
            .child(
                floating_pill().child(
                    div()
                        .text_size(px(11.0))
                        .text_color(color(theme::muted()))
                        .child(format!("{clip_len:.1}s")),
                ),
            )
            .child(
                primitives::tool_button(("media-reset-clip", self.id))
                    .label("Reset")
                    .floating()
                    .disabled(!can_trim || !trimmed)
                    .tooltip("Use the whole video as the clip")
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.video_reset_clip(cx))),
            )
            .child(
                floating_pill().child(
                    div()
                        .text_size(px(10.5))
                        .text_color(color(theme::dim()))
                        .child("Drag timeline handles to trim"),
                ),
            )
            .child(div().flex_1())
            .child(
                primitives::tool_button(("media-play-clip", self.id))
                    .icon(IconName::Play)
                    .label("Play clip")
                    .floating()
                    .disabled(!can_trim || clip_len < MIN_CLIP_SECONDS)
                    .tooltip("Play the clip selection once")
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.play_video_clip(cx))),
            )
            .child(
                primitives::tool_button(("media-save-frame", self.id))
                    .icon(IconName::ImageDown)
                    .label("Save frame")
                    .floating()
                    .disabled(busy || doc.frame.is_none())
                    .tooltip("Save the current frame as a PNG beside the video")
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.save_video_frame(cx))),
            )
            .child(
                primitives::tool_button(("media-export-clip", self.id))
                    .icon(IconName::Scissors)
                    .label("Export clip")
                    .primary()
                    .floating()
                    .disabled(busy || clip_len < MIN_CLIP_SECONDS)
                    .tooltip(format!(
                        "Export {} – {} as an MP4 beside the video",
                        video::format_time_precise(doc.clip_in),
                        video::format_time_precise(doc.clip_out)
                    ))
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, _, cx| view.export_video_clip(cx)),
                    ),
            )
            .into_any_element()
    }

    pub(in crate::media) fn render_video_body(&self) -> AnyElement {
        let Content::Video(doc) = &self.content else {
            return div().into_any_element();
        };
        let texture = doc.frame.clone();
        let natural = (doc.meta.width, doc.meta.height);
        let border = Hsla::from(color(theme::border()));
        let canvas_element = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let scale = contain_scale(bounds, natural);
                let rect = Bounds::new(
                    point(
                        bounds.origin.x + (bounds.size.width - px(natural.0 as f32 * scale)) / 2.0,
                        bounds.origin.y + (bounds.size.height - px(natural.1 as f32 * scale)) / 2.0,
                    ),
                    size(px(natural.0 as f32 * scale), px(natural.1 as f32 * scale)),
                );
                if let Some(texture) = texture
                    && let Err(error) = window.paint_image(
                        bounds,
                        rect,
                        image_corners(bounds, rect),
                        texture,
                        0,
                        false,
                    )
                {
                    tracing::debug!(%error, "media: video frame paint failed");
                }
                paint_outline(window, rect, border);
            },
        )
        .size_full();
        let mut body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(canvas_element);
        if doc.frame.is_none() {
            body = body.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(primitives::badge(
                        IconName::LoaderCircle,
                        "Loading video\u{2026}",
                        theme::muted(),
                    )),
            );
        }
        body.into_any_element()
    }
}
