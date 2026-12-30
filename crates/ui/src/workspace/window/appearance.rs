//! How the compositor should compose the window, and whether the platform is dark.

use super::*;

/// The window's root: the workspace inside the component layer's root.
///
/// `gpui_kit`'s root paints the component theme's background. That layer is opaque, so it
/// hides the desktop behind translucent chrome. The root is kept for its layers and input
/// plumbing, but its own surface background is cleared: the workspace paints the window's
/// ground at the chosen opacity.
pub(crate) fn workspace_root(
    workspace: Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<gpui_kit::base::Root> {
    let root = cx.new(|cx| gpui_kit::base::Root::new(workspace, window, cx));
    root.update(cx, |root, _| {
        root.style().background = Some(Hsla::transparent_black().into());
    });
    root
}

/// How the platform should compose the window: opaque by default, transparent for translucent
/// chrome, and blurred when the compositor can do it.
///
/// Hyprland (0.56/0.57) stops its automatic translucent-window blur as soon as a client binds
/// `ext_background_effect_v1`, but does not reliably paint the region the client requests. Ask
/// only for plain transparency there, so the compositor's own blur effect handles the window;
/// compositors that need the explicit protocol still get [`WindowBackgroundAppearance::Blurred`].
pub(in crate::workspace) fn window_background_appearance() -> WindowBackgroundAppearance {
    background_appearance(
        theme::chrome_opacity(),
        theme::blur_enabled(),
        hyprland_blurs_translucent_windows(),
    )
}

/// Whether the platform window is currently in a dark appearance.
pub(in crate::workspace) fn is_dark_appearance(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

pub(in crate::workspace) fn background_appearance(
    opacity: f32,
    blur: bool,
    hyprland_handles_blur: bool,
) -> WindowBackgroundAppearance {
    if opacity >= 1.0 {
        WindowBackgroundAppearance::Opaque
    } else if blur && !hyprland_handles_blur {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Transparent
    }
}

/// Hyprland blurs a translucent window itself. Binding `ext_background_effect_v1` makes it
/// defer to the client's blur region, which its 0.56/0.57 renderer does not paint reliably, so
/// on Hyprland we leave the protocol alone and keep the buffer translucent.
fn hyprland_blurs_translucent_windows() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        || std::env::var_os("XDG_CURRENT_DESKTOP").is_some_and(|desktop| {
            desktop
                .to_string_lossy()
                .to_lowercase()
                .contains("hyprland")
        })
}
