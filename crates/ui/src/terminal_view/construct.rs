//! Building a pane: the session it wraps, the shells and streams prepared off the UI
//! thread and attached on it, and the constructors that assemble the view.

use super::*;

/// The session and identity a terminal pane starts with.
struct SessionParts {
    session: Session,
    process_name: String,
    remote: Option<Remote>,
    reverse: bool,
    spawn_cwd: Option<PathBuf>,
}

impl PreparedLocal {
    /// Attach the VT terminal on this thread.
    pub(crate) fn attach(self) -> Result<AttachedLocal, term::PtyError> {
        Ok(AttachedLocal {
            session: self.session.attach()?,
            process_name: self.process_name,
        })
    }
}

impl TerminalView {
    /// A pane running `shell` in `cwd`, optionally, titled after the shell's process name.
    pub fn new_in(
        shell: &str,
        cwd: Option<&std::path::Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_in_with_env(shell, cwd, &[], window, cx)
    }

    /// The grid size a new pane of the current font and zoom will get.
    pub(crate) fn grid_size(cx: &App) -> TerminalSize {
        pane_metrics(cx).3
    }

    /// Start a local shell off the UI thread, ready to attach to a view later.
    ///
    /// Mirrors [`Self::new_in_with_env`]'s fallback to `/bin/sh` when the configured
    /// shell cannot be started. A failure of both shells leaves the caller to fall back
    /// to a synchronous spawn.
    pub(crate) fn prepare_local(
        shell: &str,
        cwd: Option<&std::path::Path>,
        env: &[(String, String)],
        size: TerminalSize,
    ) -> Result<PreparedLocal, term::PtyError> {
        let scrollback = super::scrollback_lines();
        let mut process_name = shell_name(shell);
        let session = match term::PreparedSession::spawn_in_env(shell, cwd, env, size, scrollback) {
            Ok(session) => session,
            Err(error) => {
                tracing::error!(%error, "terminal: could not start {shell}, falling back to /bin/sh");
                process_name = shell_name("/bin/sh");
                term::PreparedSession::spawn_in_env("/bin/sh", cwd, &[], size, scrollback)?
            }
        };
        Ok(PreparedLocal {
            session,
            process_name,
        })
    }

    /// Build a pane around a session whose shell was started ahead of time.
    pub(crate) fn new_attached(
        attached: AttachedLocal,
        cwd: Option<&std::path::Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let AttachedLocal {
            session,
            process_name,
        } = attached;
        let (font, font_size, cell, _) = pane_metrics(cx);
        Self::from_session(
            SessionParts {
                session: Session::local(session),
                process_name,
                remote: None,
                reverse: false,
                spawn_cwd: cwd.map(Path::to_path_buf),
            },
            font,
            font_size,
            cell,
            window,
            cx,
        )
    }

    /// A pane running `shell` in `cwd` with extra environment variables.
    pub(crate) fn new_in_with_env(
        shell: &str,
        cwd: Option<&std::path::Path>,
        env: &[(String, String)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (font, font_size, cell, size) = pane_metrics(cx);
        let scrollback = super::scrollback_lines();
        let mut process_name = shell_name(shell);
        let session = match LocalSession::spawn_in_env(shell, cwd, env, size, scrollback) {
            Ok(session) => session,
            Err(error) => {
                tracing::error!(%error, "terminal: could not start {shell}, falling back to /bin/sh");
                process_name = shell_name("/bin/sh");
                LocalSession::spawn_in("/bin/sh", cwd, size, scrollback).expect("a shell")
            }
        };
        Self::from_session(
            SessionParts {
                session: Session::local(session),
                process_name,
                remote: None,
                reverse: false,
                spawn_cwd: cwd.map(Path::to_path_buf),
            },
            font,
            font_size,
            cell,
            window,
            cx,
        )
    }

    /// Start the remote session before the view exists.
    ///
    /// GPUI entities are created with `cx.new`, whose closure cannot return an error, so the
    /// fallible PTY/ssh spawn happens here and the view is assembled in [`Self::new_remote`].
    pub(crate) fn prepare_remote(
        program: &str,
        remote: &Remote,
        socket: &Path,
        first: bool,
        _window: &mut Window,
        cx: &App,
    ) -> Result<RemotePane, String> {
        let (font, font_size, cell, size) = pane_metrics(cx);
        let command = crate::ssh::remote_command(program, remote, socket, first)?;
        let session = LocalSession::spawn_command(command, size, super::scrollback_lines())
            .map_err(|error| error.to_string())?;
        Ok(RemotePane {
            session,
            font,
            font_size,
            cell,
        })
    }

    /// Open one remote PTY through the agent, starting in `cwd` when the space names one.
    pub(crate) fn prepare_remote_agent_at(
        agent: &::remote::AgentClient,
        cwd: Option<&str>,
        _window: &mut Window,
        cx: &App,
    ) -> Result<AgentPane, String> {
        let (font, font_size, cell, size) = pane_metrics(cx);
        let request = ::remote::protocol::OpenRequest {
            rows: size.rows,
            cols: size.cols,
            cwd: cwd.unwrap_or("").to_owned(),
            origin_token: String::new(),
            env: Vec::new(),
        };
        let channels = agent.open_pane_with(request);
        let mut session = StreamSession::new_with_wake(
            channels.from_peer,
            channels.to_peer,
            channels.close,
            size,
            super::scrollback_lines(),
            Some(channels.wake),
        )
        .map_err(|error| error.to_string())?;
        session.forward_resize_to(channels.resize);
        Ok(AgentPane {
            session,
            font,
            font_size,
            cell,
        })
    }

    /// A remote tab attached to the host's multiplexing agent.
    pub(crate) fn new_remote_agent(
        pane: AgentPane,
        remote: &Remote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let AgentPane {
            session,
            font,
            font_size,
            cell,
        } = pane;
        Self::from_session(
            SessionParts {
                session: Session::stream(session),
                process_name: remote.name.clone(),
                remote: Some(remote.clone()),
                reverse: false,
                spawn_cwd: None,
            },
            font,
            font_size,
            cell,
            window,
            cx,
        )
    }

    /// A pane running `ssh` for `host`, reusing the master at `socket` when it exists.
    ///
    /// The first tab for a host creates the `ControlMaster`; later tabs only open a muxed
    /// channel. The command owns a local PTY, so `ssh -tt` gives the remote side a real PTY
    /// and the kernel propagates resize.
    pub(crate) fn new_remote(
        pane: RemotePane,
        remote: &Remote,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let RemotePane {
            session,
            font,
            font_size,
            cell,
        } = pane;
        Self::from_session(
            SessionParts {
                session: Session::local(session),
                process_name: remote.name.clone(),
                remote: Some(remote.clone()),
                reverse: false,
                spawn_cwd: None,
            },
            font,
            font_size,
            cell,
            window,
            cx,
        )
    }

    /// Create a connection session before the view exists.
    pub(crate) fn prepare_connection(
        from_peer: crossbeam_channel::Receiver<Vec<u8>>,
        to_peer: crossbeam_channel::Sender<Vec<u8>>,
        close: crossbeam_channel::Sender<()>,
        _window: &mut Window,
        cx: &App,
    ) -> Result<StreamPane, term::StreamError> {
        let (font, font_size, cell, size) = pane_metrics(cx);
        let session =
            StreamSession::new(from_peer, to_peer, close, size, super::scrollback_lines())?;
        Ok(StreamPane {
            session,
            font,
            font_size,
            cell,
        })
    }

    /// A pane attached to an accepted listener connection.
    pub(crate) fn new_connection(
        pane: StreamPane,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let StreamPane {
            session,
            font,
            font_size,
            cell,
        } = pane;
        let mut view = Self::from_session(
            SessionParts {
                session: Session::stream(session),
                process_name: title.clone(),
                remote: None,
                reverse: true,
                spawn_cwd: None,
            },
            font,
            font_size,
            cell,
            window,
            cx,
        );
        view.set_user_title(Some(title.into()), cx);
        view
    }

    fn from_session(
        parts: SessionParts,
        font: Font,
        font_size: Pixels,
        cell: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let SessionParts {
            session,
            process_name,
            remote,
            reverse,
            spawn_cwd,
        } = parts;
        let focus = cx.focus_handle();
        let tick_wake = session.wake();
        let surface = TerminalSurface::new(Some(font), font_size, cell, tick_wake);
        let _focus_in = cx.on_focus_in(&focus, window, |view, window, cx| {
            view.focused.insert(window_id(window), true);
            view.surface.blink_on = true;
            view.surface.next_blink = Instant::now() + BLINK;
            view.refresh(cx);
            view.stage_clipboard(cx);
            view.surface.wake_tick();
            if window.is_window_active() {
                view.report_focus(vt::focus::Focus::Gained, cx);
                cx.emit(TerminalEvent::Focused);
            }
            cx.notify();
        });
        let _focus_out = cx.on_focus_out(&focus, window, |view, _, window, cx| {
            view.focused.insert(window_id(window), false);
            view.ime_marked = None;
            if window.is_window_active() {
                view.report_focus(vt::focus::Focus::Lost, cx);
            }
            view.refresh(cx);
            view.surface.wake_tick();
            cx.notify();
        });
        let _activation = cx.observe_window_activation(window, |view, window, cx| {
            let id = window_id(window);
            let active = window.is_window_active();
            if active {
                view.stage_clipboard(cx);
            }
            if view.window_active.insert(id, active) == Some(active) {
                return;
            }
            if view.focused.get(&id).copied().unwrap_or(false) {
                view.report_focus(
                    if active {
                        vt::focus::Focus::Gained
                    } else {
                        vt::focus::Focus::Lost
                    },
                    cx,
                );
            }
            // The cursor belongs to the window: losing activation stops its blink
            // and outlines it; returning restarts the blink from solid.
            if active {
                view.surface.blink_on = true;
                view.surface.next_blink = Instant::now() + BLINK;
            }
            view.surface.wake_tick();
            cx.notify();
        });
        let mut view = Self {
            session_id: format!("term-{}", ulid::Ulid::generate()),
            session,
            remote,
            reverse,
            spawn_cwd,
            surface,
            focus,
            grid_owner: None,
            canvas: Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0))),
            input: None,
            input_marker: 0,
            broadcast: crate::broadcast::BroadcastHandle::new(),
            pending_command: None,
            command_blocks: VecDeque::new(),
            command_marker_cursor: 0,
            command_output_start: None,
            scrollbar: (0, 0, 0),
            scrollbar_drag: None,
            scrollbar_hover: false,
            pointer: None,
            control: false,
            hover_link: None,
            wheel: 0.0,
            zoom_wheel: 0.0,
            search: None,
            exit_notice: None,
            progress: None,
            ime_marked: None,
            next_exit_check: Instant::now(),
            process_name: process_name.into(),
            elevated: false,
            next_process_check: Instant::now(),
            process_requests: 0,
            process_reading: Arc::new(Mutex::new(ProcessReading::default())),
            user_title: None,
            focused: HashMap::new(),
            window_active: HashMap::from([(window_id(window), window.is_window_active())]),
            stats: Stats::new(),
            _focus_in,
            _focus_out,
            _activation,
        };
        view.surface.apply_defaults(view.session.terminal_mut());
        // The pane paints at fractional row offsets while scrolling, so the snapshot needs
        // the row just below the viewport to fill the band a shift opens at the pane's foot.
        view.surface.set_overscan(1);
        // The first frame has to see the terminal's colors, not a never-updated snapshot.
        let _ = view.surface.render.update(view.session.terminal());
        view.refresh(cx);
        surface::spawn_pump(
            cx,
            view.surface.tick_wake.clone(),
            |view, cx| view.tick(cx),
            |view| view.next_wake(),
        );

        view
    }
}
