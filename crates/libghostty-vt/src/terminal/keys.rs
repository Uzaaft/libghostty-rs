//! Accessor keys for [`TerminalView`] (and [`Terminal`](super::Terminal) via [`Deref`](std::ops::Deref)).

use std::mem::MaybeUninit;

use super::TerminalView;
use crate::{
    error::Error,
    ffi, key, mouse,
    screen::Screen,
    value::{Getter, Key, keys, sealed::Sealed},
};

#[doc(inline)]
pub use crate::{
    color::terminal_keys::*, mode::terminal_keys::*, selection::terminal_keys::*,
    snapshot::terminal_keys::*,
};

#[cfg(feature = "kitty-graphics")]
pub use crate::kitty::graphics::terminal_keys::*;

keys! {
    impl<'alloc> TerminalView<'alloc> {
        tags get = TerminalData, set = TerminalOption;

        VtGround: bool {
            get {
                /// Whether VT processing is at ground.
                ///
                /// Ground is when the stream isn't in the middle of any type of sequence:
                /// UTF-8, ESC, CSI, OSC, etc. It is the stateless point of the stream.
                ///
                /// This is useful to know because it is a point at which you can safely
                /// insert out-of-band VT sequences. For example, while reading from a pty
                /// if you want to make your own changes, you can wait until the pty input
                /// reaches ground, then write yours.
                ///
                /// Use [`Self::vt_write_until`] with [`Boundary::GROUND`](super::Boundary::GROUND)
                /// to write input only until the stream reaches ground.
                VT_GROUND as is_vt_ground
            }
        }
        Cols: u16 {
            get {
                /// Get the terminal width in cells.
                COLS as cols
            }
        }
        Rows: u16 {
            get {
                /// Get the terminal height in cells.
                ROWS as rows
            }
        }
        WidthPx: u32 {
            get {
                /// Get the total width of the terminal in pixels.
                ///
                /// This is `cols * cell_width_px` as set by [`TerminalView::resize`].
                WIDTH_PX as width_px
            }
        }
        HeightPx: u32 {
            get {
                /// Get the total height of the terminal in pixels.
                ///
                /// This is `cols * cell_height_px` as set by [`TerminalView::resize`].
                HEIGHT_PX as height_px
            }
        }
        MouseShape: mouse::Shape = ffi::MouseShape::Type {
            get {
                /// The mouse pointer shape requested by the application through OSC 22.
                ///
                /// Initially [`mouse::Shape::Text`]. An empty OSC 22 resets it to that,
                /// and a name libghostty doesn't know leaves it unchanged. Excludes host
                /// hover overrides.
                MOUSE_SHAPE as mouse_shape |v| {
                    v.try_into().map_err(|_| Error::InvalidValue).map(Some)
                }
            }
        }
        KittyKeyboardFlags: key::KittyKeyFlags = ffi::KittyKeyFlags {
            get {
                /// Get the current Kitty keyboard protocol flags.
                KITTY_KEYBOARD_FLAGS as kitty_keyboard_flags |v| {
                    Ok(Some(key::KittyKeyFlags::from_bits_retain(v)))
                }
            }
        }
        Scrollbar: super::Scrollbar {
            get {
                /// Get the scrollbar state for the terminal viewport.
                ///
                /// This is amortized `O(1)`: the total is maintained incrementally as
                /// the terminal is modified and the viewport offset is cached. The
                /// first read after the viewport moves to an arbitrary position that
                /// isn't an absolute row (e.g. scrolling to a selection) may cost
                /// `O(pages)` to compute the offset, after which it is cached again.
                ///
                /// There is intentionally no change notification for scroll state.
                /// Callers building scrollbars should poll this once per frame or
                /// per write batch and diff the result to detect changes; this is
                /// what Ghostty's own renderer does.
                SCROLLBAR as scrollbar
            }
        }
        ActiveScreen: Screen = ffi::TerminalScreen::Type {
            get {
                /// Get the currently active screen.
                ACTIVE_SCREEN as active_screen |v| {
                    v.try_into().map_err(|_| Error::InvalidValue).map(Some)
                }
            }
        }
        ViewportActive: bool {
            get {
                /// Whether the viewport is currently pinned to the active area.
                ///
                /// This is true when the viewport is following the active terminal area,
                /// and false when the user has scrolled into history.
                VIEWPORT_ACTIVE as viewport_active
            }
        }
        MouseTracking: bool {
            get {
                /// Get whether any mouse tracking mode is active.
                ///
                /// Returns true if any of the mouse tracking modes (X10, normal, button,
                /// or any-event) are enabled.
                MOUSE_TRACKING as is_mouse_tracking
            }
        }
        VtProcessingError: bool {
            get {
                /// Whether VT processing encountered a non-gracefully handled error that
                /// may have prevented a terminal-owned semantic update.
                ///
                /// Processing remains best-effort, and [`TerminalView::reset`] does not clear
                /// this flag; it is purely informational. Gracefully handled protocol
                /// failures, configured limits, malformed or unsupported input, and
                /// failures limited to external effects or query responses do not set it.
                VT_PROCESSING_ERROR as did_vt_processing_error
            }
        }
        Title<'t>: &'t [u8] = ffi::String {
            get {
                /// The terminal title as set by escape sequences (e.g. OSC 0/2).
                ///
                /// Returns a borrowed string. It is valid until the next mutating terminal
                /// call (e.g. [`TerminalView::vt_write`]). An empty string is returned when no
                /// title has been set.
                ///
                /// The bytes come from the program and are not guaranteed to be UTF-8.
                TITLE as title |v| Ok(Some(unsafe {
                    // SAFETY: Bytes should not be mutated until next mutating terminal call
                    // (`vt_write`, `reset`, etc.)
                    v.to_bytes()
                }))
            }
            set {
                /// Set the terminal title manually.
                ///
                /// The string data is copied into the terminal. An empty title clears
                /// it. Read it back with [`TerminalView::title`].
                ///
                /// On `Err(Error::OutOfMemory)`, the previous title is left unchanged.
                ///
                /// ```
                /// use libghostty_vt::Terminal;
                ///
                /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
                /// let mut terminal = Terminal::new(80, 24)?;
                ///
                /// // Most titles are plain strings.
                /// terminal.set_title("vim — main.rs".as_bytes())?;
                /// assert_eq!(terminal.title()?, "vim — main.rs".as_bytes());
                ///
                /// // Titles are bytes, not UTF-8 strings: this one is Latin-1.
                /// terminal.set_title(&b"caf\xe9"[..])?;
                /// assert_eq!(terminal.title()?, b"caf\xe9");
                ///
                /// // So the bytes `title` returns can be set again unchanged.
                /// let mut other = Terminal::new(80, 24)?;
                /// other.set_title(terminal.title()?)?;
                /// assert_eq!(other.title()?, b"caf\xe9");
                ///
                /// // An empty title or `None` clears it.
                /// terminal.set_title(None)?;
                /// assert!(terminal.title()?.is_empty());
                /// # Ok(())
                /// # }
                /// ```
                TITLE as set_title |v| Ok(ffi::String {
                    ptr: v.as_ptr(),
                    len: v.len(),
                })
            }
        }
        Pwd<'t>: &'t [u8] = ffi::String {
            get {
                /// The terminal's current working directory as set by escape sequences
                /// (e.g. OSC 7).
                ///
                /// Returns a borrowed string. It is valid until the next mutating terminal
                /// call (e.g. [`TerminalView::vt_write`]). An empty string is returned when no
                /// pwd has been set.
                ///
                /// The terminal stores whatever bytes the shell emitted, without parsing.
                /// That means for OSC 7 the value is the raw URI (typically `file://...`);
                /// for OSC 9/OSC 1337 it is typically a bare path. The bytes are not
                /// guaranteed to be UTF-8.
                PWD as pwd |v| Ok(Some(unsafe {
                    // SAFETY: Bytes should not be mutated until next mutating terminal call
                    // (`vt_write`, `reset`, etc.)
                    v.to_bytes()
                }))
            }
            set {
                /// Set the terminal working directory manually.
                ///
                /// The string data is copied into the terminal. An empty pwd clears it.
                /// Read it back with [`TerminalView::pwd`].
                ///
                /// On `Err(Error::OutOfMemory)`, the previous pwd is left unchanged.
                ///
                /// ```
                /// use libghostty_vt::Terminal;
                ///
                /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
                /// let mut terminal = Terminal::new(80, 24)?;
                ///
                /// // Most paths are plain strings.
                /// terminal.set_pwd("/home/user/src".as_bytes())?;
                /// assert_eq!(terminal.pwd()?, "/home/user/src".as_bytes());
                ///
                /// // The pwd is stored as-is: neither parsed as a URI nor required to be
                /// // UTF-8.
                /// terminal.set_pwd(&b"/home/caf\xe9"[..])?;
                /// assert_eq!(terminal.pwd()?, b"/home/caf\xe9");
                ///
                /// // An empty or `None` pwd clears it.
                /// terminal.set_pwd(None)?;
                /// assert!(terminal.pwd()?.is_empty());
                /// # Ok(())
                /// # }
                /// ```
                PWD as set_pwd |v| Ok(ffi::String {
                    ptr: v.as_ptr(),
                    len: v.len(),
                })
            }
        }

        ApcMaxBytes: usize {
            set {
                /// Set the maximum bytes the APC handler will buffer for all protocols.
                ///
                /// This prevents malicious input from causing unbounded memory allocation.
                /// A `None` value removes all overrides, reverting to the built-in defaults.
                /// APC sequences no protocol implements are bounded separately, by
                /// [`set_unknown_max_bytes`](Self::set_unknown_max_bytes).
                APC_MAX_BYTES as set_apc_max_bytes
            }
        }
        UnknownMaxBytes: usize {
            set {
                /// Set the most bytes of each unsupported sequence to keep and pass to the
                /// [unknown sequence callback](crate::effect::OnUnknownSequence). The same limit
                /// applies to APC and OSC sequences.
                ///
                /// Zero, the default, turns unsupported sequence reporting off.
                ///
                /// A sequence longer than the limit is still reported. Its content holds
                /// the first bytes up to the limit, and `truncated` is true.
                ///
                /// Choose a limit that fits the largest sequence you expect. Unknown OSC
                /// sequences up to 2048 bytes are kept in a buffer the terminal already
                /// owns, so limits up to 2048 add no memory allocations for OSC. Larger
                /// limits allocate memory for each unknown OSC sequence. Unknown APC
                /// sequences are always kept in allocated memory.
                UNKNOWN_MAX_BYTES as set_unknown_max_bytes
            }
        }
        TerminfoName<'t>: &'t [u8] = ffi::String {
            set {
                /// Set the name of the terminfo entry this terminal runs as, reported in
                /// response to an XTGETTCAP query for `TN` (e.g. `xterm-256color`).
                ///
                /// The name is copied into the terminal. An empty name clears it. A name
                /// longer than 128 bytes returns `Err(Error::InvalidValue)` and leaves the
                /// previous name unchanged.
                ///
                /// If this is unset then nothing is reported for an XTGETTCAP `TN` query,
                /// because libghostty doesn't know what the embedding terminal advertises
                /// itself as.
                TERMINFO_NAME as set_terminfo_name |v| Ok(ffi::String {
                    ptr: v.as_ptr(),
                    len: v.len(),
                })
            }
        }

        ClipboardWriteMaxBytes: usize {
            get {
                /// The configured maximum decoded bytes per Kitty clipboard protocol
                /// (OSC 5522) write transaction.
                ///
                /// See [`Self::set_clipboard_write_max_bytes`].
                CLIPBOARD_WRITE_MAX_BYTES as clipboard_write_max_bytes
            }
            set {
                /// Set the maximum total decoded bytes a single Kitty clipboard protocol
                /// (OSC 5522) write transaction may accumulate. The limit is captured
                /// when a transaction begins; an in-flight transaction keeps the limit it
                /// started with.
                ///
                /// Data beyond the limit fails the whole transaction with EFBIG. The
                /// transaction is discarded, later write-related packets are ignored
                /// until a new write begins, and nothing reaches the
                /// [clipboard write callback](crate::effect::OnClipboardWrite).
                ///
                /// Transactions are buffered in memory, so this limit bounds how much
                /// memory a single write can make the terminal allocate. Pass
                /// `Some(usize::MAX)` to remove the limit. `None` reverts to the built-in
                /// default of 64 MiB, the minimum required by the protocol.
                ///
                /// This limit doesn't apply to OSC 52 writes, which are bounded by the
                /// maximum length of an escape sequence instead.
                CLIPBOARD_WRITE_MAX_BYTES as set_clipboard_write_max_bytes
            }
        }

        GlyphProtocol: bool {
            set {
                /// Enable or disable Glyph Protocol APC handling.
                ///
                /// Disabling the protocol makes the terminal ignore Glyph Protocol APC
                /// sequences and clears the session's glyph glossary.
                GLYPH_PROTOCOL as enable_glyph_protocol (required)
            }
        }
        TitleReport: bool {
            set {
                /// Enable window title reports in response to `CSI 21 t`.
                ///
                /// This is disabled by default because a running program can set a title
                /// and query it back into the pty input stream, potentially injecting
                /// commands that execute after user interaction.
                ///
                /// Passing `false` disables title reporting.
                TITLE_REPORT as enable_title_report (required)
            }
        }
        XtChecksumReport: bool {
            set {
                /// Enable checksum reports in response to DECRQCRA
                /// (`CSI Pi ; Pg ; Pt ; Pl ; Pb ; Pr * y`).
                ///
                /// This is disabled by default because a running program can checksum the
                /// screen one cell at a time and so read back everything on it, including
                /// output from other programs. Passing `false` disables checksum
                /// reporting.
                ///
                /// While this is disabled, XTCHECKSUM (`CSI Ps # y`), which changes how
                /// the checksum is calculated, is ignored as well. See
                /// [`Self::set_xt_checksum_extension`].
                XT_CHECKSUM_REPORT as enable_xt_checksum_report (required)
            }
        }
        XtChecksumExtension: super::XtChecksumExtension = u8 {
            set {
                /// Set how the DECRQCRA checksum is calculated after a reset (RIS or
                /// DECSTR). This also changes the current calculation.
                ///
                /// The value holds the same bits as XTCHECKSUM (`CSI Ps # y`) and xterm's
                /// `checksumExtension` resource, which a running program can still use to
                /// change the calculation until the next reset. See
                /// [`XtChecksumExtension`](super::XtChecksumExtension) for the bits.
                ///
                /// [`XtChecksumExtension::empty()`](super::XtChecksumExtension::empty) is the
                /// calculation of a real DEC terminal. Values above 31, i.e. any bits outside
                /// [`XtChecksumExtension::all()`](super::XtChecksumExtension::all) kept by
                /// [`XtChecksumExtension::from_bits_retain`](super::XtChecksumExtension::from_bits_retain),
                /// return `Err(Error::InvalidValue)` and leave both the current and the reset
                /// calculation unchanged.
                ///
                /// Checksums are only reported once enabled with
                /// [`Self::enable_xt_checksum_report`].
                XT_CHECKSUM_EXTENSION as set_xt_checksum_extension |v| Ok(v.bits())
            }
        }
    }
}

keys! {
    /// Methods related to history and scrollback.
    impl<'alloc> TerminalView<'alloc> {
        tags get = TerminalData, set = TerminalOption;

        TotalRows: usize {
            get {
                /// The total number of rows in the active screen including scrollback.
                TOTAL_ROWS as total_rows
            }
        }
        ScrollbackRows: usize {
            get {
                /// The number of scrollback rows (total rows minus viewport rows).
                SCROLLBACK_ROWS as scrollback_rows
            }
        }
        ScrollbackMaxBytes: usize {
            get {
                /// The configured maximum scrollback allocation in bytes.
                ///
                /// This always reports the primary screen's configured value, including
                /// while an alternate screen is active.
                ///
                /// Returns `None` when the configured byte limit is unlimited.
                SCROLLBACK_MAX_BYTES as scrollback_max_bytes (optional)
            }
            set {
                /// Set the maximum scrollback allocation in bytes.
                ///
                /// This is an estimate. Internally, libghostty only prunes bytes up
                /// to a "page"-granularity. A page is the minimum allocated unit of
                /// grid space within Ghostty. A page at the time of writing these docs
                /// is about 400KB, so the byte limit will be within this delta.
                ///
                /// This works alongside the line limit configuration. If both are set,
                /// the first-reached limit is used first. Both limits are dependent
                /// on external state (byte limit can be reached with less lines if
                /// more styles are used for example, line limit can be reached with
                /// a narrower terminal viewport). So, they are useful together.
                ///
                /// Lowering the limit immediately removes eligible complete historical
                /// pages. A value of zero disables scrollback and erases retained history.
                /// `None` restores the default of 10,000 bytes, rounded up to a page.
                /// Pass `Some(usize::MAX)` for no byte limit.
                SCROLLBACK_MAX_BYTES as set_scrollback_max_bytes
            }
        }
        ScrollbackMaxLines: usize {
            get {
                /// The configured maximum number of physical scrollback lines.
                ///
                /// This always reports the primary screen's configured value, including
                /// while an alternate screen is active.
                ///
                /// Returns `None` when the configured line limit is unlimited.
                SCROLLBACK_MAX_LINES as scrollback_max_lines (optional)
            }
            set {
                /// Set the maximum number of physical lines retained in scrollback.
                ///
                /// This is an estimate. Internally, libghostty only prunes lines up
                /// to a "page"-granularity. A page is the minimum allocated unit of
                /// grid space within Ghostty. As a result, the actual available scrollback
                /// lines will almost always be higher than configured. The magnitude
                /// of the difference depends on the number of used styles, graphemes, etc.
                /// since the row-count in a page is dynamic based on that. In general,
                /// it ranges from dozens to a hundred or so lines.
                ///
                /// This works alongside the byte limit configuration. If both are set,
                /// the first-reached limit is used first. Both limits are dependent
                /// on external state (byte limit can be reached with less lines if
                /// more styles are used for example, line limit can be reached with
                /// a narrower terminal viewport). So, they are useful together.
                ///
                /// Lowering the limit immediately removes eligible complete historical
                /// pages. A `None` value pointer removes the line limit.
                SCROLLBACK_MAX_LINES as set_scrollback_max_lines
            }
        }
        ResizePullScrollback: bool {
            set {
                /// Set whether a resize may pull rows out of scrollback back into the
                /// active area.
                ///
                /// When true, growing rows reveals scrollback if the cursor is on the
                /// bottom row, and a column reflow that needs fewer rows reveals
                /// scrollback as well. When false, growing rows always appends blank rows
                /// at the bottom and a column reflow keeps the top of the active area on
                /// the same content, so a line that is fully in scrollback stays there. A
                /// soft-wrapped line with at least one row still in the active area may
                /// still unwrap back into view.
                ///
                /// Set this to false when the pty keeps its own screen buffer without
                /// scrollback, since it cannot pull rows back and will otherwise disagree
                /// with the terminal about the screen contents after a resize. Windows
                /// `ConPTY` is the motivating case.
                ///
                /// This is preserved across a full reset (RIS).
                RESIZE_PULL_SCROLLBACK as enable_resize_pull_scrollback (required)
            }
        }
    }
}

keys! {
    /// Methods related to the cursor.
    impl<'alloc> TerminalView<'alloc> {
        tags get = TerminalData, set = TerminalOption;

        CursorX: u16 {
            get {
                /// Get the cursor column position (0-indexed).
                CURSOR_X as cursor_x
            }
        }
        CursorY: u16 {
            get {
                /// Get the cursor row position within the active area (0-indexed).
                CURSOR_Y as cursor_y
            }
        }
        CursorAtPrompt: bool {
            get {
                /// Whether the cursor is currently at a semantic shell prompt or input
                /// area.
                ///
                /// This depends on semantic prompt markers such as OSC 133. Returns false
                /// when semantic prompt information is unavailable or the alternate
                /// screen is active.
                CURSOR_AT_PROMPT as is_cursor_at_prompt
            }
        }
        CursorPendingWrap: bool {
            get {
                /// Get whether the cursor has a pending wrap (next print will soft-wrap).
                CURSOR_PENDING_WRAP as is_cursor_pending_wrap
            }
        }
        CursorVisible: bool {
            get {
                /// Get whether the cursor is visible (DEC mode 25).
                CURSOR_VISIBLE as is_cursor_visible
            }
        }
        CursorVisualStyle: crate::style::Style = ffi::Style {
            get {
                /// Get the current SGR style of the cursor.
                ///
                /// This is the style that will be applied to newly printed characters.
                CURSOR_SGR_STYLE as cursor_visual_style
            }
        }
        DefaultCursorStyle: super::CursorStyle {
            set {
                /// Set the default cursor style used by DECSCUSR reset (CSI 0 q).
                ///
                /// Passing `None` resets to libghostty's built-in block cursor default.
                DEFAULT_CURSOR_STYLE as set_default_cursor_style
            }
        }
        DefaultCursorBlink: bool {
            set {
                /// Set whether the default cursor blinks when reset by DECSCUSR (CSI 0 q).
                ///
                /// Passing `None` resets to libghostty's built-in non-blinking default.
                DEFAULT_CURSOR_BLINK as enable_default_cursor_blink
            }
        }
    }
}

// =================================
// Special cases
// =================================

/// Key type for [`TerminalView<'alloc>`].
///
/// Corresponding getter: [`TerminalView<'alloc>::memory_usage`].
#[derive(Debug, Clone, Copy)]
pub struct MemoryUsage;
impl Sealed for MemoryUsage {}
impl Key<TerminalView<'_>> for MemoryUsage {
    type Seed = ();
    type CVal = ffi::TerminalMemoryUsage;
    type Value<'src> = super::MemoryUsage;
}
impl Getter<TerminalView<'_>> for MemoryUsage {
    const TAG: std::ffi::c_int = ffi::TerminalData::MEMORY_USAGE;

    fn from_cval<'src>(
        _: &'src TerminalView<'_>,
        v: Self::CVal,
    ) -> crate::error::Result<Option<Self::Value<'src>>> {
        super::MemoryUsage::from_raw(v).map(Some)
    }
    fn init_cval((): Self::Seed) -> MaybeUninit<Self::CVal> {
        MaybeUninit::new(ffi::sized!(Self::CVal))
    }
}
