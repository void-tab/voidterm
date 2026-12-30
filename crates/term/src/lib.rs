//! Local terminal sessions: a real PTY child wired to the safe VT facade.
//!
//! [`LocalSession`] owns one [`vt::Terminal`] and one [`Pty`]. A UI drives it once per
//! frame — [`LocalSession::pump`] moves output into the terminal and answers the
//! program's protocol queries, [`LocalSession::key`] and [`LocalSession::paste`] carry
//! input back, and [`LocalSession::resize`] keeps the grid and the kernel in sync.
//!
//! Sessions are `!Send`: a [`vt::Terminal`] belongs to the thread that created it
//! and is never moved across threads.

pub mod agent;
pub mod capture;
mod integration;
mod marker_gate;
pub mod pty;
mod pump;
pub mod session;
pub mod stream;
pub mod wake;

pub use capture::{Capture, CommandRange, Marker, MarkerKind};
pub use pty::{Pty, PtyError, PtyEvent};
pub use session::{LocalSession, PreparedSession, Session, SessionError, is_unsafe_env_key};
pub use stream::{StreamError, StreamSession};
pub use wake::{Wait, Wake};
