//! Audio probing, playback, volume, and rendering.

use super::*;

impl MediaView {
    pub(super) fn begin_audio_probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revision = self.revision.wrapping_add(1);
        let revision = self.revision;
        self.reset_view_state();
        self.content = Content::Loading(SharedString::from("Reading audio…"));
        let path = self.path.clone();
        cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { audio::probe(&path) })
                .await;
            cx.update(|_window, cx| {
                view.update(cx, |view, cx| {
                    if view.revision == revision {
                        view.audio_probed(result, cx);
                    }
                })
                .ok();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn audio_probed(
        &mut self,
        result: Result<AudioMeta, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(meta) => {
                self.content = Content::Audio(AudioDoc::new(meta));
                self.error = None;
            }
            Err(error) => {
                self.content = Content::Failed(SharedString::from(error));
            }
        }
        cx.notify();
    }

    pub(super) fn start_audio_playback(&mut self, from: f64, cx: &mut Context<Self>) {
        let duration = match &self.content {
            Content::Audio(doc) => doc.meta.duration,
            _ => return,
        };
        let from = if duration > 0.0 {
            from.clamp(0.0, duration)
        } else {
            from.max(0.0)
        };
        let path = self.path.clone();
        let volume = self.audio.volume;
        match Playback::start(&path, from, volume) {
            Ok(playback) => {
                if let Content::Audio(doc) = &mut self.content {
                    doc.playback = Some(playback);
                    doc.position = from;
                    doc.playing = true;
                    doc.scrub = None;
                }
                self.error = None;
                self.ensure_tick(cx);
            }
            Err(error) => {
                if let Content::Audio(doc) = &mut self.content {
                    doc.playback = None;
                    doc.playing = false;
                }
                self.tick_running = false;
                self.tick_gen = self.tick_gen.wrapping_add(1);
                self.error = Some(SharedString::from(error));
            }
        }
        cx.notify();
    }

    pub(super) fn audio_tick(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        if generation != self.tick_gen {
            return false;
        }
        let Content::Audio(doc) = &mut self.content else {
            self.tick_running = false;
            return false;
        };
        if !doc.playing {
            self.tick_running = false;
            return false;
        }
        let Some(status) = doc.playback.as_mut().map(Playback::poll) else {
            doc.playing = false;
            self.tick_running = false;
            return false;
        };
        let duration = doc.meta.duration;
        let mut failure = None;
        let keep = match status {
            PlaybackStatus::Playing => {
                let position = doc
                    .playback
                    .as_ref()
                    .map(Playback::position)
                    .unwrap_or(doc.position);
                doc.position = if duration > 0.0 {
                    position.min(duration)
                } else {
                    position
                };
                true
            }
            PlaybackStatus::Ended => {
                doc.playback = None;
                doc.playing = false;
                if duration > 0.0 {
                    doc.position = duration;
                }
                false
            }
            PlaybackStatus::Failed(error) => {
                doc.playback = None;
                doc.playing = false;
                failure = Some(error);
                false
            }
        };
        if let Some(error) = failure {
            self.error = Some(SharedString::from(error));
        }
        if !keep {
            self.tick_running = false;
            self.tick_gen = self.tick_gen.wrapping_add(1);
        }
        cx.notify();
        keep
    }

    pub(super) fn pause_audio(&mut self) -> bool {
        let Content::Audio(doc) = &mut self.content else {
            return false;
        };
        if !doc.playing {
            return false;
        }
        let duration = doc.meta.duration;
        if let Some(playback) = doc.playback.take() {
            let position = playback.position();
            doc.position = if duration > 0.0 {
                position.min(duration)
            } else {
                position
            };
        }
        doc.playing = false;
        doc.scrub = None;
        doc.scrubbing = false;
        doc.resume_after_scrub = false;
        self.tick_running = false;
        self.tick_gen = self.tick_gen.wrapping_add(1);
        true
    }

    pub(super) fn toggle_audio_play(&mut self, cx: &mut Context<Self>) {
        if self.pause_audio() {
            cx.notify();
            return;
        }
        let start = match &mut self.content {
            Content::Audio(doc) => {
                let duration = doc.meta.duration;
                if duration > 0.0 && doc.position >= duration - 0.05 {
                    doc.position = 0.0;
                }
                doc.scrub = None;
                Some(doc.position)
            }
            _ => None,
        };
        if let Some(position) = start {
            self.start_audio_playback(position, cx);
        }
    }

    pub(super) fn seek_audio_to(&mut self, time: f64, cx: &mut Context<Self>) {
        let (target, resume) = {
            let Content::Audio(doc) = &mut self.content else {
                return;
            };
            let duration = doc.meta.duration;
            let target = if duration > 0.0 {
                time.clamp(0.0, duration)
            } else {
                time.max(0.0)
            };
            doc.scrub = None;
            doc.scrubbing = false;
            doc.playback = None;
            doc.position = target;
            let at_end = doc.playing && duration > 0.0 && target >= duration - 0.05;
            if at_end {
                doc.playing = false;
                self.tick_running = false;
                self.tick_gen = self.tick_gen.wrapping_add(1);
            }
            (target, doc.playing)
        };
        if resume {
            self.start_audio_playback(target, cx);
        }
        cx.notify();
    }

    pub(super) fn audio_step(&mut self, delta: f64, cx: &mut Context<Self>) {
        let position = match &self.content {
            Content::Audio(doc) => doc.position + delta,
            _ => return,
        };
        self.seek_audio_to(position, cx);
    }

    pub(super) fn set_volume(&mut self, value: f32, commit: bool, cx: &mut Context<Self>) {
        let value = value.clamp(0.0, 100.0);
        if !commit && (self.audio.volume - value).abs() < 0.01 {
            return;
        }
        self.audio.volume = value;
        if commit {
            self.commit_volume(cx);
        } else {
            cx.notify();
        }
    }

    /// Restart any running audio with the new volume.
    pub(super) fn commit_volume(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let volume = self.audio.volume;
        let mut playback_error = None;
        let mut notice = None;
        let mut stop_tick = false;
        match &mut self.content {
            Content::Audio(doc) if doc.playing => {
                let duration = doc.meta.duration;
                let position = doc
                    .playback
                    .as_ref()
                    .map(Playback::position)
                    .unwrap_or(doc.position);
                let position = if duration > 0.0 {
                    position.min(duration)
                } else {
                    position
                };
                doc.position = position;
                doc.playback = None;
                match Playback::start(&path, position, volume) {
                    Ok(playback) => doc.playback = Some(playback),
                    Err(error) => {
                        doc.playing = false;
                        playback_error = Some(error);
                        stop_tick = true;
                    }
                }
            }
            Content::Video(doc) if doc.playing && doc.meta.has_audio => {
                match Playback::start(&path, doc.position, volume) {
                    Ok(playback) => doc.audio = Some(playback),
                    Err(error) => {
                        doc.audio = None;
                        notice = Some(SharedString::from(format!(
                            "Playing without sound: {error}"
                        )));
                    }
                }
            }
            _ => {}
        }
        if let Some(error) = playback_error {
            self.error = Some(SharedString::from(error));
        }
        if let Some(notice) = notice {
            self.notice = Some(notice);
        }
        if stop_tick {
            self.tick_running = false;
            self.tick_gen = self.tick_gen.wrapping_add(1);
        }
        cx.notify();
    }

    pub(super) fn adjust_volume(
        &mut self,
        delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = (self.audio.volume + delta).clamp(0.0, 100.0);
        self.audio.volume = value;
        self.audio
            .volume_slider
            .update(cx, |state, cx| state.set_value(value, window, cx));
        self.commit_volume(cx);
    }

    pub(super) fn finish_audio_scrub(&mut self, cx: &mut Context<Self>) {
        let (target, resume_after_scrub) = {
            let Content::Audio(doc) = &mut self.content else {
                return;
            };
            if !doc.scrubbing && doc.scrub.is_none() {
                return;
            }
            doc.scrubbing = false;
            let target = doc.scrub.take();
            let resume = std::mem::take(&mut doc.resume_after_scrub);
            if let Some(time) = target {
                let duration = doc.meta.duration;
                doc.position = if duration > 0.0 {
                    time.clamp(0.0, duration)
                } else {
                    time.max(0.0)
                };
            }
            if resume {
                doc.playing = true;
            }
            (target, resume)
        };
        if let Some(time) = target {
            self.seek_audio_to(time, cx);
        } else if resume_after_scrub {
            let position = match &self.content {
                Content::Audio(doc) => doc.position,
                _ => return,
            };
            self.start_audio_playback(position, cx);
        }
        cx.notify();
    }

    pub(super) fn render_volume_control(&self) -> AnyElement {
        let icon = if self.audio.volume <= 0.0 {
            IconName::VolumeX
        } else if self.audio.volume < 50.0 {
            IconName::Volume1
        } else {
            IconName::Volume2
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0()
            .child(
                Icon::new(icon)
                    .size(px(14.0))
                    .text_color(color(theme::muted())),
            )
            .child(
                div()
                    .w(px(76.0))
                    .child(Slider::new(&self.audio.volume_slider).w_full()),
            )
            .child(
                div()
                    .w(px(34.0))
                    .flex()
                    .justify_end()
                    .text_size(px(11.0))
                    .text_color(color(theme::muted()))
                    .child(format!("{:.0}%", self.audio.volume)),
            )
            .into_any_element()
    }

    pub(super) fn render_audio_transport(&self, cx: &mut Context<Self>) -> AnyElement {
        let Content::Audio(doc) = &self.content else {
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
        trim_fill.a = 0.0;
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
                        selection: None,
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
                primitives::tool_button(("media-audio-play", self.id))
                    .icon(play_icon)
                    .label(play_label)
                    .floating()
                    .disabled(duration <= 0.0)
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, _, cx| view.toggle_audio_play(cx)),
                    ),
            )
            .child(
                primitives::tool_button(("media-audio-back", self.id))
                    .icon(IconName::SkipBack)
                    .floating()
                    .tooltip("Back 5 seconds (Left)")
                    .disabled(duration <= 0.0)
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, _, cx| view.audio_step(-SEEK_STEP, cx)),
                    ),
            )
            .child(
                primitives::tool_button(("media-audio-forward", self.id))
                    .icon(IconName::SkipForward)
                    .floating()
                    .tooltip("Forward 5 seconds (Right)")
                    .disabled(duration <= 0.0)
                    .on_click(
                        cx.listener(|view, _: &ClickEvent, _, cx| view.audio_step(SEEK_STEP, cx)),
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
                floating_pill().flex_1().min_w(px(180.0)).child(
                    div()
                        .id(("media-audio-timeline", self.id))
                        .relative()
                        .flex_1()
                        .min_w(px(140.0))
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

    pub(super) fn render_audio_body(&self) -> AnyElement {
        let Content::Audio(doc) = &self.content else {
            return div().into_any_element();
        };
        let title = doc.meta.title.clone().unwrap_or_else(|| self.file_name());
        let byline = doc.meta.byline();
        let summary = doc.meta.summary();
        let mut meta = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .justify_center()
            .gap(px(6.0));
        for part in summary.split(" · ") {
            meta = meta.child(primitives::chip(part.to_owned()));
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.0))
                    .px(px(24.0))
                    .pb(px(76.0))
                    .child(
                        div()
                            .size(px(92.0))
                            .rounded(px(22.0))
                            .bg(color(theme::accent()).opacity(0.10))
                            .border_1()
                            .border_color(color(theme::accent()).opacity(0.18))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::FileMusic)
                                    .size(px(38.0))
                                    .text_color(color(theme::accent())),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(560.0))
                            .text_center()
                            .text_size(px(21.0))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(color(theme::text()))
                            .child(title),
                    )
                    .when_some(byline, |this, byline| {
                        this.child(
                            div()
                                .text_size(px(13.0))
                                .text_color(color(theme::muted()))
                                .child(byline),
                        )
                    })
                    .child(meta)
                    .child(
                        div()
                            .mt(px(8.0))
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .justify_center()
                            .gap(px(14.0))
                            .child(primitives::key_hint(&["Space"], "play / pause"))
                            .child(primitives::key_hint(&["\u{2190}", "\u{2192}"], "seek 5s"))
                            .child(primitives::key_hint(&["\u{2191}", "\u{2193}"], "volume")),
                    ),
            )
            .into_any_element()
    }
}
