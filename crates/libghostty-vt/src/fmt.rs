//! Turn terminal content into plain text, VT sequences, or HTML.
//!
//! A formatter is a view of a terminal that you can turn into plain text,
//! VT sequences, or HTML, as many times as you like.
//!
//! Use one to get text out of a terminal, such as copying a selection or
//! saving what's on the screen. You need a terminal first, and it must
//! outlive the formatter. Each format call reflects the terminal at the
//! time of that call.
//!
//! See the [Selection guide] for copying a selection.
//!
#![doc = crate::guide_ref!("Selection guide", "selection")]
//!
//! # Example
//!
//! ```rust
//! use libghostty_vt::fmt::{Formatter, Format};
//! # use libghostty_vt::{Terminal, error::Error};
//!
//! # fn main() -> Result<(), Error> {
//! // Create a formatter for the terminal and ask for plain text with
//! // trailing whitespace trimmed. A new formatter already does both, but
//! // setting them shows how options work and makes the output we want
//! // explicit.
//! # let terminal = Terminal::new(80, 24)?;
//! let mut formatter = Formatter::new(&terminal)?;
//! formatter.set_format(Format::Plain)?.set_trim(true)?;
//! # Ok(()) }
//! ```
use std::marker::PhantomData;

use crate::{
    alloc::{Allocator, Bytes, Object},
    buf::{Buffer, write_buf},
    error::{Error, Result, from_optional_result_uninit, from_result, from_result_with_len},
    ffi::{self, FormatterOption as Opt},
    selection::Selection,
    terminal::TerminalView,
    value,
};

/// Formatter that formats terminal content.
#[derive(Debug)]
pub struct Formatter<'t, 'alloc> {
    inner: Object<'alloc, ffi::FormatterImpl>,
    terminal: ffi::Terminal,
    _phan: PhantomData<&'t ffi::Terminal>,
}

bitflags::bitflags! {
    /// Terminal state to add to VT output. Plain text and HTML ignore these bits.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Extras: ffi::FormatterExtras {
        /// Restore the color palette with OSC 4.
        const PALETTE = ffi::FORMATTER_EXTRA_PALETTE;
        /// Restore terminal modes that differ from their defaults.
        const MODES = ffi::FORMATTER_EXTRA_MODES;
        /// Restore the scrolling region with DECSTBM and DECSLRM.
        const SCROLLING_REGION = ffi::FORMATTER_EXTRA_SCROLLING_REGION;
        /// Restore tab stops by clearing them all and setting each one again.
        const TABSTOPS = ffi::FORMATTER_EXTRA_TABSTOPS;
        /// Restore the working directory with OSC 7.
        const PWD = ffi::FORMATTER_EXTRA_PWD;
        /// Restore keyboard modes such as modifyOtherKeys.
        const KEYBOARD = ffi::FORMATTER_EXTRA_KEYBOARD;
        /// Restore the cursor position with CUP.
        const CURSOR = ffi::FORMATTER_EXTRA_CURSOR;
        /// Restore the style the cursor writes new text with, using SGR.
        const STYLE = ffi::FORMATTER_EXTRA_STYLE;
        /// Restore the hyperlink the cursor writes new text with, using OSC 8.
        const HYPERLINK = ffi::FORMATTER_EXTRA_HYPERLINK;
        /// Restore character protection with DECSCA.
        const PROTECTION = ffi::FORMATTER_EXTRA_PROTECTION;
        /// Restore the Kitty keyboard protocol flags.
        const KITTY_KEYBOARD = ffi::FORMATTER_EXTRA_KITTY_KEYBOARD;
        /// Restore the character sets, such as the line drawing set.
        const CHARSETS = ffi::FORMATTER_EXTRA_CHARSETS;
        /// No extras. VT output has only the text and its styles.
        const NONE = ffi::FORMATTER_EXTRAS_NONE;
        /// Every extra.
        const ALL = ffi::FORMATTER_EXTRAS_ALL;
        /// The palette, cursor style and cursor hyperlink.
        const DEFAULT = ffi::FORMATTER_EXTRAS_DEFAULT;
    }
}

impl Default for Extras {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl<'t, 'alloc> Formatter<'t, 'alloc> {
    /// Create a formatter for a terminal's active screen.
    ///
    /// A new formatter emits plain text with trailing whitespace trimmed,
    /// without unwrapping, and with [`Extras::DEFAULT`].
    pub fn new(terminal: &'t TerminalView<'_>) -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null(), terminal) }
    }

    /// Create a formatter for a terminal's active screen.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(
        alloc: &'alloc Allocator<'ctx>,
        terminal: &'t TerminalView<'_>,
    ) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw(), terminal) }
    }

    /// # Safety
    ///
    /// `alloc` must be NULL or point to an allocator valid for `'alloc`.
    unsafe fn new_inner(
        alloc: *const ffi::Allocator,
        terminal: &'t TerminalView<'_>,
    ) -> Result<Self> {
        crate::sys::GATE.freeze();

        let mut raw: ffi::Formatter = std::ptr::null_mut();
        let result =
            unsafe { ffi::ghostty_formatter_terminal_new(alloc, &raw mut raw, terminal.as_raw()) };
        from_result(result)?;

        Ok(Self {
            inner: Object::new(raw)?,
            terminal: terminal.as_raw(),
            _phan: PhantomData,
        })
    }

    /// Format only the content inside a selection.
    ///
    /// The formatter keeps its own copy of the selection. The selection must
    /// be a valid snapshot for this formatter's terminal. Pass `None` to clear
    /// it and format the whole screen again.
    ///
    /// For clipboard text, use plain output with unwrap and trim both true.
    pub fn set_selection(&mut self, value: Option<Selection<'t>>) -> Result<&mut Self> {
        if let Some(sel) = value.as_ref() {
            // Block any attempts at setting a selection from the wrong terminal.
            if sel.terminal != self.terminal {
                return Err(Error::InvalidValue);
            }
        }

        crate::sys::GATE.freeze();
        let raw = value
            .as_ref()
            .map_or(std::ptr::null(), |v| std::ptr::from_ref(&v.inner).cast());
        from_result(unsafe {
            ffi::ghostty_formatter_set(self.inner.as_raw(), Opt::SELECTION, raw)
        })?;
        Ok(self)
    }

    /// Run the formatter and stream output to a writer.
    ///
    /// Each call formats the current terminal state and invokes the writer
    /// synchronously as output becomes available. The writer may be called
    /// more than once.
    ///
    /// If an error occurs, the writer may already contain a partial formatted
    /// output. The operation cannot be resumed from that partial output. This
    /// function does not flush or make the writer's destination durable.
    ///
    /// The writer runs inside a call into libghostty, so a panic in it aborts
    /// the process.
    ///
    /// # Safety
    ///
    /// The writer must not call formatter or terminal APIs using this
    /// formatter or its terminal. The borrow checker can't rule that out,
    /// since the formatter only borrows its terminal immutably, and some
    /// terminal methods that take `&self` still change libghostty state (e.g.
    /// [`TerminalView::track_grid_ref`](crate::TerminalView::track_grid_ref)).
    ///
    /// # Errors
    ///
    /// Returns [`Error::IoError`] if the writer rejects output, and
    /// [`Error::LimitExceeded`] if output accounting overflows.
    pub unsafe fn format_write<W: std::io::Write>(&mut self, writer: &mut W) -> Result<()> {
        crate::sys::GATE.freeze();

        let writer = crate::io::to_writer(writer);
        // SAFETY: The writer outlives this synchronous call, and the caller
        // promises it doesn't reach this formatter or its terminal.
        from_result(unsafe { ffi::ghostty_formatter_format(self.inner.as_raw(), writer) })
    }

    /// Run the formatter and return an allocated buffer with the output.
    ///
    /// Each call formats the current terminal state. The buffer is allocated
    /// using the provided allocator (or the default allocator if `None`).
    /// Empty output returns an empty buffer.
    pub fn format_alloc<'a, 'ctx: 'a>(
        &mut self,
        alloc: Option<&'a Allocator<'ctx>>,
    ) -> Result<Bytes<'a>> {
        crate::sys::GATE.freeze();

        let alloc = if let Some(alloc) = alloc {
            alloc.to_raw()
        } else {
            std::ptr::null()
        };

        let mut bytes = std::ptr::null_mut();
        let mut len = 0usize;
        let result = unsafe {
            ffi::ghostty_formatter_format_alloc(
                self.inner.as_raw(),
                alloc,
                std::ptr::from_mut(&mut bytes),
                std::ptr::from_mut(&mut len),
            )
        };
        from_result(result)?;

        // SAFETY: On success, libghostty hands over `len` bytes allocated
        // with `alloc`, or NULL for empty output.
        Ok(unsafe { Bytes::from_raw_parts(bytes, len, alloc) })
    }

    /// Run the formatter and produce output into the caller-provided [buffer](Buffer).
    ///
    /// Each call formats the current terminal state. If `buf` is too small, this
    /// function tries to grow the underlying buffer to make room for the
    /// formatted output when possible (e.g. when using a [`Vec<u8>`]). If the
    /// buffer cannot grow in size or an error occurred while growing the buffer,
    /// returns `Err(Error::OutOfSpace { required })` where `required` is the
    /// required size. The caller can then retry with a larger buffer.
    ///
    /// To get the size without formatting into a buffer, pass
    /// [`crate::buf::Counter`] as the buffer (or call [`Formatter::format_len`]).
    /// Empty output returns `Ok` with zero bytes written.
    pub fn format_buf<B>(&mut self, buf: B) -> Result<B::Output>
    where
        B: Buffer<u8>,
    {
        // SAFETY: `ghostty_formatter_format_buf` writes at most `len` bytes into
        // `ptr` without reading from it, accepts NULL/0 as a size query, and
        // initializes `written` bytes on `Ok`.
        unsafe {
            write_buf(buf, |ptr, len| {
                crate::sys::GATE.freeze();

                let mut written = 0usize;
                let result = ffi::ghostty_formatter_format_buf(
                    self.inner.as_raw(),
                    ptr.cast(),
                    len,
                    std::ptr::from_mut(&mut written),
                );
                // On OUT_OF_SPACE upstream stores the required size in `written`,
                // which the docs above promise callers; plain `from_result` would
                // drop it.
                from_result_with_len(result, written)
            })
        }
    }

    /// Query the required buffer size for the formatted output.
    ///
    /// The result can be used to create a sufficiently large buffer
    /// for [`Formatter::format_buf`].
    pub fn format_len(&mut self) -> Result<usize> {
        crate::sys::GATE.freeze();

        let mut len = 0usize;
        let result = unsafe {
            ffi::ghostty_formatter_format_buf(
                self.inner.as_raw(),
                std::ptr::null_mut(),
                0,
                std::ptr::from_mut(&mut len),
            )
        };
        // Empty output succeeds with zero bytes; nonempty output needs space.
        match from_result(result) {
            Ok(()) | Err(Error::OutOfSpace { .. }) => Ok(len),
            Err(e) => Err(e),
        }
    }
}

impl Drop for Formatter<'_, '_> {
    fn drop(&mut self) {
        crate::sys::GATE.freeze();
        unsafe { ffi::ghostty_formatter_free(self.inner.as_raw()) }
    }
}

impl value::sealed::Sealed for Formatter<'_, '_> {}
impl value::Source for Formatter<'_, '_> {
    fn get_optional<G>(&self, seed: G::Seed) -> Result<Option<G::Value<'_>>>
    where
        G: value::Getter<Self>,
    {
        crate::sys::GATE.freeze();
        let mut value = G::init_cval(seed);
        let result = unsafe {
            ffi::ghostty_formatter_get(self.inner.as_raw(), G::TAG, value.as_mut_ptr().cast())
        };
        match from_optional_result_uninit(result, value) {
            Ok(Some(v)) => G::from_cval(self, v),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

impl value::Target for Formatter<'_, '_> {
    unsafe fn set_ptr<S>(&mut self, v: *const S::CVal, _: value::sealed::Private) -> Result<()>
    where
        S: value::Setter<Self>,
    {
        crate::sys::GATE.freeze();
        from_result(unsafe { ffi::ghostty_formatter_set(self.inner.as_raw(), S::TAG, v.cast()) })
    }
}

/// Accessor keys for [`Formatter`].
pub mod keys {
    use crate::{error::Error, ffi, value};

    value::keys! {
        impl<'t, 'alloc> super::Formatter<'t, 'alloc> {
            tags get = FormatterOption, set = FormatterOption;

            Format: super::Format = ffi::FormatterFormat::Type {
                get {
                    /// The output format: plain text, VT sequences, or HTML.
                    EMIT as format |v| v.try_into().map_err(|_| Error::Unsupported).map(Some)
                }
                set {
                    /// Set the output format. Defaults to plain text.
                    EMIT as set_format |v| Ok(v.into())
                }
            }
            Unwrap: bool {
                get {
                    /// Whether to join lines that wrapped because they were too long for the screen.
                    UNWRAP as unwrap
                }
                set {
                    /// Join lines that wrapped because they were too long for the screen.
                    /// Defaults to false.
                    UNWRAP as set_unwrap
                }
            }
            Trim: bool {
                get {
                    /// Whether to remove spaces from the end of each line that has other text.
                    TRIM as trim
                }
                set {
                    /// Remove spaces from the end of each line that has other text.
                    ///
                    /// Blank lines at the end of the output are always removed. The one
                    /// exception is VT output with trimming turned off, which keeps them so
                    /// the output fills the same rows as the screen. Defaults to true.
                    TRIM as set_trim
                }
            }
            Selection: crate::selection::Selection<'t> = ffi::Selection {
                get {
                    /// The selection restricting output, or `None` for the whole screen.
                    /// The returned snapshot is valid until the next mutating terminal call.
                    SELECTION as selection (optional) |v, src| Ok(Some(unsafe {
                        // SAFETY: set_selection requires snapshots from the borrowed terminal.
                        crate::selection::Selection::from_raw(src.terminal, v)
                    }))
                }
            }
            Extras: super::Extras = ffi::FormatterExtras {
                get {
                    /// Terminal state to add to VT output.
                    EXTRAS as extras |v| Ok(Some(super::Extras::from_bits_retain(v)))
                }
                set {
                    /// Set terminal state to add to VT output. Plain text and HTML ignore it.
                    EXTRAS as set_extras |v| Ok(v.bits())
                }
            }
        }
    }
}

/// Output format.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, int_enum::IntEnum)]
pub enum Format {
    /// Plain text (no escape sequences).
    Plain = ffi::FormatterFormat::PLAIN,
    /// VT sequences preserving colors, styles, URLs, etc.
    Vt = ffi::FormatterFormat::VT,
    /// HTML with inline styles.
    Html = ffi::FormatterFormat::HTML,
}

#[cfg(all(test, not(miri)))]
mod tests {
    use super::*;
    use crate::Terminal;

    /// A writer that accepts at most one byte per write, counting calls.
    struct ByteAtATime {
        bytes: Vec<u8>,
        writes: usize,
    }

    impl std::io::Write for ByteAtATime {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.writes += 1;
            self.bytes.extend_from_slice(&buf[..1]);
            Ok(1)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A writer that rejects everything.
    struct Reject;

    impl std::io::Write for Reject {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("rejected"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn format_write<W: std::io::Write>(
        formatter: &mut Formatter<'_, '_>,
        writer: &mut W,
    ) -> Result<()> {
        // SAFETY: None of the test writers touch the terminal.
        unsafe { formatter.format_write(writer) }
    }

    fn format_buf(formatter: &mut Formatter<'_, '_>) -> Vec<u8> {
        let mut buf = vec![0; formatter.format_len().unwrap()];
        let len = formatter.format_buf(&mut buf).unwrap();
        buf.truncate(len);
        buf
    }

    #[test]
    fn options_round_trip_and_invalid_extras_leave_state_unchanged() {
        let terminal = Terminal::new(10, 3).unwrap();
        let mut formatter = Formatter::new(&terminal).unwrap();
        assert_eq!(formatter.format().unwrap(), Format::Plain);
        assert!(formatter.trim().unwrap());
        assert!(!formatter.unwrap().unwrap());
        assert_eq!(formatter.extras().unwrap(), Extras::DEFAULT);
        assert!(formatter.selection().unwrap().is_none());

        formatter
            .set_format(Format::Html)
            .unwrap()
            .set_trim(false)
            .unwrap()
            .set_unwrap(true)
            .unwrap()
            .set_extras(Extras::ALL)
            .unwrap();
        assert_eq!(formatter.format().unwrap(), Format::Html);
        assert!(!formatter.trim().unwrap());
        assert!(formatter.unwrap().unwrap());
        assert_eq!(formatter.extras().unwrap(), Extras::ALL);
        assert!(matches!(
            formatter.set_extras(Extras::from_bits_retain(1 << 31)),
            Err(Error::InvalidValue)
        ));
        assert_eq!(formatter.extras().unwrap(), Extras::ALL);
    }

    #[test]
    fn selection_is_copied_and_can_be_cleared() {
        use crate::point::{Coordinate, Point};

        let mut terminal = Terminal::new(10, 3).unwrap();
        terminal.vt_write(b"hello world");
        let mut formatter = Formatter::new(&terminal).unwrap();
        {
            let start = terminal
                .grid_ref(Point::Active(Coordinate { x: 0, y: 0 }))
                .unwrap();
            let end = terminal
                .grid_ref(Point::Active(Coordinate { x: 4, y: 0 }))
                .unwrap();
            let selection = terminal.select(start, end, false);
            formatter.set_selection(Some(selection)).unwrap();
            assert!(
                formatter
                    .selection()
                    .unwrap()
                    .unwrap()
                    .equals(&selection)
                    .unwrap()
            );
        }
        assert_eq!(format_buf(&mut formatter), b"hello");
        formatter
            .set_selection(None)
            .unwrap()
            .set_unwrap(true)
            .unwrap();
        assert!(formatter.selection().unwrap().is_none());
        assert_eq!(format_buf(&mut formatter), b"hello world");
    }

    #[test]
    fn current_selection_formats_only_selected_text_and_keeps_its_snapshot() {
        use crate::point::{Coordinate, Point};

        let mut terminal = Terminal::new(20, 3).unwrap();
        terminal.vt_write(b"left chosen right\r\nnot selected");
        let at = |x| {
            terminal
                .grid_ref(Point::Active(Coordinate { x, y: 0 }))
                .unwrap()
        };
        let selection = Selection::new(&terminal, at(5), at(10), false);
        terminal.set_selection(Some(selection)).unwrap();

        let mut formatter = Formatter::new(&terminal).unwrap();
        let mut allocated = Formatter::new_in(&Allocator::GLOBAL, &terminal).unwrap();

        allocated.set_selection(Some(selection)).unwrap();

        formatter
            .set_selection(Some(selection))
            .unwrap()
            .set_format(Format::Plain)
            .unwrap()
            .set_unwrap(true)
            .unwrap()
            .set_trim(true)
            .unwrap();
        // Clearing the terminal-owned selection does not invalidate the copy.
        terminal.set_selection(None).unwrap();
        let _tracked = terminal
            .track_grid_ref(Point::Active(Coordinate { x: 0, y: 0 }))
            .unwrap();
        assert_eq!(&*formatter.format_alloc(None).unwrap(), b"chosen");
        assert_eq!(
            &*allocated.format_alloc(Some(&Allocator::GLOBAL)).unwrap(),
            b"chosen"
        );
    }

    #[test]
    fn empty_output_needs_no_buffer() {
        let terminal = Terminal::new(10, 3).unwrap();
        let mut formatter = Formatter::new(&terminal).unwrap();
        assert_eq!(formatter.format_len().unwrap(), 0);
        assert_eq!(formatter.format_buf(&mut [0u8; 0]).unwrap(), 0);
        assert!(formatter.format_alloc(None).unwrap().is_empty());
    }

    #[test]
    fn writer_output_matches_buffer_output_in_every_format() {
        let mut terminal = Terminal::new(20, 3).unwrap();
        terminal.vt_write(b"plain \x1b[1;31mbold red\x1b[0m\r\nsecond line");
        for format in [Format::Plain, Format::Vt, Format::Html] {
            let mut formatter = Formatter::new(&terminal).unwrap();
            formatter.set_format(format).unwrap();
            let expected = format_buf(&mut formatter);
            assert!(!expected.is_empty(), "{format:?}");

            let mut actual = Vec::new();
            format_write(&mut formatter, &mut actual).unwrap();
            assert_eq!(actual, expected, "{format:?}");
        }
    }

    /// A too-small buffer reports the size the output needs, so the caller
    /// can retry with exactly that much, as the docs promise.
    #[test]
    fn format_buf_reports_the_required_size() {
        let mut terminal = Terminal::new(10, 3).unwrap();
        terminal.vt_write(b"one\r\ntwo");
        let mut formatter = Formatter::new(&terminal).unwrap();

        // "one\ntwo" is 7 bytes.
        let mut buf = [0; 3];
        let err = formatter.format_buf(&mut buf).unwrap_err();
        assert!(matches!(err, Error::OutOfSpace { required: 7 }), "{err:?}");

        let mut buf = [0; 7];
        let len = formatter.format_buf(&mut buf).unwrap();
        assert_eq!(&buf[..len], b"one\ntwo");
    }

    /// Mirrors upstream's `PageList VT without trim keeps trailing blank
    /// rows` test in `src/terminal/formatter.zig`.
    #[test]
    fn only_untrimmed_vt_keeps_trailing_blank_rows() {
        let mut terminal = Terminal::new(10, 6).unwrap();
        terminal.vt_write(b"one\r\ntwo");
        let format = |format, trim| {
            let mut formatter = Formatter::new(&terminal).unwrap();
            formatter
                .set_format(format)
                .unwrap()
                .set_trim(trim)
                .unwrap()
                .set_extras(Extras::NONE)
                .unwrap();
            format_buf(&mut formatter)
        };

        // Six rows, two with text, so five newlines.
        assert_eq!(format(Format::Vt, false), b"one\r\ntwo\r\n\r\n\r\n\r\n");
        // Trimmed output and other formats still drop them.
        assert_eq!(format(Format::Vt, true), b"one\r\ntwo");
        assert_eq!(format(Format::Plain, false), b"one\ntwo");
    }

    /// Selection formatting keeps trailing blank rows only up to the last
    /// selected row, and only for untrimmed VT output.
    #[test]
    fn only_untrimmed_vt_keeps_trailing_blank_rows_in_selection() {
        use crate::point::{Coordinate, Point};

        let mut terminal = Terminal::new(10, 6).unwrap();
        terminal.vt_write(b"one\r\ntwo");
        let at = |x, y| {
            terminal
                .grid_ref(Point::Active(Coordinate { x, y }))
                .unwrap()
        };
        // Rows 0 to 3: two with text, then two blank ones.
        let selection = Selection::new(&terminal, at(0, 0), at(9, 3), false);
        let format = |format, trim| {
            let mut formatter = Formatter::new(&terminal).unwrap();
            formatter
                .set_format(format)
                .unwrap()
                .set_trim(trim)
                .unwrap()
                .set_selection(Some(selection))
                .unwrap();
            formatter.format_alloc(None).unwrap().to_vec()
        };
        // The default extras emit the whole 256-color palette as
        // OSC 4 sequences (each ending in ST) before it, and the SGR reset
        // after it. Strip them one by one, unwrapping at each step, so that
        // anything else (stray output, a missing entry) fails the test
        // instead of being silently cut off along with them.
        let vt_content = |trim| {
            let output = format(Format::Vt, trim);
            let mut rest = output.as_slice();
            for _ in 0..256 {
                rest = rest.strip_prefix(b"\x1b]4;").unwrap();
                let st = rest.windows(2).position(|w| w == b"\x1b\\").unwrap();
                rest = &rest[st + 2..];
            }
            rest.strip_suffix(b"\x1b[0m").unwrap().to_vec()
        };

        // Four rows, so three newlines: one between the text rows and one
        // for each blank row. The blank rows below the selection don't count.
        assert_eq!(vt_content(false), b"one\r\ntwo\r\n\r\n");
        assert_eq!(vt_content(true), b"one\r\ntwo");
        assert_eq!(format(Format::Plain, false), b"one\ntwo");
    }

    #[test]
    fn partial_writes_are_retried_until_complete() {
        let mut terminal = Terminal::new(20, 3).unwrap();
        terminal.vt_write(b"hello\r\nworld");
        let mut formatter = Formatter::new(&terminal).unwrap();
        let expected = format_buf(&mut formatter);

        let mut writer = ByteAtATime {
            bytes: Vec::new(),
            writes: 0,
        };
        format_write(&mut formatter, &mut writer).unwrap();
        assert_eq!(writer.bytes, expected);
        assert_eq!(writer.writes, expected.len());
    }

    #[test]
    fn writer_failure_is_an_io_error() {
        let mut terminal = Terminal::new(8, 2).unwrap();
        terminal.vt_write(b"hello");
        let mut formatter = Formatter::new(&terminal).unwrap();
        assert!(matches!(
            format_write(&mut formatter, &mut Reject),
            Err(Error::IoError)
        ));
        // The formatter stays usable afterwards.
        let mut output = Vec::new();
        format_write(&mut formatter, &mut output).unwrap();
        assert_eq!(output, b"hello");
    }

    /// A writer that accepts `chunks` writes, then rejects everything.
    struct FailAfter {
        chunks: usize,
        bytes: Vec<u8>,
    }

    impl std::io::Write for FailAfter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.chunks == 0 {
                return Err(std::io::Error::other("rejected"));
            }
            self.chunks -= 1;
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn large_output_streams_in_several_writes() {
        // Far more output than libghostty buffers before handing it over.
        let mut terminal = Terminal::new(200, 100).unwrap();
        for i in 0..100 {
            terminal.vt_write(format!("{i:0>199}\r\n").as_bytes());
        }
        let mut formatter = Formatter::new(&terminal).unwrap();
        let expected = format_buf(&mut formatter);
        assert!(expected.len() > 16 * 1024);

        let mut writer = FailAfter {
            chunks: usize::MAX,
            bytes: Vec::new(),
        };
        format_write(&mut formatter, &mut writer).unwrap();
        assert_eq!(writer.bytes, expected);
        assert!(usize::MAX - writer.chunks > 1, "output came in one write");

        // A writer that fails after the first chunk fails the whole call,
        // having received only part of the output.
        let mut writer = FailAfter {
            chunks: 1,
            bytes: Vec::new(),
        };
        assert!(matches!(
            format_write(&mut formatter, &mut writer),
            Err(Error::IoError)
        ));
        assert!(!writer.bytes.is_empty() && writer.bytes.len() < expected.len());
    }
}
