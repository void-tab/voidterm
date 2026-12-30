//! Pane lifecycle: shell naming, foreground process tracking, and zoom.

use super::helpers::*;
use super::*;

#[test]
fn a_shell_names_its_tab_after_its_process() {
    assert_eq!(shell_name("fish"), "fish");
    assert_eq!(shell_name("zsh"), "zsh");
    assert_eq!(shell_name("bash"), "bash");
    assert_eq!(shell_name("/usr/bin/zsh"), "zsh");
    assert_eq!(shell_name("/bin/fish"), "fish");
    assert_eq!(shell_name(""), "shell");
}

/// The group the terminal hands input to, as the kernel reports it.
///
/// The shell starts a job in its own group and takes the terminal back when the job
/// ends, so the group says which process is in front.
fn foreground_group(cx: &gpui_kit::HeadlessAppContext, view: &Entity<super::TerminalView>) -> u32 {
    let group = view.read_with(cx, |view, _| view.session.foreground_pgid());
    group.unwrap_or_default()
}

/// Wait until the terminal's foreground group is one that `wanted` accepts.
///
/// The shell needs a moment to start a job, and to take the terminal back once the job
/// ends, so the wait polls: 600 polls of 5 ms, three seconds for a job that runs for a
/// second. The wait is bounded, so a shell that never gets there fails the test instead
/// of hanging it. `what` names the group that never came.
fn wait_for_foreground_group(
    cx: &mut gpui_kit::HeadlessAppContext,
    view: &Entity<super::TerminalView>,
    what: &str,
    wanted: impl Fn(u32) -> bool,
) -> u32 {
    for _ in 0..600 {
        let group = foreground_group(cx, view);
        if wanted(group) {
            return group;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the foreground group never became {what}");
}

/// Read the name of the foreground process and put it in the pane's title.
///
/// The name is read off the UI thread, so the executor has to run for the read to land,
/// and the tick that follows puts the name in place. The pane is asked for the name
/// here, the way its tick asks for it, so the test does not wait for the pane's own
/// polling to come around.
fn read_foreground_name(cx: &mut gpui_kit::HeadlessAppContext, view: &Entity<super::TerminalView>) {
    view.update(cx, |view, cx| view.read_process_name(cx));
    cx.run_until_parked();
    view.update(cx, |view, cx| view.tick(cx));
}

#[test]
fn the_tab_follows_the_foreground_process() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the process-title check");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let _handle = cx
        .open_window(size(px(400.0), px(200.0)), {
            let slot = slot.clone();
            move |window, cx| {
                let view = cx.new(|cx| super::TerminalView::new_in("/bin/sh", None, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window");
    let view: Entity<super::TerminalView> = slot.borrow().clone().expect("view");
    cx.run_until_parked();
    let shell = view.read_with(&cx, |view, _| view.tab_title());

    // The shell takes the terminal for itself: the group in front is its own.
    let shell_group = wait_for_foreground_group(&mut cx, &view, "the shell", |group| group != 0);

    // An interactive shell hands the terminal to its foreground job, so the tab reads
    // `sleep` while it runs and the shell's own name once it exits.
    view.update(&mut cx, |view, _| {
        view.session.write_raw(b"sleep 1\n").expect("write sleep");
    });
    wait_for_foreground_group(&mut cx, &view, "the job", |group| group != shell_group);

    // The job is in front, so the tab reads the job's name.
    read_foreground_name(&mut cx, &view);
    assert_eq!(
        view.read_with(&cx, |view, _| view.tab_title()),
        "sleep",
        "the tab did not read the foreground process"
    );

    // The job ends and the shell takes the terminal back, so the tab follows the shell.
    wait_for_foreground_group(&mut cx, &view, "the shell", |group| group == shell_group);
    read_foreground_name(&mut cx, &view);
    assert_eq!(
        view.read_with(&cx, |view, _| view.tab_title()),
        shell,
        "the tab did not go back to the shell"
    );
}

#[test]
fn the_pane_takes_the_foreground_privilege_reading() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the privilege reading check");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let _handle = cx
        .open_window(size(px(400.0), px(200.0)), {
            let slot = slot.clone();
            move |window, cx| {
                let view = cx.new(|cx| super::TerminalView::new_in("/bin/sh", None, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window");
    let view: Entity<super::TerminalView> = slot.borrow().clone().expect("view");
    cx.run_until_parked();

    let applied = view.update(&mut cx, |view, cx| {
        view.process_requests = 7;
        {
            let mut reading = super::lock(&view.process_reading);
            reading.request = 7;
            reading.name = Some("sudo".into());
            reading.elevated = true;
        }
        view.apply_process_reading(cx)
    });
    assert!(applied, "the privilege reading was not applied");
    assert!(view.read_with(&cx, |view, _| view.elevated()));

    // A stale reading must not undo the current privilege state.
    let stale = view.update(&mut cx, |view, cx| {
        {
            let mut reading = super::lock(&view.process_reading);
            reading.request = 6;
            reading.elevated = false;
        }
        view.apply_process_reading(cx)
    });
    assert!(!stale, "a stale reading was applied");
    assert!(view.read_with(&cx, |view, _| view.elevated()));
}

#[test]
fn a_zoom_step_resizes_every_pane() {
    let (mut cx, handle, terminal) = crate::test_support::terminal_pane_window("/bin/sh");
    let before = terminal.read_with(&cx, |view, _| view.surface.font_size);

    super::zoom::set(20.0);
    pump(&mut cx, handle, 5);

    let after = terminal.read_with(&cx, |view, _| view.surface.font_size);
    assert_ne!(before, after, "the pane did not take the new size");
    assert_eq!(after, px(20.0));
    // Kitty placements size themselves from the terminal's cell pixels, so a
    // zoom has to reach the terminal even when the cell count is unchanged.
    let (cell_width, terminal_width) = terminal.read_with(&cx, |view, _| {
        (
            view.surface.cell.width.as_f32() as u32,
            view.session.size().cell_width,
        )
    });
    assert_eq!(
        terminal_width, cell_width,
        "the terminal kept the old cell pixels after a zoom"
    );
    super::zoom::set(super::zoom::DEFAULT_FONT_SIZE);
}
