//! Pasting into a terminal, plus terminal-free utilities for validating and
//! encoding paste data.
//!
//! # Pasting into a terminal
//!
//! What a paste writes to the pty depends on the terminal's state, so the
//! recommended way to paste is [`TerminalView::paste`]. The embedder hands over the
//! MIME types the clipboard holds (just `text/plain` for an ordinary paste), a
//! reader that produces the data of any one of them, and where the paste came
//! from, and the terminal decides how its current modes apply:
//!
//! - If Kitty clipboard protocol paste events ([`Mode::PASTE_EVENTS`], mode 5522)
//!   are enabled, the paste was user-initiated ([`Source::Clipboard`]),
//!   and a [clipboard read effect](crate::effect::OnClipboardRead) is
//!   installed, the terminal sends the program a paste event listing the
//!   clipboard's MIME types with a one-time password instead of the data. The
//!   program then reads what it wants through the clipboard read effect,
//!   which arrives with [`granted`](crate::effect::ClipboardRead::granted)
//!   set so no permission prompt is needed. No data is read for the event.
//! - Otherwise the first text representation is written: unsafe control bytes
//!   are replaced with spaces, and it is wrapped in bracketed paste sequences
//!   if [`Mode::BRACKETED_PASTE`] (mode 2004) is enabled, or has its newlines
//!   converted to carriage returns if not.
//!
//! The data is pulled through the reader only when a representation is
//! actually pasted (so a clipboard holding a large image next to some text
//! costs nothing), and the encoded bytes stream to the
//! [pty write effect](crate::effect::OnPtyWrite) in chunks as they are
//! produced, never in one piece. The callback may be invoked several times for
//! a single paste; the pieces must be written to the pty in order.
//!
//! Text that could inject commands (a newline or carriage return when
//! unbracketed, or the bracketed paste terminator when bracketed) is refused with
//! [`Error::Rejected`](crate::Error::Rejected) and nothing written unless
//! [`Options::with_allow_unsafe`] is set. The usual flow is to call once,
//! confirm with the user on [`Error::Rejected`](crate::Error::Rejected), and call again with
//! `allow_unsafe` set. Each call reads the text at most once and buffers it
//! whole while the rule is applied, so the source needs no stability across
//! reads (the confirmed retry simply pastes whatever the source holds then)
//! and a refused or failed paste writes nothing at all.
//!
//! ```rust
//! use libghostty_vt::{
//!     Error, Terminal, TerminalView,
//!     effect,
//!     paste::Options,
//! };
//! use std::io::Write;
//!
//! struct Handler;
//! impl effect::OnPtyWrite for Handler {
//!     fn on_pty_write<'t>(&mut self, _terminal: &'t TerminalView<'_>, data: &'t [u8]) {
//!         // Write the bytes to the pty.
//! #       let _ = data;
//!     }
//! }
//!
//! # fn main() -> Result<(), Error> {
//! let mut terminal = Terminal::new(80, 24)?;
//! terminal
//!     .register_effects(Handler)?
//!     .with_on_pty_write()?;
//!
//! let clipboard = "echo hello\n";
//! let mimes = [effect::ClipboardMime::new(b"text/plain")];
//! let read = |_mime: &[u8], out: &mut dyn Write| out.write_all(clipboard.as_bytes());
//!
//! match terminal.paste(Options::new(), &mimes, read) {
//!     Ok(_) => {}
//!     // Ask the user whether the paste should go ahead, then retry.
//!     Err(Error::Rejected) => {
//!         terminal.paste(Options::new().with_allow_unsafe(true), &mimes, read)?;
//!     }
//!     Err(e) => return Err(e),
//! }
//! # Ok(()) }
//! ```
//!
//! # Building blocks
//!
//! For embedders that encode without a terminal, [`is_safe`] checks if paste
//! data contains potentially dangerous sequences (conservatively, regardless
//! of terminal state) and [`encode`] encodes paste data for writing to the
//! pty, including bracketed paste wrapping and unsafe byte stripping.
//!
//! ## Safety check
//!
//! ```rust
//! use libghostty_vt::paste;
//!
//! let safe_data = "hello world";
//! let unsafe_data = "rm -rf /\n";
//!
//! if paste::is_safe(safe_data) {
//!     println!("Safe to paste");
//! }
//!
//! if !paste::is_safe(unsafe_data) {
//!     println!("Unsafe! Contains newline");
//! }
//! ```
//!
//! ## Encoding
//!
//! ```rust
//! use libghostty_vt::paste;
//!
//! let mut data = *b"hello\nworld";
//! let mut buf = [0u8; 64];
//!
//! if let Ok(len) = paste::encode(&mut data, true, &mut buf) {
//!     println!("Encoded {len} bytes: {}", buf[..len].escape_ascii());
//! }
//! ```

use std::{ffi::c_void, io::Write};

use crate::{
    TerminalView,
    buf::{Buffer, write_buf},
    effect::{ClipboardLocation, ClipboardMime},
    error::{Result, from_result, from_result_with_len},
    ffi,
};

#[expect(unused, reason = "only referenced in docs")]
use crate::mode::Mode;

/// Check if paste data is safe to paste into the terminal.
///
/// Data is considered unsafe if it contains:
///   * Line terminators (`\n` or `\r`) which can inject commands. A carriage return is what the
///     Enter key sends, so it is as dangerous as a newline on an unbracketed paste.
///   * The bracketed paste end sequence (`\x1b[201~`) which can be used to exit bracketed paste
///     mode and inject commands
///
/// This check is conservative and considers data unsafe regardless of current terminal state.
/// [`TerminalView::paste`] applies the terminal-state-aware rule itself (line terminators are safe
/// inside a bracketed paste); use this to apply the stricter rule on top.
#[must_use]
pub fn is_safe(data: impl AsRef<[u8]>) -> bool {
    // Take `AsRef<[u8]>` rather than `&str`: strings are the common case,
    // but paste data is whatever bytes the clipboard holds and upstream
    // takes a `(ptr, len)` byte buffer with no UTF-8 promise, as `encode`
    // does. So bytes that aren't valid UTF-8 must be checkable as-is,
    // without validating them first.
    let data = data.as_ref();
    // Upstream only reads `len` bytes for this call. An empty slice may
    // carry a dangling (non-NULL) pointer; that's fine, since upstream
    // slices zero bytes from it.
    crate::sys::GATE.freeze();
    unsafe { ffi::ghostty_paste_is_safe(data.as_ptr().cast(), data.len()) }
}

/// Encode paste data for writing to the terminal pty.
///
/// This function prepares paste data for terminal input by:
///
/// - Stripping unsafe control bytes (NUL, ESC, DEL, etc.) by replacing them
///   with spaces
/// - Wrapping the data in bracketed paste sequences if `bracketed` is true
/// - Replacing newlines with carriage returns if `bracketed` is false
///
/// The input `data` buffer is modified in place during encoding. The encoded
/// result (potentially with bracketed paste prefix/suffix) is written to the
/// output [buffer](Buffer).
///
/// If `buf` is too small, this function tries to grow the underlying buffer
/// to make room for the encoded data when possible (e.g. when using a
/// [`Vec<u8>`]). If the buffer cannot grow in size or an error occurred
/// while growing the buffer, this function returns
/// [`crate::Error::OutOfSpace`] containing the minimum size of the buffer.
/// Note that `data` is still modified in place on `OutOfSpace`, and retrying
/// with the modified `data` produces the same result.
///
/// To get the size without encoding anything, pass [`crate::buf::Counter`]
/// as the buffer. An empty result still returns `Ok` in that case, because it
/// needs no space.
///
/// This is the encoder [`TerminalView::paste`] uses for a text paste;
/// use it directly when there is no terminal to paste into.
pub fn encode<B>(data: &mut [u8], bracketed: bool, buf: B) -> Result<B::Output>
where
    B: Buffer<u8>,
{
    // SAFETY: `ghostty_paste_encode` writes at most `len` bytes into `ptr`
    // without reading from it, and initializes the returned number of bytes
    // on `Ok`. Retrying with `data` after `OutOfSpace` is explicitly
    // documented by upstream to produce the exact same result.
    unsafe {
        write_buf(buf, |ptr, len| {
            crate::sys::GATE.freeze();

            let mut written = 0usize;
            let result = ffi::ghostty_paste_encode(
                data.as_mut_ptr().cast(),
                data.len(),
                bracketed,
                ptr.cast(),
                len,
                &raw mut written,
            );
            from_result_with_len(result, written)
        })
    }
}

/// Why a paste happened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, int_enum::IntEnum)]
#[repr(i32)]
#[non_exhaustive]
pub enum Source {
    /// The user pasted from a clipboard: keybind, menu, middle click.
    #[default]
    Clipboard = ffi::PasteSource::CLIPBOARD,

    /// Text inserted some other way: IME commit, drag and drop, scripted
    /// input. Always written as text, never as a paste event, matching kitty.
    /// This is not a way to opt out of paste events; an embedder that doesn't
    /// want them doesn't install a [clipboard read effect](crate::effect::OnClipboardRead).
    Text = ffi::PasteSource::TEXT,
}

/// Options for [`TerminalView::paste`].
///
/// The MIME types and the reader are passed to [`TerminalView::paste`] instead,
/// since they are only borrowed for that call.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    inner: ffi::Paste,
}

impl Options {
    /// A user-initiated paste from the standard clipboard, refusing text that
    /// could inject commands.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: ffi::Paste {
                location: ClipboardLocation::Standard.into(),
                source: Source::Clipboard.into(),
                ..ffi::sized!(ffi::Paste)
            },
        }
    }

    /// The clipboard the contents came from. Reported to the program on a
    /// paste event (the selection and primary locations are both reported as
    /// the primary selection, the protocol knows only two); no effect on a
    /// text paste.
    #[must_use]
    pub fn with_location(mut self, location: ClipboardLocation) -> Self {
        self.inner.location = location.into();
        self
    }

    /// Why this paste happened.
    #[must_use]
    pub fn with_source(mut self, source: Source) -> Self {
        self.inner.source = source.into();
        self
    }

    /// Write text that could inject commands. Paste with `false`, confirm
    /// with the user on [`Error::Rejected`](crate::Error::Rejected), and paste again with `true`.
    #[must_use]
    pub fn with_allow_unsafe(mut self, allow: bool) -> Self {
        self.inner.allow_unsafe = allow;
        self
    }
}

impl Default for Options {
    fn default() -> Self {
        Self::new()
    }
}

/// Methods related to [pasting](crate::paste).
impl TerminalView<'_> {
    /// Paste into the terminal according to its current state: a Kitty
    /// clipboard protocol paste event if [`Mode::PASTE_EVENTS`] is enabled and
    /// a [clipboard read effect](crate::effect::OnClipboardRead) is installed,
    /// otherwise the text framed per [`Mode::BRACKETED_PASTE`]. See the
    /// [module documentation](crate::paste) for the full behavior. Output
    /// streams through the [pty write effect](crate::effect::OnPtyWrite) in
    /// chunks. The viewport is not scrolled; that is up to the embedder, as
    /// for key input.
    ///
    /// `mimes` lists the MIME types of the representations available, in
    /// preferred order. A text paste reads and writes the first entry with a
    /// text MIME type such as `text/plain` and ignores the rest. A paste event
    /// lists every entry and reads none.
    ///
    /// `reader` produces the data of a representation by writing it to the
    /// given writer. It is called at most once per paste: for the text
    /// representation being pasted, never for anything else and never for a
    /// paste event. The MIME type requested is always an entry of `mimes`,
    /// passed through exactly as given there (the same pointer and length),
    /// so the reader may identify the representation by pointer (e.g. with
    /// [`std::ptr::eq`]) or by content. An error from the reader fails the
    /// paste with [`Error::IoError`](crate::Error::IoError). If the writer
    /// refuses a write, the paste fails with
    /// [`Error::OutOfMemory`](crate::Error::OutOfMemory) instead, even if the
    /// reader ignores that error. The reader runs inside a call from
    /// libghostty, so a panic in it aborts the process.
    ///
    /// A paste event records a session grant for its one-time password only
    /// once the event is written; a failed call never leaves a grant for an
    /// event that was never sent.
    ///
    /// Returns whether anything was written to the pty (the encoded text or a
    /// paste event). `false` means there was nothing to paste: no non-empty
    /// text representation.
    ///
    /// # Errors
    ///
    /// Errors write nothing to the pty.
    ///
    /// - [`Error::Rejected`](crate::Error::Rejected) if the text could inject commands and
    ///   [`Options::with_allow_unsafe`] is not set.
    /// - [`Error::InvalidValue`](crate::Error::InvalidValue) if no pty write effect is installed.
    /// - [`Error::IoError`](crate::Error::IoError) if the reader failed, or if there is no secure
    ///   entropy source to mint a paste event password (see
    ///   [crate::sys::SECURE_RANDOM_SOURCE]).
    /// - [`Error::OutOfMemory`](crate::Error::OutOfMemory), including when the
    ///   writer refused a write, which only happens when it can't allocate.
    pub fn paste<F>(
        &mut self,
        options: Options,
        mimes: &[ClipboardMime<'_>],
        reader: F,
    ) -> Result<bool>
    where
        F: FnOnce(&[u8], &mut dyn Write) -> std::io::Result<()>,
    {
        unsafe extern "C" fn read<F>(
            userdata: *mut c_void,
            mime: ffi::String,
            writer: ffi::Writer,
        ) -> bool
        where
            F: FnOnce(&[u8], &mut dyn Write) -> std::io::Result<()>,
        {
            // SAFETY: `userdata` is the reader, which `paste` exclusively
            // borrows for the duration of the call.
            let reader = unsafe { &mut *userdata.cast::<Option<F>>() };
            // libghostty calls the reader at most once per paste.
            let Some(reader) = reader.take() else {
                return false;
            };
            // SAFETY: libghostty passes back an entry of `mimes` exactly as
            // given (the same pointer and length), and those outlive the
            // `ghostty_terminal_paste` call this reader runs inside. The
            // entries are arbitrary bytes (`ClipboardMime` takes `&[u8]`), so
            // hand them over as bytes rather than claiming they're UTF-8.
            let mime = unsafe { mime.to_bytes() };
            let mut writer = PasteWriter {
                writer,
                refused: false,
            };
            // libghostty fails the paste after any refused write, even if
            // the reader ignores the error and returns `Ok`.
            reader(mime, &mut writer).is_ok()
        }

        let mut reader = Some(reader);

        let raw = ffi::Paste {
            // `ClipboardMime` is `repr(transparent)` over `ffi::String`, so
            // the slice can be handed over without copying.
            mimes: mimes.as_ptr().cast(),
            mimes_len: mimes.len(),
            reader: ffi::MimeReader {
                read: Some(read::<F>),
                userdata: (&raw mut reader).cast(),
            },
            ..options.inner
        };

        crate::sys::GATE.freeze();
        let mut written = false;
        // SAFETY: The request, the MIME types and the reader all outlive this
        // synchronous call, and the exclusive terminal borrow serializes it.
        from_result(unsafe {
            ffi::ghostty_terminal_paste(self.as_raw(), &raw const raw, &raw mut written)
        })?;
        Ok(written)
    }
}

// Only ever handed to the reader as `&mut dyn Write`, so the libghostty writer
// cannot escape the reader call it is valid for.
struct PasteWriter {
    writer: ffi::Writer,
    // Upstream requires the reader to stop after a refused write, so refuse
    // every write after the first refused one.
    refused: bool,
}

impl Write for PasteWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let write = self
            .writer
            .write
            .expect("libghostty passed a writer without a write function - this is a bug!");
        // SAFETY: libghostty's writer is valid for the duration of the reader
        // call, which is the only time a `PasteWriter` exists.
        if !self.refused && unsafe { write(self.writer.userdata, bytes.as_ptr(), bytes.len()) } {
            Ok(bytes.len())
        } else {
            self.refused = true;
            Err(std::io::Error::other("paste writer rejected output"))
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, not(miri)))]
mod tests {
    use super::*;
    use crate::{
        Error, Terminal,
        effect::{self, ClipboardReadError},
        mode::Mode,
    };

    const TEXT: [ClipboardMime<'static>; 1] = [ClipboardMime::new(b"text/plain")];

    #[test]
    fn text_paste_follows_bracketed_paste_mode() {
        let mut terminal = Terminal::new(80, 24).unwrap();
        terminal
            .register_effects(effect::MockPty::default())
            .unwrap()
            .with_on_pty_write()
            .unwrap();

        let mimes = [
            ClipboardMime::new(b"image/png"),
            ClipboardMime::new(b"text/plain"),
        ];

        // Unbracketed: unsafe control bytes become spaces. Only the text
        // representation is read.
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let mut reads = Vec::new();
        let result = terminal.paste(Options::new(), &mimes, |mime, out| {
            reads.push(mime.to_owned());
            out.write_all(b"a\0b")
        });
        assert!(result.unwrap());
        assert_eq!(reads, [b"text/plain"]);
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, b"a b");

        // With several text representations, only the first one is read.
        let mimes = [
            ClipboardMime::new(b"image/png"),
            ClipboardMime::new(b"UTF8_STRING"),
            ClipboardMime::new(b"text/plain"),
        ];
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let mut reads = Vec::new();
        let result = terminal.paste(Options::new(), &mimes, |mime, out| {
            reads.push(mime.to_owned());
            out.write_all(b"hi")
        });
        assert!(result.unwrap());
        assert_eq!(reads, [b"UTF8_STRING"]);
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, b"hi");

        // The reader gets the very string it was given, not a copy.
        let mime = b"text/plain".to_vec();
        let mut same = false;
        terminal
            .paste(Options::new(), &[ClipboardMime::new(&mime)], |read, out| {
                same = std::ptr::eq(read, mime.as_slice());
                out.write_all(b"hi")
            })
            .unwrap();
        assert!(same);

        // A newline could inject a command, so it needs confirmation.
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(Options::new(), &TEXT, |_, out| out.write_all(b"a\nb"));
        assert!(matches!(result, Err(Error::Rejected)));
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, [] as [u8; 0]);

        let options = Options::new().with_allow_unsafe(true);
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(options, &TEXT, |_, out| out.write_all(b"a\nb"));
        assert!(result.unwrap());
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, b"a\rb");

        // So could a lone carriage return, since it is what Enter sends. It
        // is passed through as is.
        assert!(!is_safe("a\rb"));
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(Options::new(), &TEXT, |_, out| out.write_all(b"a\rb"));
        assert!(matches!(result, Err(Error::Rejected)));
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, [] as [u8; 0]);

        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(options, &TEXT, |_, out| out.write_all(b"a\rb"));
        assert!(result.unwrap());
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, b"a\rb");

        // Bracketed: line terminators are safe, but the end sequence is not.
        terminal.set_mode(Mode::BRACKETED_PASTE, true).unwrap();
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(options, &TEXT, |_, out| out.write_all(b"a\nb"));
        assert!(result.unwrap());
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, b"\x1b[200~a\nb\x1b[201~");

        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(options, &TEXT, |_, out| out.write_all(b"a\rb"));
        assert!(result.unwrap());
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, b"\x1b[200~a\rb\x1b[201~");

        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(Options::new(), &TEXT, |_, out| {
            out.write_all(b"a\x1b[201~b")
        });
        assert!(matches!(result, Err(Error::Rejected)));
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, [] as [u8; 0]);

        // Upstream scans raw bytes and never checks UTF-8: invalid UTF-8 on
        // its own is safe, and the terminator is still caught amid it.
        assert!(is_safe(b"\xff\xfe"));
        assert!(!is_safe(b"\xff\x1b[201~\xfe"));
    }

    #[test]
    fn nothing_to_paste_and_failures_write_nothing() {
        let mut terminal = Terminal::new(80, 24).unwrap();

        // Without a pty write effect there is nowhere to paste to.
        let mut reads = Vec::new();
        let result = terminal.paste(Options::new(), &TEXT, |mime, out| {
            reads.push(mime.to_owned());
            out.write_all(b"hi")
        });
        assert!(matches!(result, Err(Error::InvalidValue)));
        assert_eq!(reads, [] as [Vec<u8>; 0]);

        terminal
            .register_effects(effect::MockPty::default())
            .unwrap()
            .with_on_pty_write()
            .unwrap();

        // No MIME types, or only non-text ones, is nothing to paste.
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let mut reads = Vec::new();
        let result = terminal.paste(Options::new(), &[], |mime, out| {
            reads.push(mime.to_owned());
            out.write_all(b"")
        });
        assert!(!result.unwrap());
        assert_eq!(reads, [] as [Vec<u8>; 0]);

        let png = [ClipboardMime::new(b"image/png")];
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let mut reads = Vec::new();
        let result = terminal.paste(Options::new(), &png, |mime, out| {
            reads.push(mime.to_owned());
            out.write_all(b"png")
        });
        assert!(!result.unwrap());
        assert_eq!(reads, [] as [Vec<u8>; 0]);

        // An empty text representation is nothing to paste either.
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(Options::new(), &TEXT, |_, out| out.write_all(b""));
        assert!(!result.unwrap());

        // A failing reader fails the paste.
        let handler = terminal.effect_handler_mut::<effect::MockPty>().unwrap();
        handler.pty.clear();
        let result = terminal.paste(Options::new(), &TEXT, |_mime, out| {
            out.write_all(b"partial")?;
            Err(std::io::Error::other("clipboard went away"))
        });
        assert!(matches!(result, Err(Error::IoError)));
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, [] as [u8; 0]);
    }

    /// A reader that ignores a refused write must not paste the rest.
    #[test]
    fn refused_writes_fail_the_paste_even_if_ignored() {
        let capped = crate::alloc::testing::Capped::new(1024 * 1024);
        let alloc = capped.allocator();
        let mut terminal = Terminal::new_in(&alloc, 80, 24).unwrap();
        terminal
            .register_effects(effect::MockPty::default())
            .unwrap()
            .with_on_pty_write()
            .unwrap();

        let mut after_refused = false;
        let result = terminal.paste(Options::new(), &TEXT, |_mime, out| {
            out.write_all(b"before ")?;
            // Too big for the allocator, so the writer refuses it. A reader
            // that drops that error and carries on...
            let _ = out.write_all(&vec![b'x'; 4 * 1024 * 1024]);
            // ...can't write anything else either.
            after_refused = out.write_all(b"after").is_err();
            Ok(())
        });
        assert!(after_refused);
        assert!(matches!(result, Err(Error::OutOfMemory)));
        let handler = terminal.effect_handler::<effect::MockPty>().unwrap();
        assert_eq!(handler.pty, [] as [u8; 0]);
    }

    /// Extract the one-time password from a paste event.
    fn event_password(output: &[u8]) -> String {
        let output = std::str::from_utf8(output).unwrap();
        let start = output.find(":pw=").expect("paste event carries a password") + 4;
        let len = output[start..].find(['\x1b', ';', ':']).unwrap();
        output[start..start + len].to_owned()
    }

    #[test]
    #[allow(clippy::too_many_lines, reason = "it's just a test")]
    fn kitty_paste_events_replace_user_pastes() {
        #[derive(Default)]
        struct Handler {
            output: Vec<u8>,
            granted: Vec<bool>,
        }
        impl effect::OnPtyWrite for Handler {
            fn on_pty_write<'t>(&mut self, _terminal: &'t TerminalView<'_>, data: &'t [u8]) {
                self.output.extend_from_slice(data);
            }
        }
        impl effect::OnClipboardRead for Handler {
            fn on_clipboard_read<'t>(
                &mut self,
                _terminal: &'t TerminalView<'_>,
                request: effect::ClipboardRead<'t>,
            ) -> effect::Replied {
                self.granted.push(request.granted());
                request.reply(Err(ClipboardReadError::Denied)).finish()
            }
        }

        let mut terminal = Terminal::new(80, 24).unwrap();
        terminal
            .register_effects(Handler::default())
            .unwrap()
            .with_on_pty_write()
            .unwrap();

        // The program enabling mode 5522 alone doesn't produce events.
        terminal.vt_write(b"\x1b[?5522h");
        assert!(terminal.mode(Mode::PASTE_EVENTS).unwrap());

        let handler = terminal.effect_handler_mut::<Handler>().unwrap();
        handler.output.clear();
        let result = terminal.paste(Options::new(), &TEXT, |_, out| out.write_all(b"hi"));

        assert!(result.unwrap());
        let handler = terminal.effect_handler::<Handler>().unwrap();
        assert_eq!(handler.output, b"hi");

        // Once clipboard reads are handled, a user paste becomes an event
        // listing every MIME type, and nothing is read.
        terminal
            .register_effects(Handler::default())
            .unwrap()
            .with_on_pty_write()
            .unwrap()
            .with_on_clipboard_read()
            .unwrap();

        let mimes = [
            ClipboardMime::new(b"text/plain"),
            ClipboardMime::new(b"image/png"),
        ];
        let mut reads = 0usize;
        let result = terminal.paste(Options::new(), &mimes, |_mime, _out| {
            reads += 1;
            Ok(())
        });
        assert!(result.unwrap());
        assert_eq!(reads, 0);
        let handler = terminal.effect_handler::<Handler>().unwrap();
        let event = handler.output.clone();
        let pw = event_password(&event);
        assert_eq!(
            event,
            format!(
                concat!(
                    "\x1b]5522;type=read:status=OK:pw={pw}\x1b\\",
                    // "text/plain image/png\n"
                    "\x1b]5522;type=read:status=DATA:mime=Lg==:pw={pw};dGV4dC9wbGFpbiBpbWFnZS9wbmcK\x1b\\",
                    "\x1b]5522;type=read:status=DONE:pw={pw}\x1b\\",
                ),
                pw = pw
            )
            .into_bytes()
        );

        // The program's follow-up read with that password is already granted,
        // once. The controls around it make sure `granted` really reflects the
        // password: per the spec a password only counts together with a name
        // ("app"), so without one it is ignored (and the grant left intact); a
        // different password is not granted; and the one-time grant is
        // consumed by its first use, so repeating the read is not granted.
        let read = |name: &str, pw: &str| {
            format!("\x1b]5522;type=read:id=r{name}:pw={pw};dGV4dC9wbGFpbg==\x1b\\")
        };
        terminal.vt_write(read("", &pw).as_bytes());
        // "other"
        terminal.vt_write(read(":name=YXBw", "b3RoZXI=").as_bytes());
        terminal.vt_write(read(":name=YXBw", &pw).as_bytes());
        terminal.vt_write(read(":name=YXBw", &pw).as_bytes());
        let handler = terminal.effect_handler::<Handler>().unwrap();
        assert_eq!(handler.granted, [false, false, true, false]);

        // An event never puts the text on the input stream, so text that
        // would be unsafe unbracketed is not rejected, and is not even read.
        let handler = terminal.effect_handler_mut::<Handler>().unwrap();
        handler.output.clear();
        let mut reads = Vec::new();
        let result = terminal.paste(Options::new(), &TEXT, |mime, out| {
            reads.push(mime.to_owned());
            out.write_all(b"a\n")
        });

        assert!(result.unwrap());
        assert_eq!(reads, [] as [Vec<u8>; 0]);
        let handler = terminal.effect_handler::<Handler>().unwrap();
        assert!(
            handler
                .output
                .starts_with(b"\x1b]5522;type=read:status=OK:pw=")
        );

        // Other locations are reported as the primary selection.
        let options = Options::new().with_location(ClipboardLocation::Selection);
        let handler = terminal.effect_handler_mut::<Handler>().unwrap();
        handler.output.clear();
        let result = terminal.paste(options, &TEXT, |_, out| out.write_all(b"hi"));
        assert!(result.unwrap());
        let handler = terminal.effect_handler::<Handler>().unwrap();
        assert!(
            handler
                .output
                .starts_with(b"\x1b]5522;type=read:status=OK:loc=primary:")
        );

        // Programmatic insertion always pastes the text.
        let options = Options::new().with_source(Source::Text);
        let handler = terminal.effect_handler_mut::<Handler>().unwrap();
        handler.output.clear();
        let mut reads = Vec::new();
        let result = terminal.paste(options, &TEXT, |mime, out| {
            reads.push(mime.to_owned());
            out.write_all(b"hi")
        });
        assert!(result.unwrap());
        assert_eq!(reads, [b"text/plain"]);
        let handler = terminal.effect_handler::<Handler>().unwrap();
        assert_eq!(handler.output, b"hi");
    }
}
