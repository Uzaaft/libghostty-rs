//! Encoding focus gained/lost events into terminal escape sequences
//! (CSI I / CSI O) for focus reporting mode (mode 1004).
//!
//! # Basic Usage
//!
//! Use [`Event::encode`] to encode a focus event into a caller-provided
//! buffer. If the buffer is too small, the method returns
//! `Err(Error::OutOfSpace { required })` where `required` is the required size.
//!
//! # Example
//!
//! ```rust
//! use libghostty_vt::focus::Event;
//! let mut buf = [0u8; 8];
//! if let Ok(written) = Event::Gained.encode(&mut buf) {
//!     println!("Encoded {written} bytes: {:?}", &buf[..written]);
//! }
//! ```

use crate::{
    buf::{Buffer, write_buf},
    error::{Result, from_result_with_len},
    ffi,
};

/// Event type for focus reporting mode (mode 1004).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Terminal window gained focus.
    Gained,
    /// Terminal window lost focus.
    Lost,
}

impl Event {
    /// Encode a focus event into a terminal escape sequence.
    ///
    /// Encodes a focus gained (CSI I) or focus lost (CSI O)
    /// report into the provided [buffer](Buffer).
    ///
    /// If `buf` is too small, this function tries to grow the underlying buffer
    /// to make room for the encoded data when possible (e.g. when using a
    /// [`Vec<u8>`]). If the buffer cannot grow in size or an error occurred
    /// while growing the buffer, this method returns
    /// [`crate::Error::OutOfSpace`] containing the minimum size of the buffer.
    /// The buffer may then hold part of the sequence, which you should discard.
    ///
    /// To get the size without encoding anything, pass [`crate::buf::Counter`]
    /// as the buffer.
    pub fn encode<B>(self, buf: B) -> Result<B::Output>
    where
        B: Buffer<u8>,
    {
        // SAFETY: `ghostty_focus_encode` writes at most `len` bytes into `ptr`
        // without reading from it, and initializes the returned number of
        // bytes on `Ok`.
        unsafe {
            write_buf(buf, |ptr, len| {
                crate::sys::GATE.freeze();

                let mut written: usize = 0;
                let result =
                    ffi::ghostty_focus_encode(self.into(), ptr.cast(), len, &raw mut written);
                from_result_with_len(result, written)
            })
        }
    }
}

impl From<Event> for ffi::FocusEvent::Type {
    fn from(value: Event) -> Self {
        match value {
            Event::Gained => ffi::FocusEvent::GAINED,
            Event::Lost => ffi::FocusEvent::LOST,
        }
    }
}
