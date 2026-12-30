//! A live debug sheet for the window's shared UI primitives.
//!
//! Run it with `cargo run -p ui --example primitives`. Every control reads the active
//! palette, so the sheet includes a compact palette stepper for checking light and dark
//! palettes without opening the settings dialog.
//!
//! The window's state lives here, the header strip, specimen sections, and layout in
//! [`sections`], and the shared row and field helpers in [`helpers`]. The render test
//! lives in its own `tests` module.

mod helpers;
mod sections;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::prelude::*;
use gpui_kit::{
    Bounds, Context, Entity, Subscription, Window, WindowBounds, WindowOptions, point, px, size,
};

use crate::theme::{self, Theme, ThemePreset};

/// The presets the palette stepper cycles through.
const THEME_PRESETS: [ThemePreset; 26] = ThemePreset::ALL;

/// A live sheet showcasing the window's shared visual primitives.
struct Showcase {
    active_preset: ThemePreset,
    name_input: Entity<InputState>,
    name: String,
    notes_input: Entity<TextareaState>,
    volume_slider: Entity<SliderState>,
    volume: f32,
    density_slider: Entity<SliderState>,
    density: f32,
    hidden_files: bool,
    selected_row: usize,
    dialog_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl Showcase {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("Ada Lovelace")
                .placeholder("Type a name…")
        });
        let notes_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value("Line one\nLine two\nLine three")
                .placeholder("Write notes…")
                .rows(3)
        });
        let volume_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(5.0)
                .default_value(60.0)
        });
        let density_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(10.0)
                .step(1.0)
                .default_value(4.0)
        });
        let name = name_input.read(cx).value().to_string();
        let volume = 60.0;
        let density = 4.0;

        let name_sub = cx.subscribe(&name_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.name = this.name_input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let volume_sub = cx.subscribe(&volume_slider, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(value) = event {
                this.volume = value.end();
                cx.notify();
            }
        });
        let density_sub = cx.subscribe(&density_slider, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(value) = event {
                this.density = value.end();
                cx.notify();
            }
        });

        Self {
            active_preset: ThemePreset::Void,
            name_input,
            name,
            notes_input,
            volume_slider,
            volume,
            density_slider,
            density,
            hidden_files: true,
            selected_row: 0,
            dialog_open: false,
            _subscriptions: vec![name_sub, volume_sub, density_sub],
        }
    }

    fn cycle_theme(&mut self, delta: isize, cx: &mut Context<Self>) {
        let current = THEME_PRESETS
            .iter()
            .position(|preset| *preset == self.active_preset)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(THEME_PRESETS.len() as isize) as usize;
        let preset = THEME_PRESETS[next];
        theme::activate(Theme::preset(preset));
        crate::workspace::sync_component_theme(cx);
        self.active_preset = preset;
        cx.notify();
    }
}

/// Open the primitives showcase window.
pub fn run_primitives_showcase() {
    theme::activate(Theme::preset(ThemePreset::Void));

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            let _ = cx.text_system().add_fonts(vec![
                Cow::Borrowed(crate::terminal_view::NERD_FONT),
                Cow::Borrowed(crate::terminal_view::NERD_FONT_BOLD),
                Cow::Borrowed(crate::terminal_view::FALLBACK_FONT),
                Cow::Borrowed(crate::sidebar::PROJECT_FONT),
                Cow::Borrowed(crate::sidebar::PROJECT_FONT_SEMIBOLD),
            ]);
            gpui_kit::init(cx);
            crate::workspace::sync_component_theme(cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(80.0), px(60.0)),
                    size(px(1200.0), px(920.0)),
                ))),
                titlebar: Some(gpui_kit::TitlebarOptions {
                    title: Some("voidterm · UI primitives".into()),
                    ..gpui_kit::TitlebarOptions::default()
                }),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Showcase::new(window, cx))
            })
            .detach_and_log_err(cx);
        });
}
