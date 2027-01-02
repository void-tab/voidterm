//! The window's key bindings, launch, and startup.

use super::*;

/// The window's key bindings.
///
/// The chords are listed in one place, so the window and the tests bind the same keys.
/// A chord that names a digit or a symbol is bound in the spelling the table writes and
/// in the one the platform reports: a platform may fold the shift into the symbol, and
/// Linux sends `Ctrl+Shift+1` as `!` with Ctrl.
pub(crate) fn bind_keys(cx: &mut App) {
    crate::shortcuts::configure(&Settings::load().keybindings);
    // Tab belongs to the terminal: the root binds it to focus traversal, but a
    // terminal encodes it for the program. NoAction shadows the root's binding in
    // the terminal's context so the key event reaches the pane's own handler.
    cx.bind_keys([
        gpui_kit::KeyBinding::new(
            "tab",
            gpui_kit::NoAction,
            Some(crate::terminal_view::KEY_CONTEXT),
        ),
        gpui_kit::KeyBinding::new(
            "shift-tab",
            gpui_kit::NoAction,
            Some(crate::terminal_view::KEY_CONTEXT),
        ),
        gpui_kit::KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            crate::code_view::SaveCode,
            Some("Input && mode == editor"),
        ),
    ]);
    bind(cx, crate::shortcuts::NEW_TAB, NewTab);
    bind(cx, crate::shortcuts::NEW_QUICKSHELL, NewQuickshell);
    bind(cx, crate::shortcuts::CLOSE_TAB, CloseTab);
    bind(cx, crate::shortcuts::REOPEN_TAB, ReopenTab);
    bind(cx, crate::shortcuts::TOGGLE_DOCUMENT, ToggleDocument);
    bind(cx, crate::shortcuts::OPEN_FILE, OpenFile);
    bind(cx, crate::shortcuts::FOCUS_FILES, FocusFileTree);
    bind(cx, crate::shortcuts::SEARCH_WORKSPACE, SearchWorkspace);
    bind(cx, crate::shortcuts::SPLIT_RIGHT, SplitRight);
    bind(cx, crate::shortcuts::SPLIT_DOWN, SplitDown);
    bind(cx, crate::shortcuts::CLOSE_PANE, ClosePane);
    // Pane focus is the exception to the workspace context: a focused editor
    // binds Ctrl+Shift+arrows to word and paragraph selection in a deeper
    // context, and the pane chords must still move focus out of it.
    bind_global(
        cx,
        crate::shortcuts::FOCUS_LEFT,
        FocusPane {
            direction: PaneDirection::Left,
        },
    );
    bind_global(
        cx,
        crate::shortcuts::FOCUS_RIGHT,
        FocusPane {
            direction: PaneDirection::Right,
        },
    );
    bind_global(
        cx,
        crate::shortcuts::FOCUS_UP,
        FocusPane {
            direction: PaneDirection::Up,
        },
    );
    bind_global(
        cx,
        crate::shortcuts::FOCUS_DOWN,
        FocusPane {
            direction: PaneDirection::Down,
        },
    );
    bind(cx, crate::shortcuts::FOCUS_TABS, FocusTabStrip);
    bind(cx, crate::shortcuts::NEXT_TAB, NextTab);
    bind(cx, crate::shortcuts::NEXT_TAB_BRACKET, NextTab);
    bind(cx, crate::shortcuts::PREVIOUS_TAB, PreviousTab);
    bind(cx, crate::shortcuts::PREVIOUS_TAB_BRACKET, PreviousTab);
    bind(cx, crate::shortcuts::TOGGLE_SIDEBAR, ToggleSidebar);
    bind(cx, crate::shortcuts::INSERT_SELECTION, InsertSelection);
    bind(cx, crate::shortcuts::FIND, FindInNote);
    bind_in(
        cx,
        crate::shortcuts::REPLACE,
        ReplaceInNote,
        crate::shortcuts::REPLACE_CONTEXT,
    );
    bind(cx, crate::shortcuts::OPEN_PROJECT, OpenProject);
    bind(cx, crate::shortcuts::OPEN_PALETTE, OpenPalette);
    bind(cx, crate::shortcuts::ATTENTION_NEXT, NextAttention);
    bind(cx, crate::shortcuts::RENAME_TAB, RenameTab);
    bind(cx, crate::shortcuts::RENAME_SPACE, RenameSpace);
    bind(cx, crate::shortcuts::QUIT, Quit);
    #[cfg(feature = "profiling")]
    bind(cx, TOGGLE_FRAME_TIMES, ToggleFrameTimes);
    for (index, chord) in crate::shortcuts::SELECT_TAB.iter().enumerate() {
        bind(cx, chord, SelectTab { index });
    }
    // `resolve_default` finds each select-tab's configured override by its default chord.
}

/// Bind a chord to an action in the window's key context, in the spelling the
/// table writes and in the one the platform reports.
pub(super) fn bind<A: gpui_kit::Action + Clone>(cx: &mut App, chord: &'static str, action: A) {
    bind_in(cx, chord, action, crate::shortcuts::WORKSPACE_CONTEXT);
}

/// Bind a chord ahead of any focused view's own bindings.
///
/// A binding with no context predicate is treated as matching at the deepest
/// context, and a later binding wins a tie: the window registers after the
/// editors' keymaps, so the chord reaches the window even while an editor holds
/// the keyboard.
pub(super) fn bind_global<A: gpui_kit::Action>(cx: &mut App, chord: &'static str, action: A) {
    let chord = crate::shortcuts::resolve_default(chord);
    if let Ok(binding) = gpui_kit::KeyBinding::load(&chord, Box::new(action), None, false, None, cx)
    {
        cx.bind_keys([binding]);
    }
}

/// Bind a chord to an action in `context`, in both spellings the platform may
/// report.
pub(super) fn bind_in<A: gpui_kit::Action + Clone>(
    cx: &mut App,
    chord: &'static str,
    action: A,
    context: &'static str,
) {
    let chord = crate::shortcuts::resolve_default(chord);
    let predicate =
        Rc::new(gpui_kit::KeyBindingContextPredicate::parse(context).expect("a key context"));
    let Ok(binding) = gpui_kit::KeyBinding::load(
        &chord,
        Box::new(action.clone()),
        Some(predicate.clone()),
        false,
        None,
        cx,
    ) else {
        return;
    };
    cx.bind_keys([binding]);
    let Some(spelling) = crate::shortcuts::platform_chord(&chord) else {
        return;
    };
    let binding = gpui_kit::KeyBinding::load(
        &spelling,
        Box::new(action),
        Some(predicate),
        false,
        None,
        cx,
    )
    .expect("a chord the table writes");
    cx.bind_keys([binding]);
}

/// Mirror the active palette into the component layer for views outside the workspace.
pub(crate) fn sync_component_theme(cx: &mut App) {
    window::apply_component_theme(cx);
}

/// Open the window in the mode [`Launch`] chose and run until it closes.
///
/// `started` is the moment the process began: the clock runs from there to the
/// first frame, so the log says how long the window actually took to appear.
pub fn run(launch: Launch, started: Instant) {
    // One process holds the app's terminals, so a launch that finds it running asks it for
    // a window instead of starting a second copy: every window then shares the tabs and the
    // live shells. The startup probe wants its own process to time, so it never forwards.
    let probe = startup::probe_requested();
    if !probe && instance::forward(&launch) {
        return;
    }
    let requests = if probe {
        None
    } else {
        match instance::claim() {
            Some(requests) => Some(requests),
            None if instance::forward(&launch) => return,
            None => None,
        }
    };
    let startup = Rc::new(RefCell::new(startup::Startup::new(started)));
    startup::install(startup.clone());
    let filter =
        std::env::var("RUST_LOG").unwrap_or_else(|_| "voidterm=info,ui=info,warn".to_owned());
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(filter))
        .try_init();
    startup.borrow_mut().mark("tracing");

    // The window's background appearance is chosen when it opens, so the palette has to be
    // active before the workspace is constructed. No window exists yet to ask the compositor
    // for its appearance; `Appearance::System` starts dark and the workspace constructor
    // re-resolves against the real window.
    theme::activate(Settings::load().theme.resolve(true));
    startup.borrow_mut().mark("theme");

    gpui_kit::application()
        // Menu icons use catalog entries outside the default component set
        // (LogIn, Scissors, Bold, Heading1…), so serve the full catalog.
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            // Before anything shapes text: the terminal's grid is drawn with the
            // bundled Nerd Font, and a glyph no face covers costs seconds the first
            // time it appears.
            let _ = cx.text_system().add_fonts(vec![
                std::borrow::Cow::Borrowed(crate::terminal_view::NERD_FONT),
                std::borrow::Cow::Borrowed(crate::terminal_view::NERD_FONT_BOLD),
                std::borrow::Cow::Borrowed(crate::terminal_view::FALLBACK_FONT),
                // The project's name is set in the brand face; both weights its chrome
                // asks for are in the binary.
                std::borrow::Cow::Borrowed(crate::sidebar::PROJECT_FONT),
                std::borrow::Cow::Borrowed(crate::sidebar::PROJECT_FONT_SEMIBOLD),
            ]);
            gpui_kit::init(cx);
            // The theme's monospace family is a platform default that many machines
            // do not have. Name the bundled font instead, so the chrome is drawn with
            // the same face as the terminal. A family a configuration chose is left
            // alone: the component library uses an explicitly named family as-is.
            let default_mono = gpui_kit::base::TypographyTokens::default().mono;
            if gpui_kit::component::Theme::global(cx).mono_font_family == default_mono {
                gpui_kit::component::Theme::global_mut(cx).mono_font_family =
                    crate::terminal_view::NERD_FAMILY.into();
                gpui_kit::component::Theme::sync_base(cx);
            }
            markdown_editor::init(cx);
            bind_keys(cx);
            startup.borrow_mut().mark("gpu");
            // Launches another process forwards open windows of their own from here.
            if let Some(requests) = requests {
                instance::serve(requests, cx);
            }
            open_launch_window(&launch, cx, Some(startup.clone()));
        });
}

/// Open a window for `launch`: the one the process started with, or one another launch
/// asked for.
///
/// `startup` is set for the first window: it stops the clock when the first frame is on
/// screen, and the probe leaves then.
pub(super) fn open_launch_window(
    launch: &Launch,
    cx: &mut App,
    startup: Option<Rc<RefCell<startup::Startup>>>,
) {
    let mut remote_project = None;
    let (project_root, work_dir, layout) = match launch {
        Launch::Project(root) => (Some(root.clone()), root.clone(), None),
        Launch::Terminal(root) => (None, root.clone(), None),
        Launch::ProjectLayout { path, layout } => {
            (Some(path.clone()), path.clone(), Some(layout.clone()))
        }
        Launch::TerminalLayout { path, layout } => (None, path.clone(), Some(layout.clone())),
        Launch::RemoteProject { remote, root } => {
            remote_project = Some((remote.clone(), root.clone()));
            (None, crate::settings::data_dir(), None)
        }
        Launch::RemoteProjectLayout {
            remote,
            root,
            layout,
        } => {
            remote_project = Some((remote.clone(), root.clone()));
            (None, crate::settings::data_dir(), Some(layout.clone()))
        }
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(saved_window_bounds())),
        titlebar: Some(gpui_kit::TitlebarOptions {
            title: Some("voidterm".into()),
            ..gpui_kit::TitlebarOptions::default()
        }),
        window_background: window_background_appearance(),
        ..WindowOptions::default()
    };
    cx.open_window(options, move |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(project_root.as_deref(), &work_dir, window, cx));
        if let Some((remote, root)) = remote_project {
            workspace.update(cx, |workspace, cx| {
                workspace.open_remote_project_with_layout(
                    &remote,
                    &root,
                    layout.as_deref(),
                    window,
                    cx,
                );
            });
        } else {
            workspace.update(cx, |workspace, cx| {
                workspace.apply_launch_layout(layout.as_deref(), window, cx);
            });
        }
        if let Some(startup) = startup {
            // A next-frame callback runs before the frame it belongs to is drawn, so the
            // mark waits for the callback after that one: by then the first frame is on
            // the screen.
            window.on_next_frame(move |window, _| {
                window.on_next_frame(move |_, cx| {
                    let mut startup = startup.borrow_mut();
                    startup.mark("first frame");
                    tracing::info!(
                        total_ms = startup.elapsed().as_secs_f64() * 1000.0,
                        phases = %startup.breakdown(),
                        "startup: the window is up"
                    );
                    if startup::probe_requested() {
                        // The probe is there to be timed: the window is up, so the app
                        // leaves.
                        cx.quit();
                    }
                });
            });
        }
        window.activate_window();
        workspace_root(workspace, window, cx)
    })
    .detach_and_log_err(cx);
}

/// The saved primary window geometry, when it is usable; otherwise the staggered default.
fn saved_window_bounds() -> Bounds<Pixels> {
    Settings::load()
        .window
        .map_or_else(next_window_bounds, |geometry| {
            Bounds::new(
                point(px(geometry.x), px(geometry.y)),
                size(px(geometry.width), px(geometry.height)),
            )
        })
}

/// Where the next window opens: the first at the origin, each later one a step down and
/// right so two windows do not sit exactly on top of each other.
pub(super) fn next_window_bounds() -> Bounds<Pixels> {
    static OPENED: AtomicU32 = AtomicU32::new(0);
    let step = OPENED.fetch_add(1, Ordering::Relaxed) % 8;
    let offset = px(step as f32 * 28.0);
    Bounds::new(point(offset, offset), size(px(1280.0), px(800.0)))
}
