//! Frame-stream playback, audio hand-off, seeking, and clip export.
//!
//! Playback streams decoded frames on the media tick; audio runs through `ffplay` and clip
//! export through `ffmpeg`, both as short background jobs.

use super::super::*;

impl MediaView {
    pub(in crate::media) fn start_video_stream(&mut self, from: f64, cx: &mut Context<Self>) {
        let meta = match &self.content {
            Content::Video(doc) => doc.meta.clone(),
            _ => return,
        };
        let path = self.path.clone();
        let volume = self.audio.volume;
        match FrameStream::start(&path, from, &meta) {
            Ok(stream) => {
                let audio = if meta.has_audio {
                    match Playback::start(&path, from, volume) {
                        Ok(playback) => Some(playback),
                        Err(error) => {
                            self.notice = Some(SharedString::from(format!(
                                "Playing without sound: {error}"
                            )));
                            None
                        }
                    }
                } else {
                    None
                };
                if let Content::Video(doc) = &mut self.content {
                    doc.stream = Some(stream);
                    doc.audio = audio;
                    doc.position = from;
                    doc.stream_frames_seen = 0;
                }
                self.error = None;
                self.ensure_tick(cx);
            }
            Err(error) => {
                if let Content::Video(doc) = &mut self.content {
                    doc.playing = false;
                    doc.stream = None;
                    doc.audio = None;
                }
                self.tick_running = false;
                self.tick_gen = self.tick_gen.wrapping_add(1);
                self.error = Some(SharedString::from(error));
            }
        }
        cx.notify();
    }

    pub(in crate::media) fn video_tick(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        if generation != self.tick_gen {
            return false;
        }
        let Content::Video(doc) = &mut self.content else {
            self.tick_running = false;
            return false;
        };
        if !doc.playing {
            self.tick_running = false;
            return false;
        }
        let Some(stream) = doc.stream.as_ref() else {
            doc.playing = false;
            self.tick_running = false;
            return false;
        };
        let width = stream.width;
        let height = stream.height;
        let fps = stream.fps;
        let start_time = stream.start_time;
        let (frames, ended) = stream.drain(FRAMES_PER_TICK);
        let count = frames.len();
        let latest = frames.into_iter().last();
        let mut changed = false;
        if let Some(frame) = latest
            && let Some(texture) = video::frame_texture(width, height, frame.pixels)
        {
            doc.frame = Some(texture);
            let duration = doc.meta.duration;
            let position = start_time + frame.index as f64 / fps;
            doc.position = if duration > 0.0 {
                position.min(duration)
            } else {
                position
            };
            doc.stream_frames_seen = doc.stream_frames_seen.saturating_add(count as u64);
            changed = true;
        }
        let mut audio_notice = None;
        let mut stop = false;
        let audio_status = doc.audio.as_mut().map(Playback::poll);
        match audio_status {
            Some(PlaybackStatus::Playing) | None => {}
            Some(PlaybackStatus::Ended) => doc.audio = None,
            Some(PlaybackStatus::Failed(error)) => {
                doc.audio = None;
                audio_notice = Some(SharedString::from(format!(
                    "Playing without sound: {error}"
                )));
            }
        }
        if let Some(end) = doc.stop_at
            && doc.position >= end - 0.001
        {
            doc.position = end;
            doc.stop_at = None;
            doc.stream = None;
            doc.audio = None;
            doc.playing = false;
            stop = true;
        }
        if ended && !stop {
            let duration = doc.meta.duration;
            if duration > 0.0 && doc.position >= duration - 0.1 {
                doc.position = duration;
            }
            if doc.stream_frames_seen == 0 && doc.frame.is_none() {
                self.error = Some(SharedString::from("The video could not be decoded"));
            }
            doc.stop_at = None;
            doc.stream = None;
            doc.audio = None;
            doc.playing = false;
            stop = true;
        }
        if let Some(notice) = audio_notice {
            self.notice = Some(notice);
        }
        if stop {
            self.tick_running = false;
            self.tick_gen = self.tick_gen.wrapping_add(1);
        }
        if changed || stop {
            cx.notify();
        }
        !stop
    }

    pub(in crate::media) fn seek_video_to(&mut self, time: f64, cx: &mut Context<Self>) {
        let (target, resume) = {
            let Content::Video(doc) = &mut self.content else {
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
            doc.stream = None;
            doc.audio = None;
            doc.position = target;
            let limit = doc.stop_at.unwrap_or(duration);
            let at_end = doc.playing && duration > 0.0 && target >= limit - 0.05;
            if at_end {
                doc.playing = false;
                self.tick_running = false;
                self.tick_gen = self.tick_gen.wrapping_add(1);
            }
            (target, doc.playing)
        };
        if resume {
            self.start_video_stream(target, cx);
        } else {
            self.request_video_frame(target, cx);
        }
        cx.notify();
    }

    pub(in crate::media) fn pause_video(&mut self) -> bool {
        let Content::Video(doc) = &mut self.content else {
            return false;
        };
        if !doc.playing {
            return false;
        }
        doc.playing = false;
        doc.stream = None;
        doc.audio = None;
        doc.stop_at = None;
        doc.scrub = None;
        doc.scrubbing = false;
        doc.resume_after_scrub = false;
        self.tick_running = false;
        self.tick_gen = self.tick_gen.wrapping_add(1);
        true
    }

    pub(in crate::media) fn toggle_video_play(&mut self, cx: &mut Context<Self>) {
        if self.pause_video() {
            cx.notify();
            return;
        }
        let start_at = match &mut self.content {
            Content::Video(doc) => {
                let duration = doc.meta.duration;
                if duration > 0.0 && doc.position >= duration - 0.05 {
                    doc.position = 0.0;
                }
                doc.playing = true;
                doc.stop_at = None;
                doc.scrub = None;
                Some(doc.position)
            }
            _ => None,
        };
        if let Some(position) = start_at {
            self.start_video_stream(position, cx);
        }
    }

    pub(in crate::media) fn play_video_clip(&mut self, cx: &mut Context<Self>) {
        let (start, end, duration) = match &self.content {
            Content::Video(doc) => (doc.clip_in, doc.clip_out, doc.meta.duration),
            _ => return,
        };
        if duration <= 0.0 || end - start < MIN_CLIP_SECONDS {
            return;
        }
        self.pause_video();
        if let Content::Video(doc) = &mut self.content {
            doc.playing = true;
            doc.stop_at = Some(end);
            doc.position = start;
            doc.scrub = None;
        }
        self.start_video_stream(start, cx);
    }

    pub(in crate::media) fn video_step(&mut self, delta: f64, cx: &mut Context<Self>) {
        let position = match &self.content {
            Content::Video(doc) => doc.position + delta,
            _ => return,
        };
        self.seek_video_to(position, cx);
    }

    pub(in crate::media) fn export_video_clip(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let (start, end) = match &self.content {
            Content::Video(doc) => (doc.clip_in, doc.clip_out),
            _ => return,
        };
        self.busy = Some(SharedString::from("Exporting clip…"));
        self.error = None;
        self.notice = None;
        let path = self.path.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { video::export_clip(&path, start, end) })
                .await;
            view.update(cx, |view, cx| {
                view.busy = None;
                match result {
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        view.notice = Some(SharedString::from(format!("Exported {name}")));
                        view.error = None;
                    }
                    Err(error) => {
                        view.error = Some(SharedString::from(error));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}
