//! Errors returned by the facade.

use vtsys::GhosttyResult;

/// Result of a facade call.
pub type Result<T, E = VtError> = std::result::Result<T, E>;

/// A libghostty-vt result code, or a precondition the facade checked itself.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VtError {
    #[error("libghostty-vt: out of memory")]
    OutOfMemory,
    #[error("libghostty-vt: invalid value")]
    InvalidValue,
    #[error("libghostty-vt: out of space in the provided buffer")]
    OutOfSpace,
    #[error("libghostty-vt: no value for the request")]
    NoValue,
    #[error("libghostty-vt: I/O error")]
    Io,
    #[error("libghostty-vt: encoded input exceeded a configured limit")]
    LimitExceeded,
    #[error("libghostty-vt: rejected by a safety check")]
    Rejected,
    /// The library cannot do what was asked — an optional feature is missing, or the key or
    /// enum value is newer than the library — or it returned a code this facade does not know.
    #[error("libghostty-vt: unsupported (code {0})")]
    Unsupported(i32),
    /// The facade rejected an argument before it reached the library.
    #[error("invalid argument: {0}")]
    InvalidArgument(&'static str),
    #[error("libghostty-vt returned text that is not valid UTF-8")]
    InvalidUtf8,
}

/// Turn a `GhosttyResult` into `Ok(())` or the matching error.
///
/// A code this facade does not know is reported as [`VtError::Unsupported`], never as a
/// panic: the library may be newer than the headers it was compiled against.
pub(crate) fn check(code: GhosttyResult) -> Result<()> {
    use vtsys::{
        GhosttyResult_GHOSTTY_INVALID_VALUE as INVALID_VALUE,
        GhosttyResult_GHOSTTY_IO_ERROR as IO_ERROR,
        GhosttyResult_GHOSTTY_LIMIT_EXCEEDED as LIMIT_EXCEEDED,
        GhosttyResult_GHOSTTY_NO_VALUE as NO_VALUE,
        GhosttyResult_GHOSTTY_OUT_OF_MEMORY as OUT_OF_MEMORY,
        GhosttyResult_GHOSTTY_OUT_OF_SPACE as OUT_OF_SPACE,
        GhosttyResult_GHOSTTY_REJECTED as REJECTED, GhosttyResult_GHOSTTY_SUCCESS as SUCCESS,
    };

    match code {
        SUCCESS => Ok(()),
        OUT_OF_MEMORY => Err(VtError::OutOfMemory),
        INVALID_VALUE => Err(VtError::InvalidValue),
        OUT_OF_SPACE => Err(VtError::OutOfSpace),
        NO_VALUE => Err(VtError::NoValue),
        IO_ERROR => Err(VtError::Io),
        LIMIT_EXCEEDED => Err(VtError::LimitExceeded),
        REJECTED => Err(VtError::Rejected),
        other => Err(VtError::Unsupported(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_codes_map_to_their_variant() {
        assert!(check(vtsys::GhosttyResult_GHOSTTY_SUCCESS).is_ok());
        assert!(matches!(
            check(vtsys::GhosttyResult_GHOSTTY_OUT_OF_MEMORY),
            Err(VtError::OutOfMemory)
        ));
        assert!(matches!(
            check(vtsys::GhosttyResult_GHOSTTY_REJECTED),
            Err(VtError::Rejected)
        ));
        assert!(matches!(
            check(vtsys::GhosttyResult_GHOSTTY_UNSUPPORTED),
            Err(VtError::Unsupported(-8))
        ));
    }

    #[test]
    fn unknown_codes_are_unsupported() {
        // Newer library, or a code the headers never defined.
        assert!(matches!(check(-42), Err(VtError::Unsupported(-42))));
        assert!(matches!(
            check(vtsys::GhosttyResult_GHOSTTY_RESULT_MAX_VALUE),
            Err(VtError::Unsupported(_))
        ));
    }
}
