//! Shared fixtures: the platform-input dispatcher, frame builders, and the window pumps the
//! pane tests drive.

use super::*;
use gpui_kit::test::TestWindowExt as _;

/// Send one platform input through the window, as the real event loop would.
pub(super) fn dispatch(
    cx: &mut gpui_kit::HeadlessAppContext,
    handle: AnyWindowHandle,
    input: PlatformInput,
) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(input, cx);
    })
    .expect("input");
}

/// A view that paints one frame, so the grid can be checked without a shell.
pub(super) struct FrameView {
    pub(super) frame: Rc<Frame>,
    pub(super) images: Rc<Vec<ImageFrame>>,
    pub(super) selection: Option<Selection>,
    pub(super) hover: Option<super::links::Span>,
}

impl Render for FrameView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame.clone();
        let images = self.images.clone();
        let selection = self.selection;
        let hover = self.hover;
        div().size_full().child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    let shaped = Default::default();
                    paint_frame(
                        super::paint::FramePaint {
                            frame: &frame,
                            shaped: &shaped,
                            images: &images,
                            focused: true,
                            blink_on: true,
                            selection,
                            matches: &[],
                            current: None,
                            hover,
                            bounds,
                        },
                        window,
                        cx,
                    );
                },
            )
            .size_full(),
        )
    }
}

pub(super) fn terminal_frame(cols: u16, rows: u16) -> Frame {
    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(cols, rows, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal
        .set_default_cursor(vt::CursorStyle::Bar, false)
        .expect("cursor style");
    terminal.write(b"\x1b[1;32mvoidterm\x1b[0m ready\r\n$ ");

    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let font = font("Noto Sans Mono");
    build_frame(
        &mut render,
        Size {
            width: px(8.0),
            height: px(19.0),
        },
        px(14.0),
        &font,
        0,
        px(0.0),
        &mut super::RowCache::new(),
    )
}

/// A frame from the bytes a program would write, so the renderer's decisions
/// can be read back.
pub(super) fn frame_from(bytes: &[u8]) -> Frame {
    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(20, 4, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal.write(bytes);

    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let font = font("Noto Sans Mono");
    build_frame(
        &mut render,
        Size {
            width: px(8.0),
            height: px(19.0),
        },
        px(14.0),
        &font,
        0,
        px(0.0),
        &mut super::RowCache::new(),
    )
}

/// Focus a terminal pane and dispatch one keystroke to the window.
pub(super) fn press_terminal_key(
    cx: &mut gpui_kit::HeadlessAppContext,
    handle: AnyWindowHandle,
    terminal: &Entity<super::TerminalView>,
    key: &'static str,
) {
    cx.update_window(handle, |_, window, cx| {
        terminal.read(cx).focus_handle(cx).focus(window, cx);
    })
    .expect("focus");
    let keystroke = Keystroke::parse(key).expect("keystroke");
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    })
    .expect("key");
}

/// Pump until `needle` is painted on the grid.
pub(super) fn wait_for_screen(
    cx: &mut gpui_kit::HeadlessAppContext,
    handle: AnyWindowHandle,
    terminal: &Entity<super::TerminalView>,
    needle: &str,
) {
    for _ in 0..400 {
        pump(cx, handle, 1);
        let found = terminal.read_with(cx, |view, _| {
            view.surface
                .frame
                .rows
                .iter()
                .any(|row| row.text.contains(needle))
        });
        if found {
            return;
        }
    }
    let screen = terminal.read_with(cx, |view, _| {
        view.surface
            .frame
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    });
    panic!("{needle:?} did not appear on screen:\n{screen}");
}

/// Run the window for a while, so the shell answers and the pane ticks.
pub(super) fn pump(cx: &mut gpui_kit::HeadlessAppContext, handle: AnyWindowHandle, frames: usize) {
    for _ in 0..frames {
        cx.advance_clock(Duration::from_millis(10));
        cx.update_window(handle, |_, window, cx| window.render_frame(cx))
            .expect("render");
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
}
