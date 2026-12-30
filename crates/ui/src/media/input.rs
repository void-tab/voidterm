//! Keyboard handling for the media viewer pane.

use super::*;

impl MediaView {
    pub(super) fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let command = modifiers.control || modifiers.platform;
        let video_fps = match &self.content {
            Content::Video(doc) => Some(doc.meta.stream_fps().max(1.0)),
            _ => None,
        };
        let is_image = matches!(&self.content, Content::Image(_));
        if is_image {
            if command && key == "s" {
                cx.stop_propagation();
                self.save_image(window, cx);
                return;
            }
            if command && (key == "0" || key == ")") {
                cx.stop_propagation();
                self.set_fit(cx);
                return;
            }
            if command && (key == "1" || key == "!") {
                cx.stop_propagation();
                self.set_actual(cx);
                return;
            }
            if command && (key == "=" || key == "+") {
                cx.stop_propagation();
                self.zoom_by(ZOOM_STEP, None, cx);
                return;
            }
            if command && (key == "-" || key == "_") {
                cx.stop_propagation();
                self.zoom_by(1.0 / ZOOM_STEP, None, cx);
                return;
            }
            if !command && self.image.crop_mode {
                if key == "escape" {
                    cx.stop_propagation();
                    self.cancel_crop(cx);
                    return;
                }
                if key == "enter" {
                    cx.stop_propagation();
                    self.apply_crop(cx);
                    return;
                }
            }
            if !command {
                match key {
                    "left" => self.pan_by(PAN_STEP, 0.0, cx),
                    "right" => self.pan_by(-PAN_STEP, 0.0, cx),
                    "up" => self.pan_by(0.0, PAN_STEP, cx),
                    "down" => self.pan_by(0.0, -PAN_STEP, cx),
                    _ => {}
                }
                if !self.image.crop_mode {
                    match key {
                        "c" => self.toggle_crop(cx),
                        "r" => self.apply_edit(
                            if modifiers.shift {
                                ImageEdit::RotateCcw
                            } else {
                                ImageEdit::RotateCw
                            },
                            cx,
                        ),
                        "h" => self.apply_edit(ImageEdit::FlipHorizontal, cx),
                        "v" => self.apply_edit(ImageEdit::FlipVertical, cx),
                        _ => {}
                    }
                }
            }
            return;
        }
        let is_video = matches!(&self.content, Content::Video(_));
        let is_audio = matches!(&self.content, Content::Audio(_));
        if !is_video && !is_audio {
            return;
        }
        if command {
            return;
        }
        match key {
            "space" => {
                cx.stop_propagation();
                if is_video {
                    self.toggle_video_play(cx);
                } else {
                    self.toggle_audio_play(cx);
                }
            }
            "up" => {
                cx.stop_propagation();
                self.adjust_volume(5.0, window, cx);
            }
            "down" => {
                cx.stop_propagation();
                self.adjust_volume(-5.0, window, cx);
            }
            "left" => {
                cx.stop_propagation();
                if is_video {
                    self.video_step(-SEEK_STEP, cx);
                } else {
                    self.audio_step(-SEEK_STEP, cx);
                }
            }
            "right" => {
                cx.stop_propagation();
                if is_video {
                    self.video_step(SEEK_STEP, cx);
                } else {
                    self.audio_step(SEEK_STEP, cx);
                }
            }
            "home" | "end" => {
                cx.stop_propagation();
                let target = if key == "home" {
                    0.0
                } else {
                    self.timeline_duration().unwrap_or(0.0)
                };
                if is_video {
                    self.seek_video_to(target, cx);
                } else {
                    self.seek_audio_to(target, cx);
                }
            }
            "," | "<" if is_video => {
                cx.stop_propagation();
                self.pause_video();
                self.video_step(-1.0 / video_fps.unwrap_or(30.0), cx);
            }
            "." | ">" if is_video => {
                cx.stop_propagation();
                self.pause_video();
                self.video_step(1.0 / video_fps.unwrap_or(30.0), cx);
            }
            "[" | "i" if is_video => {
                cx.stop_propagation();
                self.video_set_in(cx);
            }
            "]" | "o" if is_video => {
                cx.stop_propagation();
                self.video_set_out(cx);
            }
            _ => {}
        }
    }
}
