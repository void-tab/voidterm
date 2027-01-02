//! A file's stamp: its size and the time it was last touched.
//!
//! Shared with the remote agent daemon through `workspace-fs`; the tree and the editors
//! stamp files the same way.

pub(crate) use workspace_fs::{Stamp, stamp_of};
