//! Terminal effects: what a program asks of the terminal while its bytes are parsed.
//!
//! libghostty-vt delivers effects through per-effect callbacks that run synchronously
//! inside [`Terminal::write`](crate::Terminal::write). A callback must not touch the
//! terminal — it is not reentrant — and must not unwind into C, so the facade turns
//! every effect into an entry in a bounded queue that the embedder drains once the
//! write returns. Nothing here does I/O.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::{cell::RefCell, collections::VecDeque, os::raw::c_void, rc::Rc};

use vtsys::{
    GhosttyClipboardContent, GhosttyClipboardLocation, GhosttyClipboardRead,
    GhosttyClipboardReadReply, GhosttyClipboardReadResult_GHOSTTY_CLIPBOARD_READ_RESULT_DENIED,
    GhosttyClipboardReadResult_GHOSTTY_CLIPBOARD_READ_RESULT_SUCCESS, GhosttyClipboardWrite,
    GhosttyClipboardWriteReply, GhosttyClipboardWriteResult_GHOSTTY_CLIPBOARD_WRITE_RESULT_DENIED,
    GhosttyColorScheme, GhosttyColorScheme_GHOSTTY_COLOR_SCHEME_DARK,
    GhosttyColorScheme_GHOSTTY_COLOR_SCHEME_LIGHT,
    GhosttySemanticPromptKind_GHOSTTY_SEMANTIC_PROMPT_COMMAND_END as PROMPT_COMMAND_END,
    GhosttySemanticPromptKind_GHOSTTY_SEMANTIC_PROMPT_OUTPUT_START as PROMPT_OUTPUT_START,
    GhosttySemanticPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_START as PROMPT_PROMPT_START,
    GhosttySemanticPromptPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_CONTINUATION as PROMPT_KIND_CONTINUATION,
    GhosttySemanticPromptPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_PRIMARY as PROMPT_KIND_PRIMARY,
    GhosttySemanticPromptPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_RIGHT as PROMPT_KIND_RIGHT,
    GhosttySemanticPromptPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_SECONDARY as PROMPT_KIND_SECONDARY,
    GhosttySizeReportSize, GhosttyString, GhosttyTerminal, GhosttyTerminalDesktopNotification,
    GhosttyTerminalProgressReport, GhosttyTerminalProgressState,
    GhosttyTerminalProgressState_GHOSTTY_TERMINAL_PROGRESS_STATE_ERROR as PROGRESS_ERROR,
    GhosttyTerminalProgressState_GHOSTTY_TERMINAL_PROGRESS_STATE_INDETERMINATE as PROGRESS_INDETERMINATE,
    GhosttyTerminalProgressState_GHOSTTY_TERMINAL_PROGRESS_STATE_PAUSE as PROGRESS_PAUSE,
    GhosttyTerminalProgressState_GHOSTTY_TERMINAL_PROGRESS_STATE_REMOVE as PROGRESS_REMOVE,
    GhosttyTerminalProgressState_GHOSTTY_TERMINAL_PROGRESS_STATE_SET as PROGRESS_SET,
    GhosttyTerminalSemanticPrompt, GhosttyWriter,
};

use crate::{handle::guard_ffi, terminal::Size};

/// Effects a program can queue faster than an embedder drains them are dropped oldest
/// first; [`Terminal::dropped_effects`](crate::Terminal::dropped_effects) reports how many.
const CAPACITY: usize = 4096;

/// Consecutive protocol replies are coalesced up to this many bytes; after that they stay
/// separate entries so one flush cannot grow without bound. Order is always preserved.
const WRITE_PTY_LIMIT: usize = 64 * 1024;

/// Something a program asked the terminal to do.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Effect {
    /// Bytes to write back to the program: DSR, DA, DECRQM and other protocol replies.
    ///
    /// Consecutive replies are coalesced into one buffer, up to a bounded size.
    WritePty(Vec<u8>),
    /// The program rang the bell.
    Bell,
    /// The program changed the window title (OSC 0/2); read it with
    /// [`Terminal::title`](crate::Terminal::title).
    TitleChanged,
    /// The program changed its working directory (OSC 7 and friends); read it with
    /// [`Terminal::pwd`](crate::Terminal::pwd).
    PwdChanged,
    /// The program reset the terminal (RIS).
    Reset,
    /// The program tried to write the clipboard (OSC 52, OSC 5522). The facade denied it;
    /// the request is queued so the embedder can show what was refused.
    ClipboardWrite {
        location: ClipboardLocation,
        contents: Vec<ClipboardContent>,
    },
    /// The program tried to read the clipboard, and the request was refused.
    ///
    /// Reads granted by a user paste, image reads after the host staged the
    /// clipboard, and MIME-type listings are answered instead and raise no effect.
    ClipboardRead { location: ClipboardLocation },
    /// A command the shell reported through OSC 133 started running: its output is what
    /// the terminal receives from here on.
    CommandStarted {
        /// The command line the shell reported, empty when it reported none.
        text: String,
    },
    /// A command the shell reported through OSC 133 finished running. Only raised when the
    /// shell also reported the command's output starting, so an empty prompt is not a command.
    CommandFinished {
        /// The shell's exit status, when it reported one.
        exit_code: Option<i32>,
    },
    /// The shell started drawing a prompt. This is the boundary a capture window closes on.
    PromptBoundary {
        /// Which prompt the shell is drawing.
        kind: PromptKind,
    },
    /// The program asked the desktop to show a notification (OSC 9 / OSC 777).
    DesktopNotification { title: String, body: String },
    /// The program reported its progress (OSC 9;4).
    Progress {
        state: ProgressState,
        progress: Option<u8>,
    },
}

/// A program's reported progress state (OSC 9;4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProgressState {
    /// Clear the progress indicator.
    Remove,
    /// Progress is known; `progress` on the effect carries 0–100.
    Set,
    /// The task failed.
    Error,
    /// Progress is running but its percentage is unknown.
    Indeterminate,
    /// The task is paused.
    Pause,
}

/// Which prompt a shell is drawing, as reported by OSC 133.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PromptKind {
    /// The main prompt, drawn before each command.
    Primary,
    /// A prompt at the right edge of the line, such as zsh's RPROMPT.
    Right,
    /// A prompt at the start of an extra line of a command that spans several lines.
    Continuation,
    /// Another prompt for extra input, such as bash's PS2.
    Secondary,
}

/// Map the prompt kind libghostty-vt reports onto [`PromptKind`].
///
/// An unknown value becomes [`PromptKind::Primary`]: a shell that invents a kind still
/// drew a prompt, and a boundary at the wrong kind beats no boundary at all.
fn prompt_kind_from_raw(raw: u32) -> PromptKind {
    match raw {
        PROMPT_KIND_PRIMARY => PromptKind::Primary,
        PROMPT_KIND_RIGHT => PromptKind::Right,
        PROMPT_KIND_CONTINUATION => PromptKind::Continuation,
        PROMPT_KIND_SECONDARY => PromptKind::Secondary,
        _ => PromptKind::Primary,
    }
}

/// Which clipboard a program addressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClipboardLocation {
    /// The system clipboard.
    Standard,
    /// The X11 selection clipboard.
    Selection,
    /// The X11 primary selection.
    Primary,
}

/// One MIME-typed representation of clipboard content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardContent {
    pub mime: Vec<u8>,
    pub data: Vec<u8>,
}

/// The terminal's answer to a color-scheme query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScheme {
    Light,
    Dark,
}

impl ColorScheme {
    fn as_raw(self) -> GhosttyColorScheme {
        match self {
            Self::Light => GhosttyColorScheme_GHOSTTY_COLOR_SCHEME_LIGHT,
            Self::Dark => GhosttyColorScheme_GHOSTTY_COLOR_SCHEME_DARK,
        }
    }
}

/// The queue effects land in, plus the state the return-valued callbacks answer from.
///
/// The owning [`Terminal`](crate::Terminal) hands libghostty-vt a pointer to this and keeps
/// it alive for as long as the terminal handle exists. Callbacks never see the terminal.
pub(crate) struct EffectSink {
    queue: VecDeque<Effect>,
    dropped: usize,
    size: Size,
    color_scheme: ColorScheme,
    /// OSC 133 reported a command's output starting, so the next command end names a real
    /// command rather than a freshly drawn prompt.
    command_open: bool,
    /// The clipboard representations the host last staged for a paste. A
    /// grant from that paste (or a list-only request) reads these back.
    clipboard: Vec<ClipboardContent>,
    /// While a terminal paste is in flight, its write_pty output is captured
    /// here so the caller can write it directly instead of queueing it.
    paste_output: Option<Vec<u8>>,
}

impl EffectSink {
    pub(crate) fn new(size: Size, color_scheme: ColorScheme) -> Self {
        Self {
            queue: VecDeque::new(),
            dropped: 0,
            size,
            color_scheme,
            command_open: false,
            clipboard: Vec::new(),
            paste_output: None,
        }
    }

    pub(crate) fn push(&mut self, effect: Effect) {
        if let Effect::WritePty(bytes) = &effect
            && let Some(Effect::WritePty(last)) = self.queue.back_mut()
            && last.len() + bytes.len() <= WRITE_PTY_LIMIT
        {
            last.extend_from_slice(bytes);
            return;
        }
        if self.queue.len() == CAPACITY {
            self.queue.pop_front();
            self.dropped += 1;
        }
        self.queue.push_back(effect);
    }

    pub(crate) fn take(&mut self) -> Vec<Effect> {
        self.queue.drain(..).collect()
    }

    pub(crate) fn dropped(&self) -> usize {
        self.dropped
    }

    pub(crate) fn size(&self) -> Size {
        self.size
    }

    pub(crate) fn set_size(&mut self, size: Size) {
        self.size = size;
    }

    pub(crate) fn set_color_scheme(&mut self, scheme: ColorScheme) {
        self.color_scheme = scheme;
    }

    pub(crate) fn set_clipboard(&mut self, contents: &[ClipboardContent]) {
        self.clipboard.clear();
        self.clipboard.extend_from_slice(contents);
    }

    pub(crate) fn clipboard(&self) -> &[ClipboardContent] {
        &self.clipboard
    }

    /// Start capturing `write_pty` output for an in-flight paste and return
    /// the previous capture slot.
    pub(crate) fn begin_paste_output(&mut self) -> Option<Vec<u8>> {
        self.paste_output.replace(Vec::new())
    }

    /// Finish capturing a paste, restoring the previous slot.
    pub(crate) fn end_paste_output(&mut self, previous: Option<Vec<u8>>) -> Vec<u8> {
        let output = self.paste_output.take().unwrap_or_default();
        self.paste_output = previous;
        output
    }
}

/// The representations a paste offers, for the duration of the paste call.
pub(crate) struct PasteSource<'a> {
    pub(crate) contents: &'a [ClipboardContent],
}

/// Supply the data for the MIME type the paste encoder asks for.
pub(crate) unsafe extern "C" fn paste_mime_read(
    userdata: *mut c_void,
    mime: GhosttyString,
    writer: GhosttyWriter,
) -> bool {
    guard_ffi("a paste MIME read", || {
        if userdata.is_null() {
            return false;
        }
        // SAFETY: `userdata` points at the `PasteSource` the paste call keeps
        // alive for this callback.
        let source = unsafe { &*(userdata.cast::<PasteSource<'_>>()) };
        // SAFETY: the library passes a valid `GhosttyString` for this call.
        let mime = unsafe { copy_string(&mime) };
        let Some(data) = source
            .contents
            .iter()
            .find(|content| content.mime == mime)
            .map(|content| content.data.as_slice())
        else {
            return false;
        };
        let Some(write) = writer.write else {
            return false;
        };
        // SAFETY: the writer is borrowed for this call, and the slice points
        // at data owned by the source, which outlives the callback.
        unsafe { write(writer.userdata, data.as_ptr(), data.len()) }
    })
    .unwrap_or(false)
}

/// The sink behind a callback's userdata pointer.
///
/// # Safety
///
/// `userdata` must be the pointer the owning terminal registered, and the sink must still
/// be alive: callbacks only run inside `Terminal::write`, which borrows the terminal
/// mutably, and the terminal keeps the `Rc` until after it frees the handle.
pub(crate) unsafe fn sink<'a>(userdata: *mut c_void) -> &'a RefCell<EffectSink> {
    unsafe { &*userdata.cast::<RefCell<EffectSink>>() }
}

/// Run `f` on the sink. A panic is logged instead of unwinding into C, and a sink that is
/// already borrowed — a bug in this crate, since nothing else can reach it — is skipped.
fn with_sink(userdata: *mut c_void, f: impl FnOnce(&mut EffectSink)) {
    let _ = guard_ffi("an effect callback", || {
        match unsafe { sink(userdata) }.try_borrow_mut() {
            Ok(mut sink) => f(&mut sink),
            Err(_) => tracing::error!("vt: effect queue was already borrowed"),
        }
    });
}

/// Copy a borrowed library string.
///
/// # Safety
///
/// `string` must be a `GhosttyString` the library handed to a callback or to a `get` call
/// that has not been invalidated yet.
pub(crate) unsafe fn copy_string(string: &GhosttyString) -> Vec<u8> {
    if string.ptr.is_null() || string.len == 0 {
        return Vec::new();
    }
    unsafe { std::slice::from_raw_parts(string.ptr, string.len) }.to_vec()
}

/// Decode bytes a shell sent into text.
///
/// The bytes are whatever the program wrote, so they need not be valid UTF-8; invalid
/// bytes become replacement characters instead of an error, because a garbled command line
/// is better than a callback that stops the terminal.
fn lossy_string(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    }
}

pub(crate) unsafe extern "C" fn write_pty(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) {
    if data.is_null() || len == 0 {
        return;
    }
    // SAFETY: `GhosttyTerminalWritePtyFn` documents `data` as `len` bytes borrowed for this
    // call, and never NULL.
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    with_sink(userdata, |sink| {
        if let Some(output) = sink.paste_output.as_mut() {
            output.extend_from_slice(bytes);
        } else {
            sink.push(Effect::WritePty(bytes.to_vec()));
        }
    });
}

pub(crate) unsafe extern "C" fn bell(_terminal: GhosttyTerminal, userdata: *mut c_void) {
    with_sink(userdata, |sink| sink.push(Effect::Bell));
}

pub(crate) unsafe extern "C" fn title_changed(_terminal: GhosttyTerminal, userdata: *mut c_void) {
    with_sink(userdata, |sink| sink.push(Effect::TitleChanged));
}

pub(crate) unsafe extern "C" fn pwd_changed(_terminal: GhosttyTerminal, userdata: *mut c_void) {
    with_sink(userdata, |sink| sink.push(Effect::PwdChanged));
}

pub(crate) unsafe extern "C" fn desktop_notification(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    notification: *const GhosttyTerminalDesktopNotification,
) {
    if notification.is_null() {
        return;
    }
    // SAFETY: the callback contract guarantees `notification` points at a live struct for
    // this call; both strings are copied before the callback returns.
    let notification = unsafe { &*notification };
    // SAFETY: both strings belong to the live notification struct above.
    let title = lossy_string(unsafe { copy_string(&notification.title) });
    // SAFETY: same as above.
    let body = lossy_string(unsafe { copy_string(&notification.body) });
    with_sink(userdata, |sink| {
        sink.push(Effect::DesktopNotification { title, body });
    });
}

pub(crate) unsafe extern "C" fn progress_report(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    report: *const GhosttyTerminalProgressReport,
) {
    if report.is_null() {
        return;
    }
    // SAFETY: the callback contract guarantees `report` points at a live struct for this
    // call.
    let report = unsafe { &*report };
    let state = progress_state_from_raw(report.state);
    let progress = (report.progress >= 0).then_some(report.progress as u8);
    with_sink(userdata, |sink| {
        sink.push(Effect::Progress { state, progress });
    });
}

fn progress_state_from_raw(raw: GhosttyTerminalProgressState) -> ProgressState {
    if raw == PROGRESS_REMOVE {
        ProgressState::Remove
    } else if raw == PROGRESS_SET {
        ProgressState::Set
    } else if raw == PROGRESS_ERROR {
        ProgressState::Error
    } else if raw == PROGRESS_INDETERMINATE {
        ProgressState::Indeterminate
    } else if raw == PROGRESS_PAUSE {
        ProgressState::Pause
    } else {
        ProgressState::Remove
    }
}

pub(crate) unsafe extern "C" fn reset(_terminal: GhosttyTerminal, userdata: *mut c_void) {
    with_sink(userdata, |sink| {
        sink.command_open = false;
        sink.push(Effect::Reset);
    });
}

pub(crate) unsafe extern "C" fn semantic_prompt(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    event: *const GhosttyTerminalSemanticPrompt,
) {
    if event.is_null() {
        return;
    }
    // SAFETY: `GhosttyTerminalSemanticPromptFn` documents `event` as a struct borrowed for
    // this call and never NULL. Its strings are copied below, so nothing outlives the
    // callback.
    let event = unsafe { &*event };
    if event.kind == PROMPT_OUTPUT_START {
        // SAFETY: `event.command` is a `GhosttyString` the library handed to this callback
        // and only borrows for its duration.
        let text = lossy_string(unsafe { copy_string(&event.command) });
        with_sink(userdata, |sink| {
            sink.command_open = true;
            sink.push(Effect::CommandStarted { text });
        });
    } else if event.kind == PROMPT_COMMAND_END {
        let exit_code = event.has_exit_code.then_some(event.exit_code);
        with_sink(userdata, |sink| {
            if sink.command_open {
                sink.command_open = false;
                sink.push(Effect::CommandFinished { exit_code });
            }
        });
    } else if event.kind == PROMPT_PROMPT_START {
        let kind = prompt_kind_from_raw(event.prompt_kind);
        with_sink(userdata, |sink| {
            // A new prompt means any previous command cannot still be running.
            sink.command_open = false;
            sink.push(Effect::PromptBoundary { kind });
        });
    }
}

/// Answer an XTWINOPS or mode-2048 size query from the geometry the embedder last set.
pub(crate) unsafe extern "C" fn size(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    out_size: *mut GhosttySizeReportSize,
) -> bool {
    if out_size.is_null() {
        return false;
    }
    let mut answered = false;
    with_sink(userdata, |sink| {
        // SAFETY: checked non-null above; the library owns the struct and only reads it
        // after this callback returns.
        unsafe {
            *out_size = GhosttySizeReportSize {
                rows: sink.size().rows,
                columns: sink.size().cols,
                cell_width: sink.size().cell_width,
                cell_height: sink.size().cell_height,
            };
        }
        answered = true;
    });
    answered
}

/// Answer a color-scheme query (CSI ? 996 n) with the scheme the embedder configured.
pub(crate) unsafe extern "C" fn color_scheme(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    out_scheme: *mut GhosttyColorScheme,
) -> bool {
    if out_scheme.is_null() {
        return false;
    }
    let mut answered = false;
    with_sink(userdata, |sink| {
        // SAFETY: checked non-null above; the library owns the value and only reads it
        // after this callback returns.
        unsafe { *out_scheme = sink.color_scheme.as_raw() };
        answered = true;
    });
    answered
}

/// Deny a clipboard write and queue the request so the embedder can show what was refused.
///
/// Spec §8.2: clipboard writes are denied by default. The library pauses the VT stream
/// while this runs and treats a missing reply as a denial, so the reply is explicit.
pub(crate) unsafe extern "C" fn clipboard_write(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    write: *const GhosttyClipboardWrite,
) {
    if write.is_null() {
        return;
    }
    // SAFETY: the library passes a live `GhosttyClipboardWrite` borrowed for this call; its
    // `contents` array holds `contents_len` entries borrowed for the same call.
    let request = unsafe { &*write };
    let location = match clipboard_location(request.location) {
        Some(location) => location,
        None => {
            tracing::warn!(
                location = request.location,
                "vt: clipboard write to an unknown location"
            );
            reply_write_denied(request);
            return;
        }
    };

    let mut contents = Vec::new();
    with_sink(userdata, |sink| {
        if !request.contents.is_null() {
            // SAFETY: as above.
            let entries =
                unsafe { std::slice::from_raw_parts(request.contents, request.contents_len) };
            contents = entries
                .iter()
                .map(|content| ClipboardContent {
                    // SAFETY: each entry's strings are borrowed for this call.
                    mime: unsafe { copy_string(&content.mime) },
                    data: unsafe { copy_string(&content.data) },
                })
                .collect();
        }
        sink.push(Effect::ClipboardWrite { location, contents });
    });
    reply_write_denied(request);
}

/// Answer a clipboard read, or deny it.
///
/// OSC 52 reads are refused, as before. A Kitty clipboard read is answered
/// only when the user's own paste granted it; an ungranted request is served
/// only for an empty-MIME targets listing, matching the library contract that
/// only listings are answered without prompting.
pub(crate) unsafe extern "C" fn clipboard_read(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    read: *const GhosttyClipboardRead,
) {
    if read.is_null() {
        return;
    }
    // SAFETY: the library passes a live `GhosttyClipboardRead` borrowed for this call.
    let request = unsafe { &*read };
    let Some(location) = clipboard_location(request.location) else {
        tracing::warn!(
            location = request.location,
            "vt: clipboard read from an unknown location"
        );
        reply_clipboard_read(read, request, &[], &[], false);
        return;
    };

    let requested = unsafe { request_mimes(request) };
    // A targets listing without specific MIME types is the one ungranted request the
    // clipboard protocol answers; any request that names content types needs the user's
    // paste grant.
    let wants_targets = request.list && requested.is_empty();
    let allowed = request.granted || wants_targets;

    if !allowed {
        with_sink(userdata, |sink| {
            sink.push(Effect::ClipboardRead { location })
        });
        reply_clipboard_read(read, request, &[], &[], false);
        return;
    }

    let (contents, available) = guard_ffi("a clipboard read reply", || {
        // SAFETY: `userdata` is the sink the owning terminal registered.
        let clipboard = unsafe { sink(userdata) }
            .try_borrow()
            .map(|sink| sink.clipboard().to_vec())
            .unwrap_or_default();
        let available: Vec<Vec<u8>> = clipboard
            .iter()
            .map(|content| content.mime.clone())
            .collect();
        let contents: Vec<ClipboardContent> = if request.granted {
            requested
                .iter()
                .filter_map(|mime| {
                    clipboard
                        .iter()
                        .find(|content| {
                            content.mime == *mime
                                || (is_text_mime(&content.mime) && is_text_mime(mime))
                        })
                        .map(|content| ClipboardContent {
                            mime: mime.clone(),
                            data: content.data.clone(),
                        })
                })
                .collect()
        } else {
            Vec::new()
        };
        (contents, available)
    })
    .unwrap_or_default();

    reply_clipboard_read(read, request, &contents, &available, true);
}

/// Copy the MIME list of a read request.
unsafe fn request_mimes(request: &GhosttyClipboardRead) -> Vec<Vec<u8>> {
    if request.mimes.is_null() || request.mimes_len == 0 {
        return Vec::new();
    }
    // SAFETY: the library passes `mimes_len` valid string views for the callback.
    let mimes = unsafe { std::slice::from_raw_parts(request.mimes, request.mimes_len) };
    mimes
        .iter()
        .map(|mime| unsafe { copy_string(mime) })
        .collect()
}

/// Whether a MIME type is a plain-text representation.
fn is_text_mime(mime: &[u8]) -> bool {
    mime.starts_with(b"text/plain")
        || matches!(mime, b"UTF8_STRING" | b"STRING" | b"TEXT" | b"text")
}

/// Answer a clipboard read request with owned representations.
fn reply_clipboard_read(
    read: *const GhosttyClipboardRead,
    request: &GhosttyClipboardRead,
    contents: &[ClipboardContent],
    available: &[Vec<u8>],
    served: bool,
) {
    let raw_contents: Vec<GhosttyClipboardContent> = contents
        .iter()
        .map(|content| GhosttyClipboardContent {
            mime: ghostty_string_bytes(&content.mime),
            data: ghostty_string_bytes(&content.data),
        })
        .collect();
    let raw_available: Vec<GhosttyString> = available
        .iter()
        .map(|mime| ghostty_string_bytes(mime))
        .collect();
    let reply = GhosttyClipboardReadReply {
        size: size_of::<GhosttyClipboardReadReply>(),
        result: if served {
            GhosttyClipboardReadResult_GHOSTTY_CLIPBOARD_READ_RESULT_SUCCESS
        } else {
            GhosttyClipboardReadResult_GHOSTTY_CLIPBOARD_READ_RESULT_DENIED
        },
        contents: if raw_contents.is_empty() {
            std::ptr::null()
        } else {
            raw_contents.as_ptr()
        },
        contents_len: raw_contents.len(),
        available: if raw_available.is_empty() {
            std::ptr::null()
        } else {
            raw_available.as_ptr()
        },
        available_len: raw_available.len(),
        remember: false,
    };
    if let Some(reply_fn) = request.reply {
        // SAFETY: the library owns `request` for this call and documents `reply` as the
        // function to answer it with; `reply` is a sized struct, which the callee reads.
        unsafe { reply_fn(read, &reply) };
    }
}

/// A borrowed `GhosttyString` over bytes that outlive the call.
pub(crate) fn ghostty_string_bytes(bytes: &[u8]) -> GhosttyString {
    GhosttyString {
        ptr: bytes.as_ptr(),
        len: bytes.len(),
    }
}

fn reply_write_denied(request: &GhosttyClipboardWrite) {
    let reply = GhosttyClipboardWriteReply {
        size: size_of::<GhosttyClipboardWriteReply>(),
        result: GhosttyClipboardWriteResult_GHOSTTY_CLIPBOARD_WRITE_RESULT_DENIED,
        remember: false,
    };
    if let Some(reply_fn) = request.reply {
        // SAFETY: `request` is the library's own struct for this call, and `reply` is the
        // sized struct the callee reads.
        unsafe { reply_fn(std::ptr::from_ref(request), &reply) };
    }
}

pub(crate) fn clipboard_location_raw(location: ClipboardLocation) -> GhosttyClipboardLocation {
    use vtsys::{
        GhosttyClipboardLocation_GHOSTTY_CLIPBOARD_LOCATION_PRIMARY as PRIMARY,
        GhosttyClipboardLocation_GHOSTTY_CLIPBOARD_LOCATION_SELECTION as SELECTION,
        GhosttyClipboardLocation_GHOSTTY_CLIPBOARD_LOCATION_STANDARD as STANDARD,
    };
    match location {
        ClipboardLocation::Standard => STANDARD,
        ClipboardLocation::Selection => SELECTION,
        ClipboardLocation::Primary => PRIMARY,
    }
}

fn clipboard_location(raw: GhosttyClipboardLocation) -> Option<ClipboardLocation> {
    use vtsys::{
        GhosttyClipboardLocation_GHOSTTY_CLIPBOARD_LOCATION_PRIMARY as PRIMARY,
        GhosttyClipboardLocation_GHOSTTY_CLIPBOARD_LOCATION_SELECTION as SELECTION,
        GhosttyClipboardLocation_GHOSTTY_CLIPBOARD_LOCATION_STANDARD as STANDARD,
    };
    match raw {
        STANDARD => Some(ClipboardLocation::Standard),
        SELECTION => Some(ClipboardLocation::Selection),
        PRIMARY => Some(ClipboardLocation::Primary),
        _ => None,
    }
}

/// The sink a terminal registers as its effect userdata.
///
/// The address is the `Rc`'s heap allocation, which stays put when the terminal moves and
/// lives until after the terminal handle is freed.
pub(crate) fn userdata(sink: &Rc<RefCell<EffectSink>>) -> *mut c_void {
    Rc::as_ptr(sink).cast_mut().cast()
}

/// A `GhosttyString` holding `text`, for value options that take one.
pub(crate) fn ghostty_string(text: &str) -> GhosttyString {
    ghostty_string_bytes(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink() -> Rc<RefCell<EffectSink>> {
        Rc::new(RefCell::new(EffectSink::new(
            Size::new(80, 24, 9, 18),
            ColorScheme::Dark,
        )))
    }

    #[test]
    fn consecutive_replies_coalesce() {
        let sink = sink();
        let mut inner = sink.borrow_mut();
        inner.push(Effect::WritePty(b"\x1b[1;1R".to_vec()));
        inner.push(Effect::WritePty(b"\x1b[?25;1$y".to_vec()));
        inner.push(Effect::Bell);
        assert_eq!(
            inner.take(),
            vec![
                Effect::WritePty(b"\x1b[1;1R\x1b[?25;1$y".to_vec()),
                Effect::Bell,
            ]
        );
    }

    #[test]
    fn a_full_queue_drops_the_oldest_and_counts_it() {
        let sink = sink();
        let mut inner = sink.borrow_mut();
        for _ in 0..=CAPACITY {
            inner.push(Effect::Bell);
        }
        assert_eq!(inner.take().len(), CAPACITY);
        assert_eq!(inner.dropped(), 1);
    }

    #[test]
    fn every_known_prompt_kind_maps_to_its_own_kind() {
        assert_eq!(
            prompt_kind_from_raw(PROMPT_KIND_PRIMARY),
            PromptKind::Primary
        );
        assert_eq!(prompt_kind_from_raw(PROMPT_KIND_RIGHT), PromptKind::Right);
        assert_eq!(
            prompt_kind_from_raw(PROMPT_KIND_CONTINUATION),
            PromptKind::Continuation
        );
        assert_eq!(
            prompt_kind_from_raw(PROMPT_KIND_SECONDARY),
            PromptKind::Secondary
        );
    }

    #[test]
    fn an_unknown_prompt_kind_is_the_main_prompt() {
        assert_eq!(prompt_kind_from_raw(4242), PromptKind::Primary);
    }

    #[test]
    fn a_command_line_that_is_not_utf8_is_reported_lossily() {
        let sink = sink();
        let bytes = b"echo \xff".to_vec();
        let event = GhosttyTerminalSemanticPrompt {
            kind: PROMPT_OUTPUT_START,
            prompt_kind: PROMPT_KIND_PRIMARY,
            has_exit_code: false,
            exit_code: 0,
            command: GhosttyString {
                ptr: bytes.as_ptr(),
                len: bytes.len(),
            },
            error: GhosttyString {
                ptr: std::ptr::null(),
                len: 0,
            },
        };
        // SAFETY: the event borrows `bytes`, which outlives the call, and the terminal is
        // never dereferenced.
        unsafe { semantic_prompt(std::ptr::null_mut(), userdata(&sink), &event) };
        assert_eq!(
            sink.borrow_mut().take(),
            vec![Effect::CommandStarted {
                text: "echo \u{fffd}".to_string()
            }]
        );
    }
}
