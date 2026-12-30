//! Clip selection and timeline interaction: trim handles, scrubbing, and the in/out points.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn video_set_in(&mut self, cx: &mut Context<Self>) {
        if let Content::Video(doc) = &mut self.content {
            let duration = doc.meta.duration;
            let max_in = if duration > MIN_CLIP_SECONDS {
                duration - MIN_CLIP_SECONDS
            } else {
                0.0
            };
            doc.clip_in = doc.position.clamp(0.0, max_in);
            if doc.clip_out <= doc.clip_in {
                doc.clip_out = duration;
            }
            if doc.stop_at.is_some() {
                doc.stop_at = Some(doc.clip_out);
            }
            self.notice = Some(SharedString::from(format!(
                "Clip starts at {}",
                video::format_time_precise(doc.clip_in)
            )));
            self.error = None;
        }
        cx.notify();
    }

    pub(in crate::media) fn video_set_out(&mut self, cx: &mut Context<Self>) {
        if let Content::Video(doc) = &mut self.content {
            let duration = doc.meta.duration;
            let min_out = (doc.clip_in + MIN_CLIP_SECONDS).min(duration);
            doc.clip_out = doc.position.clamp(min_out.min(duration), duration);
            if duration > 0.0 && doc.clip_out < doc.clip_in {
                doc.clip_in = 0.0;
            }
            if doc.stop_at.is_some() {
                doc.stop_at = Some(doc.clip_out);
            }
            self.notice = Some(SharedString::from(format!(
                "Clip ends at {}",
                video::format_time_precise(doc.clip_out)
            )));
            self.error = None;
        }
        cx.notify();
    }

    pub(in crate::media) fn video_reset_clip(&mut self, cx: &mut Context<Self>) {
        if let Content::Video(doc) = &mut self.content {
            let duration = doc.meta.duration.max(0.0);
            doc.clip_in = 0.0;
            doc.clip_out = duration;
            if doc.stop_at.is_some() {
                doc.stop_at = Some(duration);
            }
            self.notice = Some(SharedString::from("Clip selection reset"));
            self.error = None;
        }
        cx.notify();
    }

    pub(in crate::media) fn timeline_duration(&self) -> Option<f64> {
        match &self.content {
            Content::Video(doc) => Some(doc.meta.duration),
            Content::Audio(doc) => Some(doc.meta.duration),
            _ => None,
        }
    }

    pub(in crate::media) fn timeline_time(&self, position: Point<Pixels>) -> Option<f64> {
        let duration = self.timeline_duration()?;
        if duration <= 0.0 {
            return None;
        }
        let bounds = self.video.timeline_bounds.get()?;
        let width = bounds.size.width.as_f32();
        if width <= 0.0 {
            return None;
        }
        let fraction = ((position.x - bounds.origin.x).as_f32() / width).clamp(0.0, 1.0);
        Some(f64::from(fraction) * duration)
    }

    /// Which clip handle, if any, sits under the pointer.
    pub(in crate::media) fn trim_handle_at(&self, position: Point<Pixels>) -> Option<TrimDrag> {
        let Content::Video(doc) = &self.content else {
            return None;
        };
        let duration = doc.meta.duration;
        let bounds = self.video.timeline_bounds.get()?;
        let width = bounds.size.width.as_f32();
        if duration <= 0.0 || width <= 0.0 {
            return None;
        }
        let local_x = (position.x - bounds.origin.x).as_f32();
        let start_x = (doc.clip_in / duration).clamp(0.0, 1.0) as f32 * width;
        let end_x = (doc.clip_out / duration).clamp(0.0, 1.0) as f32 * width;
        let start_distance = (local_x - start_x).abs();
        let end_distance = (local_x - end_x).abs();
        if start_distance.min(end_distance) > TRIM_HANDLE_HIT_WIDTH {
            return None;
        }
        if start_distance <= end_distance {
            Some(TrimDrag::Start)
        } else {
            Some(TrimDrag::End)
        }
    }

    pub(in crate::media) fn update_trim_drag(
        &mut self,
        handle: TrimDrag,
        time: f64,
        cx: &mut Context<Self>,
    ) {
        let mut changed = false;
        if let Content::Video(doc) = &mut self.content {
            let duration = doc.meta.duration.max(0.0);
            let gap = MIN_CLIP_SECONDS.min(duration);
            match handle {
                TrimDrag::Start => {
                    let limit = (doc.clip_out - gap).max(0.0);
                    doc.clip_in = time.clamp(0.0, limit);
                }
                TrimDrag::End => {
                    let limit = (doc.clip_in + gap).min(duration);
                    doc.clip_out = time.clamp(limit, duration);
                }
            }
            if doc.stop_at.is_some() {
                doc.stop_at = Some(doc.clip_out);
            }
            changed = true;
        }
        if changed {
            self.error = None;
            self.notice = None;
            cx.notify();
        }
    }

    pub(in crate::media) fn on_timeline_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        self.focus.focus(window, cx);
        let Some(time) = self.timeline_time(event.position) else {
            return;
        };
        if let Some(handle) = self.trim_handle_at(event.position) {
            self.video.trim_drag = Some(handle);
            self.update_trim_drag(handle, time, cx);
            return;
        }
        let mut paused = false;
        match &mut self.content {
            Content::Video(doc) => {
                if doc.playing {
                    doc.playing = false;
                    doc.stream = None;
                    doc.audio = None;
                    doc.resume_after_scrub = true;
                    paused = true;
                }
                doc.scrubbing = true;
                doc.scrub = Some(time);
            }
            Content::Audio(doc) => {
                if doc.playing {
                    doc.playing = false;
                    if let Some(playback) = doc.playback.take() {
                        let duration = doc.meta.duration;
                        let position = playback.position();
                        doc.position = if duration > 0.0 {
                            position.min(duration)
                        } else {
                            position
                        };
                    }
                    doc.resume_after_scrub = true;
                    paused = true;
                }
                doc.scrubbing = true;
                doc.scrub = Some(time);
            }
            _ => return,
        }
        if paused {
            self.tick_running = false;
            self.tick_gen = self.tick_gen.wrapping_add(1);
        }
        cx.notify();
    }

    pub(in crate::media) fn on_timeline_move(
        &mut self,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.video.trim_drag {
            if let Some(time) = self.timeline_time(event.position) {
                self.update_trim_drag(handle, time, cx);
            }
            return;
        }
        let Some(time) = self.timeline_time(event.position) else {
            return;
        };
        match &mut self.content {
            Content::Video(doc) if doc.scrubbing => {
                doc.scrub = Some(time);
                cx.notify();
            }
            Content::Audio(doc) if doc.scrubbing => {
                doc.scrub = Some(time);
                cx.notify();
            }
            _ => {}
        }
    }

    pub(in crate::media) fn on_timeline_up(
        &mut self,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.video.trim_drag {
            if let Some(time) = self.timeline_time(event.position) {
                self.update_trim_drag(handle, time, cx);
            }
            self.video.trim_drag = None;
            cx.notify();
            return;
        }
        if let Some(time) = self.timeline_time(event.position) {
            match &mut self.content {
                Content::Video(doc) if doc.scrubbing => doc.scrub = Some(time),
                Content::Audio(doc) if doc.scrubbing => doc.scrub = Some(time),
                _ => {}
            }
        }
        self.finish_timeline_scrub(cx);
    }

    pub(in crate::media) fn finish_timeline_scrub(&mut self, cx: &mut Context<Self>) {
        match &self.content {
            Content::Video(_) => self.finish_video_scrub(cx),
            Content::Audio(_) => self.finish_audio_scrub(cx),
            _ => {}
        }
    }

    pub(in crate::media) fn finish_video_scrub(&mut self, cx: &mut Context<Self>) {
        let (target, resume_after_scrub) = {
            let Content::Video(doc) = &mut self.content else {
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
            self.seek_video_to(time, cx);
        } else if resume_after_scrub {
            let position = match &self.content {
                Content::Video(doc) => doc.position,
                _ => return,
            };
            self.start_video_stream(position, cx);
        }
        cx.notify();
    }
}
