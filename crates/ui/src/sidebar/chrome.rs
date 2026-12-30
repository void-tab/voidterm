//! The sidebar's chrome: the brand mark, the project header and its motion, and the
//! settings footer shared by the expanded sidebar and folded rail.

use super::*;

use std::sync::LazyLock;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::*;
use gpui_kit::{Div, ElementId, FontWeight, IntoElement, div, px, svg};

use crate::theme::{self, color};

/// The mark's drawn size while the attached switcher pill is open: a touch smaller so the
/// compact header's branding does not crowd the path or the pill.
const LOGO_OPEN_SIZE: f32 = 21.0;

/// The brand face the project's name is set in, shipped in the binary like the terminal's
/// font: the title looks the same on every machine. Regular and semibold are the two weights
/// the chrome asks for; the title is semibold.
pub(crate) const PROJECT_FONT: &[u8] =
    include_bytes!("../../assets/fonts/PlusJakartaSans-Regular.ttf");
pub(crate) const PROJECT_FONT_SEMIBOLD: &[u8] =
    include_bytes!("../../assets/fonts/PlusJakartaSans-SemiBold.ttf");

/// The mark's two faces from `assets/logo.svg`, as separate masks.
/// `svg()` paints an alpha mask in the element's text color, so layering the two faces tints
/// each in its own theme color while keeping the vector edges antialiased at any scale.
struct LogoAsset {
    /// Drawn first: the right-hand face.
    right: Vec<u8>,
    /// Drawn on top: the left-hand face.
    left: Vec<u8>,
}

fn parse_logo(source: &str) -> LogoAsset {
    let view_box = source
        .split_once("viewBox=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(view_box, _)| view_box)
        .expect("the logo asset has a viewBox");
    // The asset's view box is taller than it is wide. Any renderer that fits the box by width
    // (as the GPU path does) then paints the mark off-centre in a square element; a square view
    // box centres the ink in its element at every scale.
    let view_box = square_view_box(view_box);
    let layer = |class: &str| {
        let line = source
            .lines()
            .find(|line| line.contains("<polygon") && line.contains(class))
            .expect("the logo asset has both polygons");
        let start = line.find("<polygon").expect("polygon");
        let end = line.find("/>").expect("polygon end") + 2;
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}">{}</svg>"#,
            &line[start..end]
        )
        .into_bytes()
    };
    LogoAsset {
        right: layer("cls-1"),
        left: layer("cls-2"),
    }
}

/// The view box widened to a square, keeping the ink centred.
fn square_view_box(view_box: &str) -> String {
    let mut parts = view_box
        .split_whitespace()
        .map(|part| part.parse::<f32>().expect("the view box is four numbers"));
    let (Some(x), Some(y), Some(width), Some(height)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        panic!("the view box is four numbers");
    };
    let side = width.max(height);
    let x = x - (side - width) / 2.0;
    let y = y - (side - height) / 2.0;
    format!("{x} {y} {side} {side}")
}

static LOGO: LazyLock<LogoAsset> =
    LazyLock::new(|| parse_logo(include_str!("../../../../assets/logo.svg")));

/// The mark: two faces of the brand shape, tinted with the active theme's two tones. It is
/// drawn at `size` inside its fixed `LOGO_SIZE` slot so shrinking it keeps the row and title
/// alignment steady.
fn logo_at(size: f32) -> AnyElement {
    let asset = &*LOGO;
    let (right_tint, left_tint) = theme::logo_tints();
    let offset = (LOGO_SIZE - size) / 2.0;
    div()
        .relative()
        .size(px(LOGO_SIZE))
        .flex_shrink_0()
        .child(
            div()
                .relative()
                .absolute()
                .left(px(offset))
                .top(px(offset))
                .size(px(size))
                .child(
                    svg()
                        .data(&asset.right)
                        .absolute()
                        .inset_0()
                        .text_color(color(right_tint)),
                )
                .child(
                    svg()
                        .data(&asset.left)
                        .absolute()
                        .inset_0()
                        .text_color(color(left_tint)),
                ),
        )
        .into_any_element()
}

/// The mark's drawn size for a switcher inset, shrinking smoothly as the pill slides open.
pub(crate) fn logo_size_for_inset(left_inset: f32) -> f32 {
    let open = (left_inset / theme::SWITCHER_WIDTH).clamp(0.0, 1.0);
    LOGO_SIZE - (LOGO_SIZE - LOGO_OPEN_SIZE) * open
}

/// Keeps the mark's slot in a layout while the motion layer draws the one moving mark.
fn logo_slot() -> AnyElement {
    div().size(px(LOGO_SIZE)).flex_shrink_0().into_any_element()
}

/// The project title in the header's face and size.
fn header_wordmark(title: String, title_mark: Option<&'static str>) -> Div {
    crate::brand::wordmark(title, title_mark, theme::text(), theme::muted())
        .min_w_0()
        .font_family(PROJECT_FAMILY)
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
}

/// The header's mark and title while the sidebar moves between its folded rail and
/// expanded header.
///
/// One mark glides between the two resting positions, and the title travels with it
/// and fades in as the sidebar opens instead of the title staying put and ghosting
/// behind the moving mark.
pub(crate) fn moving_header(
    progress: f32,
    title: String,
    title_mark: Option<&'static str>,
    header_path: Option<String>,
    width: f32,
    logo_size: f32,
    on_project_menu: PointAction,
) -> AnyElement {
    let progress = progress.clamp(0.0, 1.0);
    let x = LOGO_RAIL_ORIGIN.0 + (LOGO_HEADER_ORIGIN.0 - LOGO_RAIL_ORIGIN.0) * progress;
    let y = LOGO_RAIL_ORIGIN.1 + (LOGO_HEADER_ORIGIN.1 - LOGO_RAIL_ORIGIN.1) * progress;
    let has_path = header_path.is_some();
    div()
        .id("sidebar-motion-logo")
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px((width - x - HEADER_INSET_X).max(0.0)))
        .h(px(LOGO_SIZE))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .cursor_pointer()
        .on_click(move |event, window, cx| on_project_menu(event.position(), window, cx))
        .child(logo_at(logo_size))
        .child(
            header_wordmark(title, title_mark)
                .when(!has_path, |this| this.flex_1())
                .opacity(progress),
        )
        .when_some(header_path, |this, path| {
            this.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(color(theme::dim()))
                    .opacity(progress)
                    .child(path),
            )
        })
        .test_support()
        .into_any_element()
}

/// The rail's branding: the project wordmark when expanded with a switcher inset, else
/// the mark alone, opening the project-mode menu.
pub(super) fn rail_header(
    title: String,
    title_mark: Option<&'static str>,
    show_logo: bool,
    left_inset: f32,
    on_project_menu: PointAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if show_logo && left_inset > 0.0 {
        let id = ElementId::from("rail-open-project");
        let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
        div()
            .id("rail-header-expanded")
            .h(px(theme::TAB_STRIP_HEIGHT))
            .pl(px(LOGO_RAIL_ORIGIN.0))
            .pr(px(12.0))
            .pt(px(HEADER_INSET_TOP))
            .pb(px(HEADER_INSET_BOTTOM))
            .flex()
            .items_center()
            .test_support()
            .child(
                div()
                    .id(id)
                    .flex_1()
                    .min_w_0()
                    .h(px(HEADER_ROW_HEIGHT))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(color(theme::surface()).opacity(hover))
                    .on_hover(on_hover)
                    .child(logo_at(logo_size_for_inset(left_inset)))
                    .child(header_wordmark(title, title_mark).flex_1())
                    .on_click(move |event, window, cx| {
                        on_project_menu(event.position(), window, cx);
                    })
                    .test_support(),
            )
            .into_any_element()
    } else {
        div()
            .h(px(theme::TAB_STRIP_HEIGHT))
            .px(px(RAIL_INSET_X))
            .flex()
            .items_center()
            .child({
                let id = ElementId::from("rail-open-project");
                let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
                div()
                    .id(id)
                    .size(px(theme::ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .bg(color(theme::surface()).opacity(hover))
                    .on_hover(on_hover)
                    .child(if show_logo {
                        logo_at(logo_size_for_inset(left_inset))
                    } else {
                        logo_slot()
                    })
                    .on_click(move |event, window, cx| {
                        on_project_menu(event.position(), window, cx);
                    })
                    .test_support()
            })
            .into_any_element()
    }
}

pub(super) fn header(props: HeaderProps, window: &mut Window, cx: &mut App) -> AnyElement {
    let HeaderProps {
        title,
        title_mark,
        header_path,
        on_project_menu,
        show_logo,
        left_inset,
    } = props;
    let id = ElementId::from("open-project");
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    let header_path = show_logo
        .then_some(header_path)
        .flatten()
        .filter(|_| left_inset > 0.0);
    let has_path = header_path.is_some();
    let wordmark = show_logo.then(|| header_wordmark(title, title_mark));
    div()
        .pl(px(HEADER_INSET_X))
        .pr(px(HEADER_INSET_X))
        .pt(px(HEADER_INSET_TOP))
        .pb(px(HEADER_INSET_BOTTOM))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id(id)
                        .flex_1()
                        .min_w_0()
                        .h(px(HEADER_ROW_HEIGHT))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .bg(color(theme::surface_hover()).opacity(hover))
                        .on_hover(on_hover)
                        .child(if show_logo {
                            logo_at(logo_size_for_inset(left_inset))
                        } else {
                            logo_slot()
                        })
                        .children(wordmark.map(|wordmark| {
                            if has_path {
                                wordmark.flex_shrink(1.0)
                            } else {
                                wordmark.flex_1()
                            }
                        }))
                        .when_some(header_path, |this, path| {
                            this.child(
                                div()
                                    .id("sidebar-header-path")
                                    .flex_1()
                                    .min_w_0()
                                    .text_ellipsis()
                                    .text_size(px(theme::SMALL_SIZE))
                                    .text_color(color(theme::dim()))
                                    .child(path)
                                    .test_support(),
                            )
                        })
                        .on_click(move |event, window, cx| {
                            on_project_menu(event.position(), window, cx);
                        }),
                ),
        )
        .into_any_element()
}

/// The settings cog, at the bottom of the expanded sidebar: the header keeps the project name
/// alone, and the gear sits under the sections on the sidebar's left edge, where the section
/// labels start.
pub(super) fn settings_footer(
    on_settings: WindowAction,
    left_inset: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ElementId::from("settings");
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    div()
        .pl(px(12.0 + left_inset))
        .pr(px(12.0))
        .pt_1()
        .pb_2()
        .child(
            div()
                .id(id)
                .size(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(color(theme::surface_hover()).opacity(hover))
                .on_hover(on_hover)
                .child(settings_icon())
                .on_click(move |_, window, cx| on_settings(window, cx)),
        )
        .into_any_element()
}

/// The settings cog at the bottom of the folded strip: the same gear, centred in the strip
/// like every other icon in it.
pub(super) fn rail_settings_button(
    on_settings: WindowAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ElementId::from("rail-settings");
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    div()
        .id(id)
        .relative()
        .size(px(theme::ROW_HEIGHT))
        .mx(px(8.0))
        .mb(px(6.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(hover))
        .on_hover(on_hover)
        .child(settings_icon())
        .on_click(move |_, window, cx| on_settings(window, cx))
        .test_support()
        .into_any_element()
}

/// The gear that opens the settings overlay.
fn settings_icon() -> Icon {
    Icon::new(IconName::Settings)
        .size(px(14.0))
        .text_color(color(theme::dim()))
}
