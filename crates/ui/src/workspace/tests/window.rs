//! Window appearance and window-level helpers.

use super::*;

#[test]
fn blur_uses_the_protocol_except_where_the_compositor_blurs_translucent_windows() {
    assert_eq!(
        background_appearance(1.0, true, false),
        WindowBackgroundAppearance::Opaque
    );
    assert_eq!(
        background_appearance(0.8, false, false),
        WindowBackgroundAppearance::Transparent
    );
    assert_eq!(
        background_appearance(0.8, true, false),
        WindowBackgroundAppearance::Blurred
    );
    assert_eq!(
        background_appearance(0.8, true, true),
        WindowBackgroundAppearance::Transparent
    );
}
