//! Error handling.
use std::mem::MaybeUninit;

use crate::ffi;

/// Convenient alias for fallible return values from libghostty-vt.
pub type Result<T> = std::result::Result<T, Error>;

/// Possible errors libghostty-vt may return.
///
/// Upstream keeps adding result codes, so this is non-exhaustive.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Error {
    /// Out of memory.
    OutOfMemory,
    /// Invalid value was specified or returned.
    InvalidValue,
    /// Ran out of space when writing to a buffer.
    OutOfSpace {
        /// Required minimum size of the buffer.
        required: usize,
    },
    /// Operation failed while reading from or writing to external I/O.
    IoError,
    /// Operation failed because encoded input exceeded a configured limit.
    LimitExceeded,
    /// Operation was rejected by a safety check (e.g. pasted text that could
    /// inject commands). Nothing was done. Confirm with the user and retry
    /// with the operation's allow flag set.
    Rejected,
    /// The library does not support the requested feature, option, or data key.
    Unsupported,
}

// Used in `crate::value` as a hypergeneric way to handle both infallible
// and fallible conversions for AutoGetters and AutoSetters.
// Is this cursed? Yes.
impl From<std::convert::Infallible> for Error {
    fn from(nope: std::convert::Infallible) -> Self {
        // Not just `nope`: that only compiles since Rust 1.100, where
        // `Infallible` became an alias of `!` and so coerces to any type.
        match nope {}
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutOfMemory => write!(f, "out of memory"),
            Self::InvalidValue => write!(f, "invalid value"),
            Self::OutOfSpace { required } => {
                write!(f, "out of space, {required} bytes required")
            }
            Self::IoError => write!(f, "external IO error"),
            Self::LimitExceeded => write!(f, "encoded input exceeded configured limit"),
            Self::Rejected => write!(f, "operation rejected"),
            Self::Unsupported => write!(f, "unsupported feature or option"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn from_result(code: ffi::Result::Type) -> Result<()> {
    match code {
        ffi::Result::SUCCESS => Ok(()),
        ffi::Result::OUT_OF_MEMORY => Err(Error::OutOfMemory),
        ffi::Result::OUT_OF_SPACE => Err(Error::OutOfSpace { required: 0 }),
        // NO_VALUE should never be possible here.
        ffi::Result::NO_VALUE | ffi::Result::INVALID_VALUE => Err(Error::InvalidValue),
        ffi::Result::IO_ERROR => Err(Error::IoError),
        ffi::Result::REJECTED => Err(Error::Rejected),
        ffi::Result::LIMIT_EXCEEDED => Err(Error::LimitExceeded),
        _ => Err(Error::Unsupported),
    }
}

pub(crate) fn from_optional_result_uninit<T>(
    code: ffi::Result::Type,
    v: MaybeUninit<T>,
) -> Result<Option<T>> {
    match code {
        // SAFETY: Value should be initialized after successful call.
        ffi::Result::SUCCESS => Ok(Some(unsafe { v.assume_init() })),
        ffi::Result::OUT_OF_MEMORY => Err(Error::OutOfMemory),
        ffi::Result::OUT_OF_SPACE => Err(Error::OutOfSpace { required: 0 }),
        ffi::Result::NO_VALUE => Ok(None),
        ffi::Result::INVALID_VALUE => Err(Error::InvalidValue),
        ffi::Result::IO_ERROR => Err(Error::IoError),
        ffi::Result::REJECTED => Err(Error::Rejected),
        ffi::Result::LIMIT_EXCEEDED => Err(Error::LimitExceeded),
        _ => Err(Error::Unsupported),
    }
}

pub(crate) fn from_optional_result<T>(code: ffi::Result::Type, v: T) -> Result<Option<T>> {
    match code {
        // SAFETY: Value should be initialized after successful call.
        ffi::Result::SUCCESS => Ok(Some(v)),
        ffi::Result::OUT_OF_MEMORY => Err(Error::OutOfMemory),
        ffi::Result::OUT_OF_SPACE => Err(Error::OutOfSpace { required: 0 }),
        ffi::Result::NO_VALUE => Ok(None),
        ffi::Result::INVALID_VALUE => Err(Error::InvalidValue),
        ffi::Result::IO_ERROR => Err(Error::IoError),
        ffi::Result::REJECTED => Err(Error::Rejected),
        ffi::Result::LIMIT_EXCEEDED => Err(Error::LimitExceeded),
        _ => Err(Error::Unsupported),
    }
}

pub(crate) fn from_result_with_len(code: ffi::Result::Type, len: usize) -> Result<usize> {
    match code {
        ffi::Result::SUCCESS => Ok(len),
        ffi::Result::OUT_OF_MEMORY => Err(Error::OutOfMemory),
        ffi::Result::OUT_OF_SPACE => Err(Error::OutOfSpace { required: len }),
        ffi::Result::IO_ERROR => Err(Error::IoError),
        ffi::Result::REJECTED => Err(Error::Rejected),
        ffi::Result::LIMIT_EXCEEDED => Err(Error::LimitExceeded),
        _ => Err(Error::Unsupported),
    }
}

pub(crate) fn from_optional_result_with_len(
    code: ffi::Result::Type,
    len: usize,
) -> Result<Option<usize>> {
    match code {
        ffi::Result::SUCCESS => Ok(Some(len)),
        ffi::Result::OUT_OF_MEMORY => Err(Error::OutOfMemory),
        ffi::Result::OUT_OF_SPACE => Err(Error::OutOfSpace { required: len }),
        ffi::Result::NO_VALUE => Ok(None),
        ffi::Result::INVALID_VALUE => Err(Error::InvalidValue),
        ffi::Result::IO_ERROR => Err(Error::IoError),
        ffi::Result::REJECTED => Err(Error::Rejected),
        ffi::Result::LIMIT_EXCEEDED => Err(Error::LimitExceeded),
        _ => Err(Error::Unsupported),
    }
}
