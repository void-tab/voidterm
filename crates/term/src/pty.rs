//! A local pseudoterminal: the master side plus the thread that drains it.
//!
//! [`Pty::spawn`] creates the PTY pair, starts the shell on the slave, and hands the
//! master to a reader thread that forwards output on a bounded channel. A flooding child
//! therefore blocks on a full channel instead of growing memory without limit; the UI is
//! never blocked by the child, only by its own [`pump`](crate::LocalSession::pump).

use std::{
    ffi::OsStr,
    fs::{OpenOptions, read_to_string},
    io,
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, SendTimeoutError, Sender, bounded};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
    termios::{Winsize, tcgetpgrp, tcsetwinsize},
};
use vt::Size;

use crate::wake::Wake;

/// Size of one read from the master, and so the largest [`PtyEvent::Data`] payload.
const READ_BUFFER: usize = 64 * 1024;

/// Messages buffered between the reader thread and the session. A full channel parks the
/// reader (and with it the child) until the UI pumps again.
const EVENT_CAPACITY: usize = 256;

/// Input writes queued for the writer thread. Each entry is one paste or key write;
/// 256 of them is far more than a user can type while a child is not reading.
const WRITE_QUEUE: usize = 256;

/// How often the reader wakes up from `poll` and from a blocked `send` to check the stop
/// flag, so [`Drop`] cannot hang on a quiet or stalled child.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// How long one coalesced read may keep accumulating before it is shipped, so a program
/// that writes a little continuously still reaches the screen promptly.
const COALESCE_TIME: Duration = Duration::from_millis(2);

/// Something the reader thread got from the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PtyEvent {
    /// Program output, at most [`READ_BUFFER`] bytes.
    Data(Vec<u8>),
    /// The program closed the terminal (EOF, hangup, or read error). Sent once.
    Closed,
}

/// Why a PTY operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PtyError {
    #[error("pty I/O error: {0}")]
    Io(#[from] io::Error),
    /// A terminal-facade call rejected the request.
    #[error("terminal error: {0}")]
    Vt(#[from] vt::VtError),
    /// The master accepted a write but reported no bytes written.
    #[error("the pty accepted no bytes")]
    WriteZero,
}

/// One local pseudoterminal with a child process attached to the slave side.
pub struct Pty {
    master: OwnedFd,
    child: Child,
    events: Receiver<PtyEvent>,
    stop: Arc<AtomicBool>,
    /// Signals the UI pump task when the reader ships output or closes.
    wake: Wake,
    reader: Option<JoinHandle<()>>,
    writer: Option<WriteQueue>,
    /// The marker nonce the shell integration scripts carry, when a shell was configured.
    marker_nonce: Option<String>,
}

/// The input side of the PTY: a queue the UI hands bytes to and a thread that writes
/// them without blocking the window when the child is slow to read.
struct WriteQueue {
    sender: Sender<Vec<u8>>,
    failed: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Pty {
    /// Start `shell` on a new PTY whose grid is `size`.
    ///
    /// The child inherits the environment plus `TERM=xterm-256color`,
    /// `COLORTERM=truecolor`, `VOIDTERM=1`, and the pi-tui/omp image
    /// capability hints, and becomes the session
    /// leader of the slave, which is its controlling terminal.
    pub fn spawn(shell: &str, size: Size) -> Result<Self, PtyError> {
        Self::spawn_in(shell, None, size)
    }

    /// Start `shell` on a new PTY with the child's working directory set to `cwd`.
    pub fn spawn_in(shell: &str, cwd: Option<&Path>, size: Size) -> Result<Self, PtyError> {
        Self::spawn_in_with_env(shell, cwd, size, &[])
    }

    /// Start `shell` on a new PTY with `cwd` and extra environment variables.
    ///
    /// The remote agent daemon uses this to give a remote shell the environment its
    /// client asked for; local shells pass no extra pairs.
    pub fn spawn_in_with_env(
        shell: &str,
        cwd: Option<&Path>,
        size: Size,
        env: &[(String, String)],
    ) -> Result<Self, PtyError> {
        let mut command = Command::new(shell);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        for (key, value) in env {
            command.env(key, value);
        }
        let nonce = crate::integration::configure(&mut command, shell);
        Self::spawn_command_with_nonce(command, size, nonce)
    }

    /// Start an already configured command on a new PTY whose grid is `size`.
    ///
    /// This is the local-shell path plus any child that needs a real terminal, such as an
    /// `ssh` client. The command inherits the environment plus `TERM`, `COLORTERM`,
    /// `VOIDTERM`, and the pi-tui/omp image capability hints, and becomes
    /// the session leader of the slave, which is
    /// its controlling terminal.
    pub fn spawn_command(command: Command, size: Size) -> Result<Self, PtyError> {
        Self::spawn_command_with_nonce(command, size, None)
    }

    /// Spawn an already configured command and remember the marker nonce its shell
    /// integration script carries (if any).
    #[allow(unsafe_code)] // `pre_exec` and the libc calls it makes between fork and exec
    pub(crate) fn spawn_command_with_nonce(
        mut command: Command,
        size: Size,
        marker_nonce: Option<String>,
    ) -> Result<Self, PtyError> {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
            .map_err(io_errno)?;
        // The writer thread must never park the window on a full pty buffer, and the
        // reader polls before reading, so the master is nonblocking.
        let flags = fcntl_getfl(&master).map_err(io_errno)?;
        fcntl_setfl(&master, flags | OFlags::NONBLOCK).map_err(io_errno)?;
        grantpt(&master).map_err(io_errno)?;
        unlockpt(&master).map_err(io_errno)?;
        let name = ptsname(&master, Vec::new()).map_err(io_errno)?;
        let slave_path = PathBuf::from(OsStr::from_bytes(name.as_bytes()));

        // The slave inherits the grid from the master, so set it before the child starts.
        set_winsize(&master, size)?;

        // `O_NOCTTY`: the parent may be a session leader without a controlling terminal,
        // and opening the slave must not steal it. The child calls `TIOCSCTTY` itself.
        let slave = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open(&slave_path)?;
        let slave_fd = slave.as_raw_fd();

        command
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave))
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "voidterm")
            .env("VOIDTERM", "1")
            // TUIs using pi-tui's capability table (omp) have no probe for
            // Kitty graphics; advertise the inline protocol we implement.
            // File/temp-file image transfers are disabled, so
            // tell them not to offer the file-transfer medium.
            .env("PI_FORCE_IMAGE_PROTOCOL", "kitty")
            .env("PI_NO_KITTY_FILES", "1")
            // Composer image chips are only drawn as images through Kitty's
            // Unicode placeholders, which pi-tui probes only for known
            // terminals; advertise the placeholder cells we implement.
            .env("PI_KITTY_PLACEHOLDERS", "1");

        // SAFETY: `pre_exec` runs in the child between `fork` and `exec`, where only
        // async-signal-safe calls are allowed. `setsid(2)` and `TIOCSCTTY` on an open
        // descriptor are exactly that: no allocation, no locks, no signal handlers.
        // Standard input/output/error are already the slave when the closure runs, and
        // `slave_fd` stays open until `exec` closes it (it is close-on-exec).
        unsafe {
            command.pre_exec(move || {
                // SAFETY: async-signal-safe as above; on failure `errno` is set.
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                // SAFETY: `slave_fd` is the open slave; `TIOCSCTTY` makes it the
                // controlling terminal of the new session. The third argument is unused
                // and must be zero.
                if libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }

        let mut child = command.spawn()?;

        let reader_master = match master.try_clone() {
            Ok(fd) => fd,
            Err(error) => return Err(abort(&mut child, error)),
        };

        let (sender, events) = bounded(EVENT_CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let reader_stop = Arc::clone(&stop);
        let wake = Wake::new();
        let reader_wake = wake.clone();
        let reader = match thread::Builder::new()
            .name("pty-reader".into())
            .spawn(move || read_loop(reader_master, sender, reader_stop, reader_wake))
        {
            Ok(handle) => handle,
            Err(error) => return Err(abort(&mut child, error)),
        };

        let writer_master = match master.try_clone() {
            Ok(fd) => fd,
            Err(error) => return Err(abort(&mut child, error)),
        };
        let (writer_sender, writer_receiver) = bounded::<Vec<u8>>(WRITE_QUEUE);
        let writer_failed = Arc::new(AtomicBool::new(false));
        let writer_stop = Arc::clone(&stop);
        let writer_failed_flag = Arc::clone(&writer_failed);
        let writer = match thread::Builder::new()
            .name("pty-writer".into())
            .spawn(move || {
                write_loop(
                    writer_master,
                    writer_receiver,
                    writer_stop,
                    writer_failed_flag,
                )
            }) {
            Ok(handle) => Some(WriteQueue {
                sender: writer_sender,
                failed: writer_failed,
                handle: Some(handle),
            }),
            Err(error) => return Err(abort(&mut child, error)),
        };

        Ok(Self {
            master,
            child,
            events,
            stop,
            wake,
            reader: Some(reader),
            writer,
            marker_nonce,
        })
    }

    /// The marker nonce the shell integration scripts carry, when one was configured.
    pub fn marker_nonce(&self) -> Option<&str> {
        self.marker_nonce.as_deref()
    }

    /// A clone of the channel the reader thread publishes on.
    pub fn events(&self) -> Receiver<PtyEvent> {
        self.events.clone()
    }

    /// A handle the reader thread signals when it ships output or closes.
    pub fn wake(&self) -> Wake {
        self.wake.clone()
    }

    /// Queue bytes for the writer thread, which writes them to the master in order.
    ///
    /// The window never blocks on a child that is not reading its input: the queue is
    /// bounded, and a full or closed queue is reported to the caller instead.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
        if bytes.is_empty() {
            return Ok(());
        }
        let Some(writer) = self.writer.as_ref() else {
            return Err(PtyError::Io(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the terminal writer is closed",
            )));
        };
        if writer.failed.load(Ordering::Acquire) {
            return Err(PtyError::Io(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the terminal is closed",
            )));
        }
        match writer
            .sender
            .send_timeout(bytes.to_vec(), Duration::from_millis(5))
        {
            Ok(()) => Ok(()),
            Err(SendTimeoutError::Timeout(_)) => Err(PtyError::Io(io::Error::new(
                io::ErrorKind::WouldBlock,
                "the program is not reading input",
            ))),
            Err(SendTimeoutError::Disconnected(_)) => Err(PtyError::Io(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the terminal is closed",
            ))),
        }
    }

    /// Change the window size on the master; the kernel sends `SIGWINCH` to the child.
    pub fn resize(&mut self, size: Size) -> Result<(), PtyError> {
        set_winsize(&self.master, size)
    }

    /// The child's exit status if it has already exited.
    pub fn child(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    /// The group of processes the terminal hands input to, as the kernel reports it.
    ///
    /// `tcgetpgrp` names the group the line discipline hands input to, so a program the
    /// shell started in the foreground replaces the shell here and gives way back when it
    /// exits. `None` when the terminal has no foreground group (a fresh PTY answers pid 0).
    ///
    /// The answer costs an ioctl and nothing else: the name of the group comes from the
    /// filesystem, which is a separate step ([`process_name`]).
    pub fn foreground_pgid(&self) -> Option<u32> {
        let pgid = tcgetpgrp(&self.master).ok()?;
        u32::try_from(pgid.as_raw_pid()).ok()
    }

    /// The process group of the shell this PTY was spawned with.
    ///
    /// The child becomes the session leader, so its pid is its process group id.
    pub(crate) fn shell_pgid(&self) -> u32 {
        self.child.id()
    }

    /// The name of the process currently in the terminal's foreground process group, as
    /// the kernel reports it (`bash`, `zsh`, `vim`).
    ///
    /// `None` when the terminal has no foreground group or the group's name cannot be
    /// read.
    pub fn foreground_name(&self) -> Option<String> {
        process_name(self.foreground_pgid()?)
    }

    /// Signal every process in the session: the shell's own group and the foreground
    /// group, which is where a running job lives once the shell has handed the terminal
    /// over to it.
    #[allow(unsafe_code)] // `libc::kill` has no safe wrapper in rustix for an arbitrary pgid
    fn signal_session(&self) {
        let shell = self.shell_pgid();
        let foreground = self.foreground_pgid();
        for pgid in [foreground, Some(shell)].into_iter().flatten() {
            if pgid <= 1 {
                continue;
            }
            // SAFETY: the pid is the session leader this PTY spawned (or its foreground
            // group), never our own: the child called `setsid` before exec. A negative pid
            // addresses the process group, so background jobs the shell started in other
            // groups keep running only if the terminal hangup in `Drop` does not reach
            // them.
            let result = unsafe { libc::kill(-(pgid as libc::pid_t), libc::SIGKILL) };
            if result == -1 {
                let error = io::Error::last_os_error();
                tracing::debug!(%error, pgid, "pty: kill group failed");
            }
        }
    }

    /// `SIGKILL` the child and its process groups if the session is still running.
    pub fn kill(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            self.signal_session();
            return;
        }
        self.signal_session();
        if let Err(error) = self.child.kill() {
            tracing::debug!(%error, "pty: kill failed");
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.signal_session();
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            if let Err(error) = self.child.kill() {
                tracing::debug!(%error, "pty: kill on drop failed");
            }
            if let Err(error) = self.child.wait() {
                tracing::debug!(%error, "pty: wait on drop failed");
            }
        }

        // The reader checks this between poll timeouts and blocked sends, so joining is
        // bounded even when the slave stays open in a grandchild or the channel is full.
        self.stop.store(true, Ordering::Release);
        if let Some(mut writer) = self.writer.take() {
            // Close the queue so a writer parked in `recv_timeout` exits promptly; a
            // write in progress polls with a short timeout and sees the stop flag.
            drop(writer.sender);
            if let Some(handle) = writer.handle.take()
                && handle.join().is_err()
            {
                tracing::debug!("pty: writer thread panicked");
            }
        }
        if let Some(reader) = self.reader.take()
            && reader.join().is_err()
        {
            tracing::debug!("pty: reader thread panicked");
        }
    }
}

/// The name of the process group `pgid`, as the kernel reports it.
///
/// The name comes from a file in `/proc`, and reading a file costs more than the
/// ioctl that names the group: a thread that draws asks for the group and reads
/// the name here, where the wait does not stop the window.
pub fn process_name(pgid: u32) -> Option<String> {
    let comm = read_to_string(format!("/proc/{pgid}/comm")).ok()?;
    let name = comm.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Whether the process group leader `pgid` runs with elevated privileges.
///
/// Elevated means any of the process's real, effective, saved, or filesystem uids
/// is root, the effective uid differs from the real one (a setuid program), or the
/// effective capability set is non-empty. A process `/proc` cannot describe is
/// treated as unprivileged.
pub fn process_elevated(pgid: u32) -> bool {
    match read_to_string(format!("/proc/{pgid}/status")) {
        Ok(status) => status_has_elevated_privileges(&status),
        Err(_) => {
            std::fs::metadata(format!("/proc/{pgid}")).is_ok_and(|metadata| metadata.uid() == 0)
        }
    }
}

/// Whether a `/proc/<pid>/status` body describes an elevated process.
fn status_has_elevated_privileges(status: &str) -> bool {
    let mut uids = [None; 4];
    let mut uid_count = 0usize;
    let mut capabilities = false;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            for field in rest.split_whitespace().take(uids.len()) {
                uids[uid_count] = field.parse::<u32>().ok();
                uid_count += 1;
            }
        } else if let Some(rest) = line.strip_prefix("CapEff:")
            && let Ok(mask) = u64::from_str_radix(rest.trim(), 16)
        {
            capabilities = mask != 0;
        }
    }
    let root = uids[..uid_count].contains(&Some(0));
    let setuid = uid_count >= 2
        && matches!((uids[0], uids[1]), (Some(real), Some(effective)) if real != effective);
    root || setuid || capabilities
}

/// The reader thread: poll the master, read up to [`READ_BUFFER`] bytes at a time, and
/// publish until the program closes the terminal or the owner drops the PTY.
fn read_loop(master: OwnedFd, sender: Sender<PtyEvent>, stop: Arc<AtomicBool>, wake: Wake) {
    let mut buffer = vec![0_u8; READ_BUFFER];
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: POLL_INTERVAL.subsec_nanos() as _,
    };
    // A zero timeout asks "is more data there right now?" without waiting.
    let immediately = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };

    'reader: while !stop.load(Ordering::Acquire) {
        let mut fds = [PollFd::new(&master, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => continue,
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => {
                tracing::debug!(%error, "pty: poll failed");
                break;
            }
        }

        // Fill one `READ_BUFFER` rather than shipping every `read(2)`. A program in line
        // mode writes a line at a time, and a message plus a channel wake per line is far
        // more expensive than the bytes; coalescing here keeps the UI's drain cheap. The
        // extra reads are only issued when the kernel has the data already, so shipping is
        // never delayed by a blocking read.
        let mut filled = 0;
        let mut eof = false;
        let batch_start = Instant::now();
        loop {
            match rustix::io::read(&master, &mut buffer[filled..]) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(count) => {
                    filled += count;
                    if filled == buffer.len() || batch_start.elapsed() >= COALESCE_TIME {
                        break;
                    }
                    let mut fds = [PollFd::new(&master, PollFlags::IN)];
                    match poll(&mut fds, Some(&immediately)) {
                        Ok(0) => break,
                        Ok(_) => {}
                        Err(rustix::io::Errno::INTR) => break,
                        Err(error) => {
                            tracing::debug!(%error, "pty: poll failed");
                            eof = true;
                            break;
                        }
                    }
                }
                Err(rustix::io::Errno::INTR) => {}
                // The master is nonblocking; a spurious wake between poll and read is
                // simply no data.
                Err(rustix::io::Errno::AGAIN) => break,
                Err(error) => {
                    tracing::debug!(%error, "pty: read failed");
                    eof = true;
                    break;
                }
            }
        }

        if filled > 0 {
            if !send(&sender, &stop, PtyEvent::Data(buffer[..filled].to_vec())) {
                return;
            }
            wake.notify();
        }
        if eof {
            break 'reader;
        }
    }

    if send(&sender, &stop, PtyEvent::Closed) {
        wake.notify();
    }
}

/// The writer thread: take queued input and write it to the nonblocking master,
/// polling for room with a short timeout so it checks the stop flag and drop stays
/// bounded even when the child stops reading.
fn write_loop(
    master: OwnedFd,
    receiver: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
) {
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: POLL_INTERVAL.subsec_nanos() as _,
    };
    while !stop.load(Ordering::Acquire) {
        let bytes = match receiver.recv_timeout(POLL_INTERVAL) {
            Ok(bytes) => bytes,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut written = 0;
        while written < bytes.len() {
            if stop.load(Ordering::Acquire) {
                return;
            }
            match rustix::io::write(&master, &bytes[written..]) {
                Ok(0) => {
                    failed.store(true, Ordering::Release);
                    return;
                }
                Ok(count) => written += count,
                Err(rustix::io::Errno::INTR) => {}
                Err(rustix::io::Errno::AGAIN) => {
                    let mut fds = [PollFd::new(&master, PollFlags::OUT)];
                    match poll(&mut fds, Some(&timeout)) {
                        Ok(_) => {}
                        Err(rustix::io::Errno::INTR) => {}
                        Err(error) => {
                            tracing::debug!(%error, "pty: write poll failed");
                            failed.store(true, Ordering::Release);
                            return;
                        }
                    }
                }
                Err(error) => {
                    tracing::debug!(%error, "pty: write failed");
                    failed.store(true, Ordering::Release);
                    return;
                }
            }
        }
    }
}

/// Send one event, giving up when the stop flag is raised or every receiver is gone.
///
/// A plain blocking send could park this thread forever when the bounded channel is full
/// and the session is being dropped; the timeout keeps [`Pty`]'s drop bounded.
fn send(sender: &Sender<PtyEvent>, stop: &AtomicBool, mut event: PtyEvent) -> bool {
    loop {
        match sender.send_timeout(event, POLL_INTERVAL) {
            Ok(()) => return true,
            Err(SendTimeoutError::Timeout(returned)) => {
                if stop.load(Ordering::Acquire) {
                    return false;
                }
                event = returned;
            }
            Err(SendTimeoutError::Disconnected(_)) => return false,
        }
    }
}

fn set_winsize(fd: impl AsFd, size: Size) -> Result<(), PtyError> {
    let winsize = Winsize {
        ws_row: size.rows,
        ws_col: size.cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    tcsetwinsize(fd, winsize).map_err(io_errno)
}

/// Kill and reap the child when setup fails after it was spawned.
fn abort(child: &mut Child, error: io::Error) -> PtyError {
    if let Err(kill_error) = child.kill() {
        tracing::debug!(%kill_error, "pty: kill after setup failure failed");
    }
    if let Err(wait_error) = child.wait() {
        tracing::debug!(%wait_error, "pty: wait after setup failure failed");
    }
    PtyError::Io(error)
}

fn io_errno(error: rustix::io::Errno) -> PtyError {
    PtyError::Io(io::Error::from(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_user_process_is_not_elevated() {
        let status = "Name:\tsh\nUid:\t1000\t1000\t1000\t1000\nCapEff:\t0000000000000000\n";
        assert!(!status_has_elevated_privileges(status));
    }

    #[test]
    fn root_and_elevated_processes_are_detected() {
        // Root shell.
        assert!(status_has_elevated_privileges(
            "Uid:\t0\t0\t0\t0\nCapEff:\t0000000000000000\n"
        ));
        // Setuid root binary.
        assert!(status_has_elevated_privileges(
            "Uid:\t1000\t0\t0\t0\nCapEff:\t0000000000000000\n"
        ));
        // Saved root kept after dropping the effective uid.
        assert!(status_has_elevated_privileges(
            "Uid:\t1000\t1000\t0\t0\nCapEff:\t0000000000000000\n"
        ));
        // Setuid to another user.
        assert!(status_has_elevated_privileges(
            "Uid:\t1000\t1001\t1001\t1001\nCapEff:\t0000000000000000\n"
        ));
        // A file capability, such as ping with cap_net_raw.
        assert!(status_has_elevated_privileges(
            "Uid:\t1000\t1000\t1000\t1000\nCapEff:\t0000000000002000\n"
        ));
    }
}
