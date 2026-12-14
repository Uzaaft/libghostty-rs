//! Encode key events with the legacy encoding or the Kitty keyboard protocol.
//!
//! Encode key events into terminal escape sequences, with the legacy encoding
//! or the Kitty Keyboard Protocol.
//!
//! An encoder has to follow the terminal's modes. If you have a terminal, call
//! [`Encoder::set_options_from_terminal`] before you encode. You don't need
//! a terminal to use this, but then you set the options yourself.
//!
//! The [Input guide] explains which modes matter and when to sync them.
//!
#![doc = crate::guide_ref!("Input guide", "input")]
//!
//! # Example
//!
//! ```rust
//! use libghostty_vt::key;
//! # use libghostty_vt::error::Error;
//!
//! # fn main() -> Result<(), Error> {
//! // Create encoder
//! let mut encoder = key::Encoder::new()?;
//!
//! // Enable Kitty keyboard protocol with all features
//! encoder.set_kitty_flags(key::KittyKeyFlags::ALL);
//!
//! // Create and configure key event for Ctrl+C press
//! let mut event = key::Event::new()?;
//! event
//!     .set_action(key::Action::Press)
//!     .set_key(key::Key::C)
//!     .set_mods(key::Mods::CTRL)
//!     .set_unshifted_codepoint('c');
//!
//! // Encode the key event
//! let mut buf = [0u8; 128];
//! let len = encoder.encode(&event, &mut buf)?;
//!
//! // Use the encoded sequence (e.g., write to terminal)
//! println!("{}", buf[0..len].escape_ascii());
//! # Ok(()) }
//! ```
use std::mem::MaybeUninit;

use crate::{
    Error,
    alloc::{Allocator, Object},
    error::{Result, from_result, from_result_with_len},
    ffi::{self, KeyEncoderOption as Opt},
    terminal::Terminal,
};

#[doc(inline)]
pub use ffi::KeyEventWin32 as Win32;

/// Key encoder that converts key events into terminal escape sequences.
#[derive(Debug)]
pub struct Encoder<'alloc>(Object<'alloc, ffi::KeyEncoderImpl>);

impl<'alloc> Encoder<'alloc> {
    /// Create a new key encoder instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new key encoder instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        crate::sys::GATE.freeze();

        let mut raw: ffi::KeyEncoder = std::ptr::null_mut();
        let result = unsafe { ffi::ghostty_key_encoder_new(alloc, &raw mut raw) };
        from_result(result)?;
        Ok(Self(Object::new(raw)?))
    }

    unsafe fn setopt(
        &mut self,
        option: ffi::KeyEncoderOption::Type,
        value: *const std::ffi::c_void,
    ) {
        crate::sys::GATE.freeze();
        unsafe { ffi::ghostty_key_encoder_set(self.0.as_raw(), option, value) };
    }

    /// Encode a key event into a terminal escape sequence.
    ///
    /// Converts a key event into the appropriate terminal escape sequence
    /// based on the encoder's current options.
    ///
    /// Not all key events produce output. For example, unmodified modifier
    /// keys typically don't generate escape sequences. Check the returned
    /// `Vec` to determine if any data was written.
    pub fn encode_to_vec(&mut self, event: &Event, vec: &mut Vec<u8>) -> Result<()> {
        let written = match self.encode_to_uninit_buf(event, vec.spare_capacity_mut()) {
            Ok(v) => Ok(v),
            Err(Error::OutOfSpace { required }) => {
                // `required` is the whole encoding, and `reserve` counts from
                // `len`, not from the end of the current capacity, so ask for
                // all of it. Subtracting the spare capacity undershoots
                // whenever the vector isn't full, and the retry fails again.
                vec.reserve(required);
                self.encode_to_uninit_buf(event, vec.spare_capacity_mut())
            }
            Err(e) => Err(e),
        };

        // SAFETY: A successful call to `encode_to_uninit_buf` assures us
        // that a `written` number of bytes have been initialized.
        unsafe { vec.set_len(vec.len() + written?) };
        Ok(())
    }

    /// Encode a key event into a terminal escape sequence.
    ///
    /// Converts a key event into the appropriate terminal escape sequence
    /// based on the encoder's current options. The sequence is written to
    /// the provided buffer.
    ///
    /// Not all key events produce output. For example, unmodified modifier
    /// keys typically don't generate escape sequences. Check the returned
    /// `usize` to determine if any data was written.
    ///
    /// If the output buffer is too small, this returns
    /// `Err(Error::OutOfSpace { required })` where `required` is the required
    /// buffer size. The caller can then allocate a larger buffer and call
    /// the method again.
    pub fn encode(&mut self, event: &Event, buf: &mut [u8]) -> Result<usize> {
        // SAFETY: It is always safe to reinterpret T as a MaybeUninit<T>.
        self.encode_to_uninit_buf(event, unsafe {
            std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast(), buf.len())
        })
    }

    fn encode_to_uninit_buf(
        &mut self,
        event: &Event,
        buf: &mut [MaybeUninit<u8>],
    ) -> Result<usize> {
        crate::sys::GATE.freeze();

        let mut written: usize = 0;
        let result = unsafe {
            ffi::ghostty_key_encoder_encode(
                self.0.as_raw(),
                event.inner.as_raw(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                &raw mut written,
            )
        };
        from_result_with_len(result, written)
    }

    /// Set encoder options from a terminal's current state.
    ///
    /// Reads the terminal's current modes and flags and applies them to the
    /// encoder's options. This sets cursor key application mode, keypad mode,
    /// alt escape prefix, modifyOtherKeys state, and Kitty keyboard protocol
    /// flags from the terminal state.
    ///
    /// Note that the `macos_option_as_alt` option cannot be determined from
    /// terminal state and is reset to [`OptionAsAlt::False`] by this call.
    /// Use [`Encoder::set_macos_option_as_alt`] to set it afterward if needed.
    /// The same goes for [`Encoder::set_win32_input`], which this call resets
    /// to false.
    pub fn set_options_from_terminal(&mut self, terminal: &Terminal<'_>) -> &mut Self {
        crate::sys::GATE.freeze();
        unsafe {
            ffi::ghostty_key_encoder_set_from_terminal(self.0.as_raw(), terminal.inner.as_raw());
        }
        self
    }

    /// Set terminal DEC mode 1: cursor key application mode.
    pub fn set_cursor_key_application(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(
                Opt::CURSOR_KEY_APPLICATION,
                std::ptr::from_ref(&value).cast(),
            );
        }
        self
    }
    /// Set terminal DEC mode 66: keypad key application mode.
    pub fn set_keypad_key_application(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(
                Opt::KEYPAD_KEY_APPLICATION,
                std::ptr::from_ref(&value).cast(),
            );
        }
        self
    }
    /// Set terminal DEC mode 1035: ignore keypad with numlock.
    pub fn set_ignore_keypad_with_numlock(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(
                Opt::IGNORE_KEYPAD_WITH_NUMLOCK,
                std::ptr::from_ref(&value).cast(),
            );
        }
        self
    }
    /// Set terminal DEC mode 1036: alt sends escape prefix.
    pub fn set_alt_esc_prefix(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(Opt::ALT_ESC_PREFIX, std::ptr::from_ref(&value).cast());
        }
        self
    }
    /// Set xterm modifyOtherKeys mode 2.
    pub fn set_modify_other_keys_state_2(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(
                Opt::MODIFY_OTHER_KEYS_STATE_2,
                std::ptr::from_ref(&value).cast(),
            );
        }
        self
    }
    /// Set Kitty keyboard protocol flags.
    pub fn set_kitty_flags(&mut self, value: KittyKeyFlags) -> &mut Self {
        let value = value.bits();
        unsafe {
            self.setopt(Opt::KITTY_FLAGS, std::ptr::from_ref(&value).cast());
        }
        self
    }
    /// Set macOS option-as-alt setting.
    pub fn set_macos_option_as_alt(&mut self, value: OptionAsAlt) -> &mut Self {
        unsafe {
            self.setopt(Opt::MACOS_OPTION_AS_ALT, std::ptr::from_ref(&value).cast());
        }
        self
    }
    /// Backarrow key mode.
    ///
    /// See <https://vt100.net/dec/ek-vt3xx-tp-002.pdf> page 170.
    ///
    /// If `false` (the default), `backspace` emits 0x7f.
    /// If `true`, `backspace` emits 0x08.
    pub fn set_backarrow_key_mode(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(Opt::BACKARROW_KEY_MODE, std::ptr::from_ref(&value).cast());
        }
        self
    }
    /// win32-input-mode (default: false).
    ///
    /// Encode every key event as a Windows key record in the form
    /// `CSI Vk ; Sc ; Uc ; Kd ; Cs ; Rc _` according to the spec here:
    /// <https://github.com/microsoft/terminal/blob/main/doc/specs/%234999%20-%20Improved%20keyboard%20handling%20in%20Conpty.md>
    ///
    /// Nonzero Kitty keyboard flags take precedence over this option, as
    /// in Windows Terminal. ConPTY keeps mode 9001 set for the life of the
    /// console, so otherwise a program there could never use the Kitty
    /// protocol.
    ///
    /// [`Encoder::set_options_from_terminal`] never enables this option,
    /// even if the terminal has mode 9001 set, and resets it to false.
    /// This is because Windows consoles unconditionally set mode 9001,
    /// but programs running within the consoles can choose to enable
    /// `ENABLE_VIRTUAL_TERMINAL_INPUT` on the console which would mean they
    /// want higher fidelity raw input bytes. The terminal state alone can't
    /// know this, so the caller must figure this out.
    pub fn set_win32_input(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(Opt::WIN32_INPUT, std::ptr::from_ref(&value).cast());
        }
        self
    }
}

impl Drop for Encoder<'_> {
    fn drop(&mut self) {
        crate::sys::GATE.freeze();
        unsafe { ffi::ghostty_key_encoder_free(self.0.as_raw()) }
    }
}

/// Keyboard input event containing information about the physical key pressed,
/// modifiers, and generated text.
#[derive(Debug)]
pub struct Event<'alloc> {
    inner: Object<'alloc, ffi::KeyEventImpl>,
    text: Option<String>,
}

impl<'alloc> Event<'alloc> {
    /// Create a new key event instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new key event instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        crate::sys::GATE.freeze();

        let mut raw: ffi::KeyEvent = std::ptr::null_mut();
        let result = unsafe { ffi::ghostty_key_event_new(alloc, &raw mut raw) };
        from_result(result)?;
        Ok(Self {
            inner: Object::new(raw)?,
            text: None,
        })
    }

    /// Set the key action (press, release, repeat).
    pub fn set_action(&mut self, action: Action) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_key_event_set_action(self.inner.as_raw(), action.into()) };
        self
    }

    /// Get the key action (press, release, repeat).
    #[must_use]
    pub fn action(&self) -> Action {
        crate::sys::GATE.freeze();

        Action::try_from(unsafe { ffi::ghostty_key_event_get_action(self.inner.as_raw()) })
            .unwrap_or(Action::Press)
    }

    /// Set the physical key code.
    pub fn set_key(&mut self, key: Key) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_key_event_set_key(self.inner.as_raw(), key.into()) };
        self
    }

    /// Get the physical key code.
    #[must_use]
    pub fn key(&self) -> Key {
        crate::sys::GATE.freeze();

        Key::try_from(unsafe { ffi::ghostty_key_event_get_key(self.inner.as_raw()) })
            .unwrap_or(Key::Unidentified)
    }

    /// Set the modifier keys bitmask.
    pub fn set_mods(&mut self, mods: Mods) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_key_event_set_mods(self.inner.as_raw(), mods.bits()) };
        self
    }

    /// Get the modifier keys bitmask.
    #[must_use]
    pub fn mods(&self) -> Mods {
        crate::sys::GATE.freeze();

        Mods::from_bits_retain(unsafe { ffi::ghostty_key_event_get_mods(self.inner.as_raw()) })
    }

    /// Set the consumed modifiers bitmask.
    pub fn set_consumed_mods(&mut self, mods: Mods) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_key_event_set_consumed_mods(self.inner.as_raw(), mods.bits()) };
        self
    }

    /// Get the consumed modifiers bitmask.
    #[must_use]
    pub fn consumed_mods(&self) -> Mods {
        Mods::from_bits_retain(unsafe {
            crate::sys::GATE.freeze();
            ffi::ghostty_key_event_get_consumed_mods(self.inner.as_raw())
        })
    }

    /// Set whether the key event is part of a composition sequence.
    pub fn set_composing(&mut self, composing: bool) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_key_event_set_composing(self.inner.as_raw(), composing) };
        self
    }

    /// Get whether the key event is part of a composition sequence.
    #[must_use]
    pub fn is_composing(&self) -> bool {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_key_event_get_composing(self.inner.as_raw()) }
    }

    /// Set the UTF-8 text generated by the key for the current keyboard layout.
    ///
    /// Must contain the unmodified character before any Ctrl/Meta transformations.
    /// The encoder derives modifier sequences from the logical key and mods
    /// bitmask, not from this text. Do not pass C0 control characters
    /// (U+0000-U+001F, U+007F) or platform function key codes (e.g. macOS PUA
    /// U+F700-U+F8FF); pass NULL instead and let the encoder use the logical key.
    ///
    /// The event makes an internal copy of the text since the C API
    /// may reuse it without any rigid lifetime guarantees.
    pub fn set_utf8<S: Into<String>>(&mut self, text: Option<S>) -> &mut Self {
        self.text = text.map(Into::into);

        crate::sys::GATE.freeze();
        match &self.text {
            Some(text) => unsafe {
                ffi::ghostty_key_event_set_utf8(
                    self.inner.as_raw(),
                    ffi::String::from(text.as_str().as_bytes()),
                );
            },
            None => unsafe {
                ffi::ghostty_key_event_set_utf8(self.inner.as_raw(), ffi::String::default());
            },
        }
        self
    }

    /// Get the UTF-8 text generated by the key event.
    pub fn utf8(&mut self) -> Option<&str> {
        // We actually sidestep the `ghostty_key_event_get_utf8` method to
        // avoid unclear lifetimes. See `set_utf8`.
        self.text.as_deref()
    }

    /// Set the unshifted Unicode codepoint.
    pub fn set_unshifted_codepoint(&mut self, codepoint: char) -> &mut Self {
        crate::sys::GATE.freeze();
        unsafe {
            ffi::ghostty_key_event_set_unshifted_codepoint(self.inner.as_raw(), codepoint.into());
        }
        self
    }

    /// Get the unshifted Unicode codepoint.
    #[must_use]
    pub fn unshifted_codepoint(&self) -> char {
        crate::sys::GATE.freeze();
        unsafe {
            char::from_u32_unchecked(ffi::ghostty_key_event_get_unshifted_codepoint(
                self.inner.as_raw(),
            ))
        }
    }

    /// Set the key as a Windows keyboard reported it.
    ///
    /// Only the encoder's [`Encoder::set_win32_input`] option uses these
    /// values. [`Win32`] describes each field and the window message
    /// it comes from. The struct is copied, and setting a zeroed struct clears
    /// the values.
    ///
    /// For each value that is set, the encoder uses it in the record in place of
    /// the value it would work out:
    ///
    /// - `virtual_key`: the record has this code. A key the encoder has no code
    ///   for, such as [`Key::Unidentified`], now gets a record too. The key
    ///   event's text goes in that record when it is a single character, unless
    ///   the code is `VK_PROCESSKEY` (0xE5). Windows gives that code to a key an
    ///   input method used, and text from an input method is written as plain
    ///   text instead.
    /// - `scan_code`: the record has this code, and `extended` decides whether
    ///   it is marked as an extended key.
    /// - `unicode_char`: the record has this character, when `has_unicode_char`
    ///   is true. Without it, the encoder works the character out, using
    ///   `virtual_key` if it is set.
    ///
    /// Windows repeats the key's character in its release, so give the release
    /// the character of the press too. A release without one gets the character
    /// the encoder works out.
    ///
    /// In a window procedure, the values come from the key's message and the
    /// character messages that `TranslateMessage()` posts after it. Most keys
    /// type one UTF-16 unit, but a character such as an emoji is two, and
    /// Windows posts one message for each. Take every one of them out of the
    /// queue, or the rest are handled a second time as ordinary text.
    ///
    /// Returns `Err(Error::InvalidValue)` if `virtual_key` or `scan_code` is
    /// above 0xFF. On error the event is not changed.
    ///
    /// # Example
    ///
    /// Ctrl with the "#" key of a German keyboard types the control
    /// character 0x1C. The encoder can't work out either the code or the
    /// character for this key, so both come from Windows:
    ///
    /// ```rust
    /// use libghostty_vt::key;
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let mut encoder = key::Encoder::new()?;
    /// encoder.set_win32_input(true);
    ///
    /// let mut event = key::Event::new()?;
    /// event
    ///     .set_action(key::Action::Press)
    ///     .set_mods(key::Mods::CTRL)
    ///     .set_win32(key::Win32 {
    ///         virtual_key: 0xBF, // VK_OEM_2
    ///         scan_code: 0x2B,
    ///         has_unicode_char: true,
    ///         unicode_char: 0x1C,
    ///         ..Default::default()
    ///     })?;
    ///
    /// let mut buf = [0u8; 128];
    /// let len = encoder.encode(&event, &mut buf)?;
    /// // Vk ; Sc ; Uc ; Kd (pressed) ; Cs (left Ctrl) ; Rc (repeat count)
    /// assert_eq!(&buf[..len], b"\x1b[191;43;28;1;8;1_");
    /// # Ok(()) }
    /// ```
    pub fn set_win32(&mut self, win32: Win32) -> Result<&mut Self> {
        crate::sys::GATE.freeze();

        let result = unsafe { ffi::ghostty_key_event_set_win32(self.inner.as_raw(), win32) };
        from_result(result)?;
        Ok(self)
    }

    /// Get the key as a Windows keyboard reported it.
    ///
    /// Returns the values last set with [`Event::set_win32`], or a zeroed
    /// struct if none were set.
    #[must_use]
    pub fn win32(&self) -> Win32 {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_key_event_get_win32(self.inner.as_raw()) }
    }
}

impl Drop for Event<'_> {
    fn drop(&mut self) {
        crate::sys::GATE.freeze();
        unsafe { ffi::ghostty_key_event_free(self.inner.as_raw()) }
    }
}

#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[non_exhaustive]
#[expect(missing_docs, reason = "self-explanatory")]
pub enum Key {
    Unidentified = 0,
    Backquote = 1,
    Backslash = 2,
    BracketLeft = 3,
    BracketRight = 4,
    Comma = 5,
    Digit0 = 6,
    Digit1 = 7,
    Digit2 = 8,
    Digit3 = 9,
    Digit4 = 10,
    Digit5 = 11,
    Digit6 = 12,
    Digit7 = 13,
    Digit8 = 14,
    Digit9 = 15,
    Equal = 16,
    IntlBackslash = 17,
    IntlRo = 18,
    IntlYen = 19,
    A = 20,
    B = 21,
    C = 22,
    D = 23,
    E = 24,
    F = 25,
    G = 26,
    H = 27,
    I = 28,
    J = 29,
    K = 30,
    L = 31,
    M = 32,
    N = 33,
    O = 34,
    P = 35,
    Q = 36,
    R = 37,
    S = 38,
    T = 39,
    U = 40,
    V = 41,
    W = 42,
    X = 43,
    Y = 44,
    Z = 45,
    Minus = 46,
    Period = 47,
    Quote = 48,
    Semicolon = 49,
    Slash = 50,
    AltLeft = 51,
    AltRight = 52,
    Backspace = 53,
    CapsLock = 54,
    ContextMenu = 55,
    ControlLeft = 56,
    ControlRight = 57,
    Enter = 58,
    MetaLeft = 59,
    MetaRight = 60,
    ShiftLeft = 61,
    ShiftRight = 62,
    Space = 63,
    Tab = 64,
    Convert = 65,
    KanaMode = 66,
    NonConvert = 67,
    Delete = 68,
    End = 69,
    Help = 70,
    Home = 71,
    Insert = 72,
    PageDown = 73,
    PageUp = 74,
    ArrowDown = 75,
    ArrowLeft = 76,
    ArrowRight = 77,
    ArrowUp = 78,
    NumLock = 79,
    Numpad0 = 80,
    Numpad1 = 81,
    Numpad2 = 82,
    Numpad3 = 83,
    Numpad4 = 84,
    Numpad5 = 85,
    Numpad6 = 86,
    Numpad7 = 87,
    Numpad8 = 88,
    Numpad9 = 89,
    NumpadAdd = 90,
    NumpadBackspace = 91,
    NumpadClear = 92,
    NumpadClearEntry = 93,
    NumpadComma = 94,
    NumpadDecimal = 95,
    NumpadDivide = 96,
    NumpadEnter = 97,
    NumpadEqual = 98,
    NumpadMemoryAdd = 99,
    NumpadMemoryClear = 100,
    NumpadMemoryRecall = 101,
    NumpadMemoryStore = 102,
    NumpadMemorySubtract = 103,
    NumpadMultiply = 104,
    NumpadParenLeft = 105,
    NumpadParenRight = 106,
    NumpadSubtract = 107,
    NumpadSeparator = 108,
    NumpadUp = 109,
    NumpadDown = 110,
    NumpadRight = 111,
    NumpadLeft = 112,
    NumpadBegin = 113,
    NumpadHome = 114,
    NumpadEnd = 115,
    NumpadInsert = 116,
    NumpadDelete = 117,
    NumpadPageUp = 118,
    NumpadPageDown = 119,
    Escape = 120,
    F1 = 121,
    F2 = 122,
    F3 = 123,
    F4 = 124,
    F5 = 125,
    F6 = 126,
    F7 = 127,
    F8 = 128,
    F9 = 129,
    F10 = 130,
    F11 = 131,
    F12 = 132,
    F13 = 133,
    F14 = 134,
    F15 = 135,
    F16 = 136,
    F17 = 137,
    F18 = 138,
    F19 = 139,
    F20 = 140,
    F21 = 141,
    F22 = 142,
    F23 = 143,
    F24 = 144,
    F25 = 145,
    Fn = 146,
    FnLock = 147,
    PrintScreen = 148,
    ScrollLock = 149,
    Pause = 150,
    BrowserBack = 151,
    BrowserFavorites = 152,
    BrowserForward = 153,
    BrowserHome = 154,
    BrowserRefresh = 155,
    BrowserSearch = 156,
    BrowserStop = 157,
    Eject = 158,
    LaunchApp1 = 159,
    LaunchApp2 = 160,
    LaunchMail = 161,
    MediaPlayPause = 162,
    MediaSelect = 163,
    MediaStop = 164,
    MediaTrackNext = 165,
    MediaTrackPrevious = 166,
    Power = 167,
    Sleep = 168,
    AudioVolumeDown = 169,
    AudioVolumeMute = 170,
    AudioVolumeUp = 171,
    WakeUp = 172,
    Copy = 173,
    Cut = 174,
    Paste = 175,
}

/// Key event action type.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[non_exhaustive]
pub enum Action {
    /// Key was pressed.
    Press = ffi::KeyAction::PRESS,
    /// Key was released.
    Release = ffi::KeyAction::RELEASE,
    /// Key is being repeated (held down).
    Repeat = ffi::KeyAction::REPEAT,
}

/// macOS option key behavior.
///
/// Determines whether the "option" key on macOS is treated as "alt" or not.
/// See the Ghostty `macos-option-as-alt` configuration option for more details.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
pub enum OptionAsAlt {
    /// Option key is not treated as alt.
    False = ffi::OptionAsAlt::FALSE,
    /// Option key is treated as alt.
    True = ffi::OptionAsAlt::TRUE,
    /// Only left option key is treated as alt.
    Left = ffi::OptionAsAlt::LEFT,
    /// Only right option key is treated as alt.
    Right = ffi::OptionAsAlt::RIGHT,
}

bitflags::bitflags! {
    /// Keyboard modifier keys bitmask.
    ///
    /// A bitmask representing all keyboard modifiers. This tracks which modifier
    /// keys are pressed and, where supported by the platform, which side (left or
    /// right) of each modifier is active.
    ///
    /// Modifier side bits are only meaningful when the corresponding modifier bit
    /// is set. Not all platforms support distinguishing between left and right
    /// modifier keys and Ghostty is built to expect that some platforms may not
    /// provide this information.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Mods: u16 {
        /// Shift key is pressed.
        const SHIFT = ffi::MODS_SHIFT;
        /// Alt key is pressed.
        const ALT = ffi::MODS_ALT;
        /// Control key is pressed.
        const CTRL = ffi::MODS_CTRL;
        /// Super/Command/Windows key is pressed.
        const SUPER = ffi::MODS_SUPER;
        /// Caps Lock is active.
        const CAPS_LOCK = ffi::MODS_CAPS_LOCK;
        /// Num Lock is active.
        const NUM_LOCK = ffi::MODS_NUM_LOCK;
        /// Right Shift is pressed (unset = left, set = right).
        ///
        /// Only valid when [`Mods::SHIFT`] is set.
        const SHIFT_SIDE = ffi::MODS_SHIFT_SIDE;
        /// Right Alt is pressed (unset = left, set = right).
        ///
        /// Only valid when [`Mods::ALT`] is set.
        const ALT_SIDE = ffi::MODS_ALT_SIDE;
        /// Right Control is pressed (unset = left, set = right).
        ///
        /// Only valid when [`Mods::CTRL`] is set.
        const CTRL_SIDE = ffi::MODS_CTRL_SIDE;
        /// Right Super is pressed (unset = left, set = right).
        ///
        /// Only valid when [`Mods::SUPER`] is set.
        const SUPER_SIDE = ffi::MODS_SUPER_SIDE;
    }

    /// Kitty keyboard protocol flags.
    ///
    /// Bitflags representing the various modes of the Kitty keyboard protocol.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct KittyKeyFlags: u8 {
        /// Kitty keyboard protocol disabled (all flags off).
        const DISABLED = ffi::KITTY_KEY_DISABLED;
        /// Disambiguate escape codes.
        const DISAMBIGUATE = ffi::KITTY_KEY_DISAMBIGUATE;
        /// Report key press and release events.
        const REPORT_EVENTS = ffi::KITTY_KEY_REPORT_EVENTS;
        /// Report alternate key codes.
        const REPORT_ALTERNATES = ffi::KITTY_KEY_REPORT_ALTERNATES;
        /// Report all key events including those normally handled by the terminal.
        const REPORT_ALL = ffi::KITTY_KEY_REPORT_ALL;
        /// Report associated text with key events
        const REPORT_ASSOCIATED = ffi::KITTY_KEY_REPORT_ASSOCIATED;
        /// All Kitty keyboard protocol flags enabled
        const ALL = ffi::KITTY_KEY_ALL;
    }
}

#[cfg(all(test, not(miri)))]
mod tests {
    use super::*;

    /// `encode_to_vec` appends to a vector that already holds bytes and has
    /// some spare capacity, just not enough for the encoding. The retry must
    /// grow it by the whole encoding, not by what the spare capacity lacks.
    #[test]
    fn encode_to_vec_grows_a_partly_filled_vec() {
        let mut encoder = Encoder::new().unwrap();
        let mut event = Event::new().unwrap();
        // Ctrl+Up in the legacy encoding is CSI 1;5A: 6 bytes.
        event
            .set_action(Action::Press)
            .set_key(Key::ArrowUp)
            .set_mods(Mods::CTRL);

        let mut vec = Vec::with_capacity(8);
        vec.extend_from_slice(b"abcd");
        // The premise: not full, but too little room for the 6 bytes.
        assert!((1..6).contains(&(vec.capacity() - vec.len())));

        encoder.encode_to_vec(&event, &mut vec).unwrap();
        assert_eq!(vec, b"abcd\x1b[1;5A");
    }
}
