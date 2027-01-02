//! Remote protocol v2: framed envelope, message kinds and payload codecs.
//!
//! Every frame is a 9-byte header — one kind byte, a big-endian `u32` id, a big-endian
//! `u32` payload length — followed by the payload. The protocol major version lives in
//! the daemon socket name and in `HELLO`, not in the header. Frame payloads are capped
//! at 8 MiB; file transfers are chunked well below that (see [`CHUNK_SIZE`]).

use std::fmt;

use sha2::Digest as _;
use workspace_fs::{FileChange, SearchHit, TreeRow};

/// The protocol major version. A daemon socket and a client of different majors never
/// speak to each other.
pub const PROTOCOL_MAJOR: u16 = 2;
/// The protocol minor version; additive changes only.
pub const PROTOCOL_MINOR: u16 = 0;

/// The frame header length: kind, id, payload length.
pub const HEADER: usize = 9;
/// The largest payload a frame may carry.
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
/// The largest chunk a file read or write frame carries.
pub const CHUNK_SIZE: usize = 256 * 1024;
/// The hard ceiling for a file transfer chunk.
pub const MAX_CHUNK_SIZE: usize = 1024 * 1024;

// Session and health.
pub const HELLO: u8 = 0;
pub const PING: u8 = 1;
pub const PONG: u8 = 2;
pub const SHUTDOWN: u8 = 3;
pub const ERROR: u8 = 4;

// PTY multiplexing.
pub const OPEN: u8 = 10;
pub const OPENED: u8 = 11;
pub const INPUT: u8 = 12;
pub const RESIZE: u8 = 13;
pub const CLOSE: u8 = 14;
pub const DATA: u8 = 15;
pub const CLOSED: u8 = 16;
pub const ATTACH: u8 = 17;
pub const ATTACHED: u8 = 18;

// Filesystem queries.
pub const STAT: u8 = 20;
pub const STAT_RESULT: u8 = 21;
pub const LIST_DIR: u8 = 22;
pub const LIST_DIR_RESULT: u8 = 23;
pub const TREE_SCAN: u8 = 24;
pub const TREE_SCAN_RESULT: u8 = 25;
pub const READ: u8 = 26;
pub const READ_CHUNK: u8 = 27;
pub const READ_END: u8 = 28;
pub const SEARCH: u8 = 29;
pub const SEARCH_RESULT: u8 = 30;
pub const SEARCH_DONE: u8 = 31;
pub const GIT_INFO: u8 = 32;
pub const GIT_INFO_RESULT: u8 = 33;

// Filesystem mutations.
pub const WRITE_BEGIN: u8 = 40;
pub const WRITE_READY: u8 = 41;
pub const WRITE_CHUNK: u8 = 42;
pub const WRITE_ACK: u8 = 43;
pub const WRITE_COMMIT: u8 = 44;
pub const WRITE_ABORT: u8 = 45;
pub const MKDIR: u8 = 47;
pub const RENAME: u8 = 48;
pub const COPY: u8 = 49;
pub const REMOVE: u8 = 50;
pub const OK: u8 = 51;

// Watches and cancellation.
pub const WATCH: u8 = 60;
pub const UNWATCH: u8 = 61;
pub const FS_CHANGED: u8 = 63;
pub const CANCEL: u8 = 70;

/// Capability bits carried in [`Hello::capabilities`].
pub mod caps {
    pub const PTY: u64 = 1 << 0;
    pub const ATTACH: u64 = 1 << 1;
    pub const CHUNKED_FS: u64 = 1 << 2;
    pub const WATCH: u64 = 1 << 3;
    pub const SEARCH: u64 = 1 << 4;
    pub const GIT: u64 = 1 << 5;
    pub const TREE_SCAN: u64 = 1 << 6;
    /// Every capability this protocol build implements.
    pub const ALL: u64 = PTY | ATTACH | CHUNKED_FS | WATCH | SEARCH | GIT | TREE_SCAN;
}

/// One decoded frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub id: u32,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(kind: u8, id: u32, payload: Vec<u8>) -> Self {
        Self { kind, id, payload }
    }
}

/// Encode one frame to its wire bytes.
pub fn encode(kind: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER + payload.len());
    bytes.push(kind);
    bytes.extend_from_slice(&id.to_be_bytes());
    bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

/// Write one frame to `writer`.
pub fn write_frame(
    writer: &mut impl std::io::Write,
    kind: u8,
    id: u32,
    payload: &[u8],
) -> std::io::Result<()> {
    writer.write_all(&encode(kind, id, payload))
}

/// Read one frame; `Ok(None)` on a clean EOF before a header starts.
///
/// A declared payload length above [`MAX_FRAME`] is rejected before allocating.
pub fn read_frame<R: std::io::Read>(reader: &mut R) -> std::io::Result<Option<Frame>> {
    let mut header = [0u8; HEADER];
    match reader.read(&mut header[..1])? {
        0 => return Ok(None),
        _ => reader.read_exact(&mut header[1..])?,
    }
    let kind = header[0];
    let id = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    let len = u32::from_be_bytes([header[5], header[6], header[7], header[8]]) as usize;
    if len > MAX_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "agent frame is too large",
        ));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload)?;
    Ok(Some(Frame { kind, id, payload }))
}

/// A 32-byte content/version tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Etag(pub [u8; 32]);

impl Etag {
    /// The lowercase hex form, for display and logs.
    pub fn to_hex(self) -> String {
        let mut text = String::with_capacity(64);
        for byte in self.0 {
            text.push_str(&format!("{byte:02x}"));
        }
        text
    }

    /// Parse the lowercase (or uppercase) hex form.
    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 64 {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (index, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            let pair = std::str::from_utf8(pair).ok()?;
            bytes[index] = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(Self(bytes))
    }
}

/// A transfer or mutation's stable operation id, used to deduplicate a retried mutation.
pub type OpId = [u8; 16];

/// A fresh operation id.
pub fn new_op_id() -> OpId {
    ulid::Ulid::generate().to_bytes()
}

/// The SHA-256 of a transfer chunk.
pub fn chunk_checksum(bytes: &[u8]) -> [u8; 32] {
    sha2::Sha256::digest(bytes).into()
}

/// Structured filesystem/protocol error codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ErrorCode {
    Io = 1,
    NotFound = 2,
    AlreadyExists = 3,
    Conflict = 4,
    Invalid = 5,
    Busy = 6,
    Unsupported = 7,
    Cancelled = 8,
    PermissionDenied = 9,
    NotDirectory = 10,
    IsDirectory = 11,
}

impl ErrorCode {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(code: u8) -> Option<Self> {
        Some(match code {
            1 => Self::Io,
            2 => Self::NotFound,
            3 => Self::AlreadyExists,
            4 => Self::Conflict,
            5 => Self::Invalid,
            6 => Self::Busy,
            7 => Self::Unsupported,
            8 => Self::Cancelled,
            9 => Self::PermissionDenied,
            10 => Self::NotDirectory,
            11 => Self::IsDirectory,
            _ => return None,
        })
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Io => "io error",
            Self::NotFound => "not found",
            Self::AlreadyExists => "already exists",
            Self::Conflict => "conflict",
            Self::Invalid => "invalid request",
            Self::Busy => "busy",
            Self::Unsupported => "unsupported",
            Self::Cancelled => "cancelled",
            Self::PermissionDenied => "permission denied",
            Self::NotDirectory => "not a directory",
            Self::IsDirectory => "is a directory",
        };
        f.write_str(name)
    }
}

/// An error reply's structured payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorInfo {
    pub code: ErrorCode,
    pub message: String,
    pub etag: Option<Etag>,
}

impl ErrorInfo {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            etag: None,
        }
    }

    pub fn with_etag(mut self, etag: Etag) -> Self {
        self.etag = Some(etag);
        self
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u8(self.code.as_u8());
        out.str(&self.message);
        out.opt_etag(self.etag);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let code = ErrorCode::from_u8(input.u8()?)
            .ok_or_else(|| DecodeError::new("unknown error code"))?;
        let message = input.string()?;
        let etag = input.opt_etag()?;
        input.finish()?;
        Ok(Self {
            code,
            message,
            etag,
        })
    }
}

impl fmt::Display for ErrorInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ErrorInfo {}

/// Encode the payload of an `OK` frame: an optional new etag.
pub fn encode_ok(etag: Option<Etag>) -> Vec<u8> {
    let mut out = Encoder::new();
    out.opt_etag(etag);
    out.finish()
}

/// Decode an `OK` payload.
pub fn decode_ok(payload: &[u8]) -> Result<Option<Etag>, DecodeError> {
    let mut input = Decoder::new(payload);
    let etag = input.opt_etag()?;
    input.finish()?;
    Ok(etag)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(String);

impl DecodeError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DecodeError {}

/// Build a binary message payload.
#[derive(Default)]
pub struct Encoder {
    buf: Vec<u8>,
}

impl Encoder {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    pub fn u8(&mut self, value: u8) -> &mut Self {
        self.buf.push(value);
        self
    }

    pub fn bool(&mut self, value: bool) -> &mut Self {
        self.u8(u8::from(value))
    }

    pub fn u16(&mut self, value: u16) -> &mut Self {
        self.buf.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn u32(&mut self, value: u32) -> &mut Self {
        self.buf.extend_from_slice(&value.to_be_bytes());
        self
    }

    pub fn u64(&mut self, value: u64) -> &mut Self {
        self.buf.extend_from_slice(&value.to_be_bytes());
        self
    }

    /// A length-prefixed byte string.
    pub fn bytes(&mut self, value: &[u8]) -> &mut Self {
        self.u32(value.len() as u32);
        self.buf.extend_from_slice(value);
        self
    }

    /// A length-prefixed UTF-8 string.
    pub fn str(&mut self, value: &str) -> &mut Self {
        self.bytes(value.as_bytes())
    }

    pub fn fixed<const N: usize>(&mut self, value: [u8; N]) -> &mut Self {
        self.buf.extend_from_slice(&value);
        self
    }

    pub fn etag(&mut self, etag: Etag) -> &mut Self {
        self.fixed(etag.0)
    }

    pub fn opt_etag(&mut self, etag: Option<Etag>) -> &mut Self {
        match etag {
            Some(etag) => {
                self.u8(1);
                self.etag(etag);
            }
            None => {
                self.u8(0);
            }
        }
        self
    }

    /// Raw trailing bytes without a length prefix.
    pub fn raw(&mut self, value: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(value);
        self
    }

    pub fn finish(self) -> Vec<u8> {
        self.buf
    }
}

/// Read a binary message payload; every read is bounds-checked against the frame.
pub struct Decoder<'a> {
    buf: &'a [u8],
    at: usize,
}

impl<'a> Decoder<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, at: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.at)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], DecodeError> {
        if len > self.remaining() {
            return Err(DecodeError::new("truncated payload"));
        }
        let slice = &self.buf[self.at..self.at + len];
        self.at += len;
        Ok(slice)
    }

    pub fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Result<bool, DecodeError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DecodeError::new("invalid boolean")),
        }
    }

    pub fn u16(&mut self) -> Result<u16, DecodeError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, DecodeError> {
        let bytes = self.take(8)?;
        Ok(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    pub fn bytes(&mut self) -> Result<&'a [u8], DecodeError> {
        let len = self.u32()? as usize;
        self.take(len)
    }

    pub fn string(&mut self) -> Result<String, DecodeError> {
        let bytes = self.bytes()?;
        String::from_utf8(bytes.to_vec()).map_err(|_| DecodeError::new("invalid UTF-8"))
    }

    pub fn fixed<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let bytes = self.take(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(bytes);
        Ok(out)
    }

    pub fn etag(&mut self) -> Result<Etag, DecodeError> {
        Ok(Etag(self.fixed::<32>()?))
    }

    pub fn opt_etag(&mut self) -> Result<Option<Etag>, DecodeError> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.etag()?)),
            _ => Err(DecodeError::new("invalid optional etag flag")),
        }
    }

    /// The rest of the payload.
    pub fn rest(&mut self) -> &'a [u8] {
        let slice = &self.buf[self.at..];
        self.at = self.buf.len();
        slice
    }

    pub fn finish(self) -> Result<(), DecodeError> {
        if self.at == self.buf.len() {
            Ok(())
        } else {
            Err(DecodeError::new("trailing payload bytes"))
        }
    }
}

/// The daemon's greeting on every accepted connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub major: u16,
    pub minor: u16,
    pub capabilities: u64,
    pub platform: String,
    pub uid: u32,
    pub pid: u32,
    pub binary_hash: String,
}

impl Hello {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u16(self.major);
        out.u16(self.minor);
        out.u64(self.capabilities);
        out.str(&self.platform);
        out.u32(self.uid);
        out.u32(self.pid);
        out.str(&self.binary_hash);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let hello = Self {
            major: input.u16()?,
            minor: input.u16()?,
            capabilities: input.u64()?,
            platform: input.string()?,
            uid: input.u32()?,
            pid: input.u32()?,
            binary_hash: input.string()?,
        };
        input.finish()?;
        Ok(hello)
    }
}

/// What an entry is, as `stat`/`list_dir` report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EntryKind {
    File = 0,
    Dir = 1,
    Symlink = 2,
    Other = 3,
}

impl EntryKind {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::File,
            1 => Self::Dir,
            2 => Self::Symlink,
            3 => Self::Other,
            _ => return None,
        })
    }
}

/// One entry from `STAT`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub kind: EntryKind,
    pub size: u64,
    pub mtime_ns: u64,
    pub ctime_ns: u64,
    pub inode: u64,
    pub etag: Etag,
    pub symlink_target: Option<String>,
}

impl Stat {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u8(self.kind.as_u8());
        out.u64(self.size);
        out.u64(self.mtime_ns);
        out.u64(self.ctime_ns);
        out.u64(self.inode);
        out.etag(self.etag);
        match &self.symlink_target {
            Some(target) => {
                out.u8(1).str(target);
            }
            None => {
                out.u8(0);
            }
        }
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let kind = EntryKind::from_u8(input.u8()?)
            .ok_or_else(|| DecodeError::new("unknown entry kind"))?;
        let stat = Self {
            kind,
            size: input.u64()?,
            mtime_ns: input.u64()?,
            ctime_ns: input.u64()?,
            inode: input.u64()?,
            etag: input.etag()?,
            symlink_target: match input.u8()? {
                0 => None,
                1 => Some(input.string()?),
                _ => return Err(DecodeError::new("invalid symlink flag")),
            },
        };
        input.finish()?;
        Ok(stat)
    }
}

/// A `STAT` request: a path and whether to follow a symlink at the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatRequest {
    pub path: String,
    pub follow: bool,
}

impl StatRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.str(&self.path);
        out.bool(self.follow);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            path: input.string()?,
            follow: input.bool()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// One entry of a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub kind: EntryKind,
    /// Whether the entry is a directory (symlinks to directories follow, as the local
    /// tree does).
    pub is_dir: bool,
}

/// A directory listing and its resolved absolute path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirListing {
    pub path: String,
    pub entries: Vec<DirEntry>,
}

impl DirListing {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.str(&self.path);
        out.u32(self.entries.len() as u32);
        for entry in &self.entries {
            out.str(&entry.name);
            out.u8(entry.kind.as_u8());
            out.bool(entry.is_dir);
        }
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let path = input.string()?;
        let count = input.u32()? as usize;
        // Every record carries at least 6 bytes (length + kind + is_dir); refuse a count
        // that cannot fit before reserving.
        if count > input.remaining() / 6 {
            return Err(DecodeError::new("directory listing is malformed"));
        }
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let name = input.string()?;
            let kind = EntryKind::from_u8(input.u8()?)
                .ok_or_else(|| DecodeError::new("unknown entry kind"))?;
            let is_dir = input.bool()?;
            entries.push(DirEntry { name, kind, is_dir });
        }
        input.finish()?;
        Ok(Self { path, entries })
    }
}

/// A `TREE_SCAN` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeScanRequest {
    pub root: String,
    pub expanded: Vec<String>,
    pub include_hidden: bool,
    pub include_ignored: bool,
    pub filter: String,
}

impl TreeScanRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.str(&self.root);
        out.u32(self.expanded.len() as u32);
        for path in &self.expanded {
            out.str(path);
        }
        out.bool(self.include_hidden);
        out.bool(self.include_ignored);
        out.str(&self.filter);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let root = input.string()?;
        let count = input.u32()? as usize;
        if count > input.remaining() / 4 {
            return Err(DecodeError::new("expanded list is malformed"));
        }
        let mut expanded = Vec::with_capacity(count);
        for _ in 0..count {
            expanded.push(input.string()?);
        }
        let request = Self {
            root,
            expanded,
            include_hidden: input.bool()?,
            include_ignored: input.bool()?,
            filter: input.string()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// Encode the rows of a tree scan.
pub fn encode_tree_rows(rows: &[TreeRow]) -> Vec<u8> {
    let mut out = Encoder::new();
    out.u32(rows.len() as u32);
    for row in rows {
        out.str(&row.path.to_string_lossy());
        out.str(&row.name);
        out.u32(row.depth as u32);
        let mut flags = 0u8;
        if row.is_dir {
            flags |= 1 << 0;
        }
        if row.is_binary {
            flags |= 1 << 1;
        }
        if row.expanded {
            flags |= 1 << 2;
        }
        if row.is_ignored {
            flags |= 1 << 3;
        }
        out.u8(flags);
        out.u8(row.change.map_or(0, |change| change.code()));
    }
    out.finish()
}

/// Decode the rows of a tree scan.
pub fn decode_tree_rows(payload: &[u8]) -> Result<Vec<TreeRow>, DecodeError> {
    let mut input = Decoder::new(payload);
    let count = input.u32()? as usize;
    if count > input.remaining() / 10 {
        return Err(DecodeError::new("tree rows are malformed"));
    }
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let path = input.string()?;
        let name = input.string()?;
        let depth = input.u32()? as usize;
        let flags = input.u8()?;
        let change_code = input.u8()?;
        let change = if change_code == 0 {
            None
        } else {
            Some(
                FileChange::from_code(change_code)
                    .ok_or_else(|| DecodeError::new("unknown file change code"))?,
            )
        };
        rows.push(TreeRow {
            path: path.into(),
            name,
            depth,
            is_dir: flags & (1 << 0) != 0,
            is_binary: flags & (1 << 1) != 0,
            expanded: flags & (1 << 2) != 0,
            is_ignored: flags & (1 << 3) != 0,
            change,
        });
    }
    input.finish()?;
    Ok(rows)
}

/// A `SEARCH` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchRequest {
    pub root: String,
    pub query: String,
    pub limit: u32,
}

impl SearchRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.str(&self.root);
        out.str(&self.query);
        out.u32(self.limit);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            root: input.string()?,
            query: input.string()?,
            limit: input.u32()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// A batch of search hits.
pub fn encode_search_hits(hits: &[SearchHit]) -> Vec<u8> {
    let mut out = Encoder::new();
    out.u32(hits.len() as u32);
    for hit in hits {
        out.str(&hit.path.to_string_lossy());
        out.u32(hit.line);
        out.u32(hit.column);
        out.str(&hit.text);
    }
    out.finish()
}

/// Decode a batch of search hits.
pub fn decode_search_hits(payload: &[u8]) -> Result<Vec<SearchHit>, DecodeError> {
    let mut input = Decoder::new(payload);
    let count = input.u32()? as usize;
    if count > input.remaining() / 16 {
        return Err(DecodeError::new("search hits are malformed"));
    }
    let mut hits = Vec::with_capacity(count);
    for _ in 0..count {
        hits.push(SearchHit {
            path: input.string()?.into(),
            line: input.u32()?,
            column: input.u32()?,
            text: input.string()?,
        });
    }
    input.finish()?;
    Ok(hits)
}

/// The terminal `SEARCH_DONE` payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchDone {
    pub truncated: bool,
    pub hits: u32,
}

impl SearchDone {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.bool(self.truncated);
        out.u32(self.hits);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let done = Self {
            truncated: input.bool()?,
            hits: input.u32()?,
        };
        input.finish()?;
        Ok(done)
    }
}

/// A `GIT_INFO` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitInfoRequest {
    pub root: String,
    /// Bypass the daemon's short cache (focus/refresh callers).
    pub refresh: bool,
}

impl GitInfoRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.str(&self.root);
        out.bool(self.refresh);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            root: input.string()?,
            refresh: input.bool()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// The `GIT_INFO_RESULT` payload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitInfoResult {
    pub branch: Option<String>,
    pub changes: Vec<(String, FileChange)>,
}

impl GitInfoResult {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        match &self.branch {
            Some(branch) => {
                out.u8(1).str(branch);
            }
            None => {
                out.u8(0);
            }
        }
        out.u32(self.changes.len() as u32);
        for (path, change) in &self.changes {
            out.str(path);
            out.u8(change.code());
        }
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let branch = match input.u8()? {
            0 => None,
            1 => Some(input.string()?),
            _ => return Err(DecodeError::new("invalid branch flag")),
        };
        let count = input.u32()? as usize;
        if count > input.remaining() / 5 {
            return Err(DecodeError::new("git changes are malformed"));
        }
        let mut changes = Vec::with_capacity(count);
        for _ in 0..count {
            let path = input.string()?;
            let change = FileChange::from_code(input.u8()?)
                .ok_or_else(|| DecodeError::new("unknown file change code"))?;
            changes.push((path, change));
        }
        input.finish()?;
        Ok(Self { branch, changes })
    }
}

/// An `OPEN` request: the geometry, cwd, origin token and environment for a new PTY.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRequest {
    pub rows: u16,
    pub cols: u16,
    pub cwd: String,
    pub origin_token: String,
    pub env: Vec<(String, String)>,
}

impl OpenRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u16(self.rows);
        out.u16(self.cols);
        out.str(&self.cwd);
        out.str(&self.origin_token);
        out.u32(self.env.len() as u32);
        for (key, value) in &self.env {
            out.str(key);
            out.str(value);
        }
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let rows = input.u16()?;
        let cols = input.u16()?;
        let cwd = input.string()?;
        let origin_token = input.string()?;
        let count = input.u32()? as usize;
        if count > input.remaining() / 8 {
            return Err(DecodeError::new("env list is malformed"));
        }
        let mut env = Vec::with_capacity(count);
        for _ in 0..count {
            env.push((input.string()?, input.string()?));
        }
        input.finish()?;
        Ok(Self {
            rows,
            cols,
            cwd,
            origin_token,
            env,
        })
    }
}

/// One session a reconnecting client wants replayed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachEntry {
    /// The client's local pane id for this connection.
    pub local_id: u32,
    /// The stable id `OPENED` returned for the session.
    pub stable_id: u64,
    /// The next output byte offset the client has not seen yet.
    pub last_seq: u64,
}

/// An `ATTACH` request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachRequest {
    pub sessions: Vec<AttachEntry>,
}

impl AttachRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u32(self.sessions.len() as u32);
        for entry in &self.sessions {
            out.u32(entry.local_id);
            out.u64(entry.stable_id);
            out.u64(entry.last_seq);
        }
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let count = input.u32()? as usize;
        if count > input.remaining() / 20 {
            return Err(DecodeError::new("attach list is malformed"));
        }
        let mut sessions = Vec::with_capacity(count);
        for _ in 0..count {
            sessions.push(AttachEntry {
                local_id: input.u32()?,
                stable_id: input.u64()?,
                last_seq: input.u64()?,
            });
        }
        input.finish()?;
        Ok(Self { sessions })
    }
}

/// How an `ATTACHED` reply relates to the client's last seen offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum AttachStatus {
    /// Replay (possibly empty) follows from `last_seq`.
    Replayed = 0,
    /// The ring buffer no longer holds `last_seq`; replay from the start of the ring.
    Gap = 1,
    /// The daemon does not know this session.
    Unknown = 2,
}

impl AttachStatus {
    pub fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Replayed,
            1 => Self::Gap,
            2 => Self::Unknown,
            _ => return None,
        })
    }
}

/// The `ATTACHED` reply for one attached session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attached {
    pub stable_id: u64,
    pub status: AttachStatus,
    /// The session's total output bytes so far (the next byte offset).
    pub next_seq: u64,
}

impl Attached {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u64(self.stable_id);
        out.u8(self.status as u8);
        out.u64(self.next_seq);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let attached = Self {
            stable_id: input.u64()?,
            status: AttachStatus::from_u8(input.u8()?)
                .ok_or_else(|| DecodeError::new("unknown attach status"))?,
            next_seq: input.u64()?,
        };
        input.finish()?;
        Ok(attached)
    }
}

/// Encode a `DATA` payload: the byte offset of the first byte, then the bytes.
pub fn encode_data(seq: u64, bytes: &[u8]) -> Vec<u8> {
    let mut out = Encoder::with_capacity(8 + bytes.len());
    out.u64(seq);
    out.raw(bytes);
    out.finish()
}

/// Decode a `DATA` payload.
pub fn decode_data(payload: &[u8]) -> Result<(u64, Vec<u8>), DecodeError> {
    let mut input = Decoder::new(payload);
    let seq = input.u64()?;
    Ok((seq, input.rest().to_vec()))
}

/// A `WRITE_BEGIN` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteBeginRequest {
    pub op_id: OpId,
    pub path: String,
    pub create_only: bool,
    pub preserve_mode: bool,
    pub base_etag: Option<Etag>,
}

impl WriteBeginRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.fixed(self.op_id);
        out.str(&self.path);
        out.bool(self.create_only);
        out.bool(self.preserve_mode);
        out.opt_etag(self.base_etag);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            op_id: input.fixed::<16>()?,
            path: input.string()?,
            create_only: input.bool()?,
            preserve_mode: input.bool()?,
            base_etag: input.opt_etag()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// Whether `WRITE_BEGIN` opened a fresh transfer or the op already committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum WriteReadyStatus {
    Ready = 0,
    AlreadyCommitted = 1,
}

impl WriteReadyStatus {
    pub fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::Ready,
            1 => Self::AlreadyCommitted,
            _ => return None,
        })
    }
}

/// The `WRITE_READY` reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteReady {
    pub status: WriteReadyStatus,
    pub transfer_id: u32,
    /// Present when `status` is `AlreadyCommitted`.
    pub etag: Option<Etag>,
}

impl WriteReady {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u8(self.status as u8);
        out.u32(self.transfer_id);
        out.opt_etag(self.etag);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let ready = Self {
            status: WriteReadyStatus::from_u8(input.u8()?)
                .ok_or_else(|| DecodeError::new("unknown write status"))?,
            transfer_id: input.u32()?,
            etag: input.opt_etag()?,
        };
        input.finish()?;
        Ok(ready)
    }
}

/// A `WRITE_CHUNK` request: transfer id, byte offset, chunk checksum and bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteChunkRequest {
    pub transfer_id: u32,
    pub offset: u64,
    pub checksum: [u8; 32],
    pub bytes: Vec<u8>,
}

impl WriteChunkRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::with_capacity(4 + 8 + 32 + self.bytes.len());
        out.u32(self.transfer_id);
        out.u64(self.offset);
        out.fixed(self.checksum);
        out.raw(&self.bytes);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let transfer_id = input.u32()?;
        let offset = input.u64()?;
        let checksum = input.fixed::<32>()?;
        let bytes = input.rest().to_vec();
        Ok(Self {
            transfer_id,
            offset,
            checksum,
            bytes,
        })
    }
}

/// A `WRITE_ACK` reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteAck {
    pub transfer_id: u32,
    /// The next expected byte offset.
    pub received: u64,
}

impl WriteAck {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.u32(self.transfer_id);
        out.u64(self.received);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let ack = Self {
            transfer_id: input.u32()?,
            received: input.u64()?,
        };
        input.finish()?;
        Ok(ack)
    }
}

/// A `WRITE_COMMIT` request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteCommitRequest {
    pub op_id: OpId,
    pub transfer_id: u32,
}

impl WriteCommitRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.fixed(self.op_id);
        out.u32(self.transfer_id);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            op_id: input.fixed::<16>()?,
            transfer_id: input.u32()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// A mutation request with an operation id and one path (`MKDIR`, `REMOVE`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpPathRequest {
    pub op_id: OpId,
    pub path: String,
}

impl OpPathRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.fixed(self.op_id);
        out.str(&self.path);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            op_id: input.fixed::<16>()?,
            path: input.string()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// A mutation request with an operation id and two paths (`RENAME`, `COPY`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpTwoPathsRequest {
    pub op_id: OpId,
    pub from: String,
    pub to: String,
}

impl OpTwoPathsRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.fixed(self.op_id);
        out.str(&self.from);
        out.str(&self.to);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            op_id: input.fixed::<16>()?,
            from: input.string()?,
            to: input.string()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// A `WATCH` request (the frame id is the watch id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchRequest {
    pub path: String,
    pub recursive: bool,
}

impl WatchRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.str(&self.path);
        out.bool(self.recursive);
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let request = Self {
            path: input.string()?,
            recursive: input.bool()?,
        };
        input.finish()?;
        Ok(request)
    }
}

/// An `FS_CHANGED` event payload.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FsChanged {
    pub overflow: bool,
    pub paths: Vec<String>,
}

impl FsChanged {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.bool(self.overflow);
        out.u32(self.paths.len() as u32);
        for path in &self.paths {
            out.str(path);
        }
        out.finish()
    }

    pub fn decode(payload: &[u8]) -> Result<Self, DecodeError> {
        let mut input = Decoder::new(payload);
        let overflow = input.bool()?;
        let count = input.u32()? as usize;
        if count > input.remaining() / 4 {
            return Err(DecodeError::new("changed paths are malformed"));
        }
        let mut paths = Vec::with_capacity(count);
        for _ in 0..count {
            paths.push(input.string()?);
        }
        input.finish()?;
        Ok(Self { overflow, paths })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_eof_is_clean() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&encode(OPEN, 7, b"abc"));
        bytes.extend_from_slice(&encode(DATA, 9, b""));
        let mut reader = bytes.as_slice();
        let first = read_frame(&mut reader).expect("frame").expect("frame");
        assert_eq!(
            (first.kind, first.id, first.payload.as_slice()),
            (OPEN, 7, &b"abc"[..])
        );
        let second = read_frame(&mut reader).expect("frame").expect("frame");
        assert_eq!((second.kind, second.id, second.payload.len()), (DATA, 9, 0));
        assert!(read_frame(&mut reader).expect("eof").is_none());
    }

    #[test]
    fn an_oversized_frame_is_rejected_before_allocating() {
        let mut header = vec![PING, 0, 0, 0, 1];
        header.extend_from_slice(&((MAX_FRAME + 1) as u32).to_be_bytes());
        let error = read_frame(&mut header.as_slice()).expect_err("oversized frame");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_truncated_payload_is_an_error_not_a_panic() {
        let mut bytes = encode(STAT_RESULT, 1, &[10, 0, 0, 0, 1]);
        bytes.pop();
        let mut reader = bytes.as_slice();
        let error = read_frame(&mut reader).expect_err("truncated frame");
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn hello_round_trips_major_capabilities_and_identity() {
        let hello = Hello {
            major: PROTOCOL_MAJOR,
            minor: PROTOCOL_MINOR,
            capabilities: caps::ALL,
            platform: "linux/x86_64".into(),
            uid: 1000,
            pid: 4242,
            binary_hash: "abc123".into(),
        };
        assert_eq!(Hello::decode(&hello.encode()).expect("decode"), hello);
    }

    #[test]
    fn stat_and_listing_round_trip() {
        let stat = Stat {
            kind: EntryKind::File,
            size: 12,
            mtime_ns: 1,
            ctime_ns: 2,
            inode: 3,
            etag: Etag([7; 32]),
            symlink_target: Some("target".into()),
        };
        assert_eq!(Stat::decode(&stat.encode()).expect("stat"), stat);
        let listing = DirListing {
            path: "/tmp".into(),
            entries: vec![
                DirEntry {
                    name: "sub".into(),
                    kind: EntryKind::Dir,
                    is_dir: true,
                },
                DirEntry {
                    name: "a.txt".into(),
                    kind: EntryKind::File,
                    is_dir: false,
                },
            ],
        };
        assert_eq!(
            DirListing::decode(&listing.encode()).expect("listing"),
            listing
        );
        let request = StatRequest {
            path: "/tmp/a".into(),
            follow: true,
        };
        assert_eq!(
            StatRequest::decode(&request.encode()).expect("req"),
            request
        );
    }

    #[test]
    fn a_bogus_listing_count_is_rejected_before_allocation() {
        let mut payload = Encoder::new();
        payload.str("/tmp");
        payload.u32(u32::MAX);
        let error = DirListing::decode(&payload.finish()).expect_err("bogus count");
        assert!(error.to_string().contains("malformed"));
    }

    #[test]
    fn tree_rows_round_trip_through_the_wire() {
        let rows = vec![
            TreeRow {
                path: "/root/src".into(),
                name: "src".into(),
                depth: 0,
                is_dir: true,
                is_binary: false,
                expanded: true,
                is_ignored: false,
                change: Some(FileChange::Modified),
            },
            TreeRow {
                path: "/root/src/blob.bin".into(),
                name: "blob.bin".into(),
                depth: 1,
                is_dir: false,
                is_binary: true,
                expanded: false,
                is_ignored: true,
                change: None,
            },
        ];
        assert_eq!(
            decode_tree_rows(&encode_tree_rows(&rows)).expect("rows"),
            rows
        );
        let request = TreeScanRequest {
            root: "/root".into(),
            expanded: vec!["/root/src".into()],
            include_hidden: true,
            include_ignored: false,
            filter: "lib".into(),
        };
        assert_eq!(
            TreeScanRequest::decode(&request.encode()).expect("request"),
            request
        );
    }

    #[test]
    fn search_request_hits_and_done_round_trip() {
        let request = SearchRequest {
            root: "/root".into(),
            query: "needle".into(),
            limit: 200,
        };
        assert_eq!(
            SearchRequest::decode(&request.encode()).expect("search"),
            request
        );
        let hits = vec![SearchHit {
            path: "/root/src/lib.rs".into(),
            line: 3,
            column: 4,
            text: "let needle = 1;".into(),
        }];
        assert_eq!(
            decode_search_hits(&encode_search_hits(&hits)).expect("hits"),
            hits
        );
        let done = SearchDone {
            truncated: true,
            hits: 3,
        };
        assert_eq!(SearchDone::decode(&done.encode()).expect("done"), done);
    }

    #[test]
    fn git_info_round_trips() {
        let result = GitInfoResult {
            branch: Some("main".into()),
            changes: vec![
                ("/root/a.rs".into(), FileChange::Modified),
                ("/root/new.rs".into(), FileChange::Untracked),
            ],
        };
        assert_eq!(
            GitInfoResult::decode(&result.encode()).expect("git"),
            result
        );
        let request = GitInfoRequest {
            root: "/root".into(),
            refresh: true,
        };
        assert_eq!(
            GitInfoRequest::decode(&request.encode()).expect("req"),
            request
        );
    }

    #[test]
    fn pty_open_attach_and_data_round_trip() {
        let open = OpenRequest {
            rows: 24,
            cols: 80,
            cwd: "/root".into(),
            origin_token: "term-1".into(),
            env: vec![("VOIDTERM".into(), "1".into())],
        };
        assert_eq!(OpenRequest::decode(&open.encode()).expect("open"), open);
        let attach = AttachRequest {
            sessions: vec![AttachEntry {
                local_id: 3,
                stable_id: 99,
                last_seq: 1024,
            }],
        };
        assert_eq!(
            AttachRequest::decode(&attach.encode()).expect("attach"),
            attach
        );
        let attached = Attached {
            stable_id: 99,
            status: AttachStatus::Gap,
            next_seq: 2048,
        };
        assert_eq!(
            Attached::decode(&attached.encode()).expect("attached"),
            attached
        );
        assert_eq!(
            decode_data(&encode_data(7, b"hello")).expect("data"),
            (7, b"hello".to_vec())
        );
    }

    #[test]
    fn chunked_write_messages_round_trip() {
        let bytes = b"chunk bytes".to_vec();
        let checksum = chunk_checksum(&bytes);
        let begin = WriteBeginRequest {
            op_id: [3; 16],
            path: "/root/file".into(),
            create_only: true,
            preserve_mode: true,
            base_etag: Some(Etag([9; 32])),
        };
        assert_eq!(
            WriteBeginRequest::decode(&begin.encode()).expect("begin"),
            begin
        );
        let chunk = WriteChunkRequest {
            transfer_id: 4,
            offset: 1024,
            checksum,
            bytes: bytes.clone(),
        };
        let encoded = chunk.encode();
        assert!(encoded.len() < MAX_CHUNK_SIZE);
        assert_eq!(WriteChunkRequest::decode(&encoded).expect("chunk"), chunk);
        assert!(encoded.len() >= 44 + bytes.len());
        let ready = WriteReady {
            status: WriteReadyStatus::AlreadyCommitted,
            transfer_id: 0,
            etag: Some(Etag([1; 32])),
        };
        assert_eq!(WriteReady::decode(&ready.encode()).expect("ready"), ready);
        let ack = WriteAck {
            transfer_id: 4,
            received: 2048,
        };
        assert_eq!(WriteAck::decode(&ack.encode()).expect("ack"), ack);
        let commit = WriteCommitRequest {
            op_id: [5; 16],
            transfer_id: 4,
        };
        assert_eq!(
            WriteCommitRequest::decode(&commit.encode()).expect("commit"),
            commit
        );
    }

    #[test]
    fn mutation_requests_and_errors_round_trip() {
        let one = OpPathRequest {
            op_id: [1; 16],
            path: "/root/dir".into(),
        };
        assert_eq!(OpPathRequest::decode(&one.encode()).expect("mkdir"), one);
        let two = OpTwoPathsRequest {
            op_id: [2; 16],
            from: "/root/a".into(),
            to: "/root/b".into(),
        };
        assert_eq!(
            OpTwoPathsRequest::decode(&two.encode()).expect("rename"),
            two
        );
        let error =
            ErrorInfo::new(ErrorCode::Conflict, "changed on the host").with_etag(Etag([4; 32]));
        assert_eq!(ErrorInfo::decode(&error.encode()).expect("error"), error);
        assert_eq!(
            decode_ok(&encode_ok(Some(Etag([8; 32])))).expect("ok"),
            Some(Etag([8; 32]))
        );
        assert_eq!(decode_ok(&encode_ok(None)).expect("ok"), None);
    }

    #[test]
    fn watch_messages_round_trip() {
        let watch = WatchRequest {
            path: "/root".into(),
            recursive: true,
        };
        assert_eq!(WatchRequest::decode(&watch.encode()).expect("watch"), watch);
        let changed = FsChanged {
            overflow: false,
            paths: vec!["/root/a".into(), "/root/b".into()],
        };
        assert_eq!(
            FsChanged::decode(&changed.encode()).expect("changed"),
            changed
        );
    }

    #[test]
    fn etags_print_and_parse_as_hex() {
        let etag = Etag([0xab; 32]);
        let hex = etag.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(Etag::from_hex(&hex), Some(etag));
        assert_eq!(Etag::from_hex("zz"), None);
    }
}
