//! Encoding mouse events into terminal escape sequences.
//!
//! Supports X10, UTF-8, SGR, urxvt, and SGR-Pixels mouse protocols.
//!
//! # Basic Usage
//!
//!  1. Create an encoder instance with [`Encoder::new`].
//!  2. Configure encoder options with the various `Encoder::with_*` methods
//!     or [`Encoder::set_options_from_terminal`].
//!  3. For each mouse event:
//!     *  Create a mouse event with [`Event::new`] (or reuse an old one).
//!     *  Set event properties (action, button, modifiers, position).
//!     *  Encode with [`Encoder::encode_to_vec`] (with a growable `Vec` buffer)
//!        or [`Encoder::encode`] (with a fixed byte buffer).

use std::mem::MaybeUninit;

use crate::{
    alloc::{Allocator, Object},
    error::{Error, Result, from_result, from_result_with_len},
    ffi::{self, MouseEncoderOption as Opt},
    key,
    terminal::TerminalView,
};

#[doc(inline)]
pub use ffi::MousePosition as Position;

/// Mouse encoder that converts normalized mouse events into
/// terminal escape sequences.
#[derive(Debug)]
pub struct Encoder<'alloc>(Object<'alloc, ffi::MouseEncoderImpl>);

impl<'alloc> Encoder<'alloc> {
    /// Create a new mouse encoder instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new mouse encoder instance with a custom allocator.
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

        let mut raw: ffi::MouseEncoder = std::ptr::null_mut();
        let result = unsafe { ffi::ghostty_mouse_encoder_new(alloc, &raw mut raw) };
        from_result(result)?;
        Ok(Self(Object::new(raw)?))
    }

    unsafe fn setopt(
        &mut self,
        option: ffi::MouseEncoderOption::Type,
        value: *const std::ffi::c_void,
    ) -> ffi::Result::Type {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_mouse_encoder_set(self.0.as_raw(), option, value) }
    }

    /// Encode a key event into a terminal escape sequence.
    ///
    /// Converts a key event into the appropriate terminal escape sequence
    /// based on the encoder's current options. The provided `Vec` byte buffer
    /// will be grown automatically if more capacity is needed.
    ///
    /// Not all key events produce output. For example, unmodified modifier
    /// keys typically don't generate escape sequences. Check the returned
    /// `usize` to determine if any data was written.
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

    /// Encode a mouse event into a terminal escape sequence.
    ///
    /// Not all mouse events produce output. In such cases this returns `Ok(0)`.
    ///
    /// If the output buffer is too small, this returns
    /// `Err(Error::OutOfSpace { required })` where `required` is the required size.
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
            ffi::ghostty_mouse_encoder_encode(
                self.0.as_raw(),
                event.0.as_raw(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                &raw mut written,
            )
        };
        from_result_with_len(result, written)
    }

    /// Set encoder options from a terminal's current state.
    ///
    /// This sets tracking mode and output format from terminal state.
    /// It does not modify size or any-button state.
    ///
    /// If the terminal's tracking mode or format differs from the encoder's,
    /// the encoder also forgets the cell remembered by
    /// [`Self::set_track_last_cell`], so the next motion event is
    /// written even if it's in that cell. If neither differs, the encoder keeps
    /// the remembered cell. You can call this before every event.
    pub fn set_options_from_terminal(&mut self, terminal: &TerminalView<'_>) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe {
            ffi::ghostty_mouse_encoder_set_from_terminal(self.0.as_raw(), terminal.as_raw());
        }
        self
    }
    /// Set mouse tracking mode.
    ///
    /// Changing it forgets the cell remembered by [`Self::set_track_last_cell`].
    pub fn set_tracking_mode(&mut self, value: TrackingMode) -> &mut Self {
        unsafe {
            self.setopt(Opt::EVENT, std::ptr::from_ref(&value).cast());
        }
        self
    }
    /// Set mouse output format.
    ///
    /// Changing it forgets the cell remembered by [`Self::set_track_last_cell`].
    pub fn set_format(&mut self, value: Format) -> &mut Self {
        unsafe {
            self.setopt(Opt::FORMAT, std::ptr::from_ref(&value).cast());
        }
        self
    }
    /// Set renderer size context.
    ///
    /// Changing it forgets the cell remembered by
    /// [`Self::set_track_last_cell`]. Setting the size it
    /// already has does nothing, so it's fine to set it before every event.
    ///
    /// Returns [`Error::InvalidValue`] if either cell dimension is zero.
    /// On error, the encoder keeps its previous size.
    pub fn set_size(&mut self, value: EncoderSize) -> Result<&mut Self> {
        let raw: ffi::MouseEncoderSize = value.into();
        from_result(unsafe { self.setopt(Opt::SIZE, std::ptr::from_ref(&raw).cast()) })?;
        Ok(self)
    }
    /// Set whether any mouse button is currently pressed.
    pub fn set_any_button_pressed(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(Opt::ANY_BUTTON_PRESSED, std::ptr::from_ref(&value).cast());
        }
        self
    }
    /// Set whether to skip motion events that stay in the same cell (default: false).
    ///
    /// When this is on, the encoder remembers the cell of the last event it
    /// wrote, and writes nothing for a motion event in that same cell. Motion
    /// is reported only when the pointer moves to a different cell. This is
    /// what xterm and Ghostty do, and it's what most programs expect. Turn it
    /// on unless you have a reason not to.
    ///
    /// The SGR-Pixels format reports positions in pixels rather than cells,
    /// so this option has no effect on it. Every motion event is written.
    ///
    /// The encoder forgets the remembered cell when the tracking mode, the
    /// format or the size changes, so the first motion after a change is
    /// always written. Setting an option to the value it already has doesn't
    /// count as a change. Turning this option off, or calling
    /// [`Self::reset`], forgets it too.
    ///
    /// That means you can sync the encoder before every event safely:
    ///
    /// ```
    /// # use libghostty_vt::{Terminal, mouse::{Encoder, EncoderSize, Event}};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let terminal = Terminal::new(80, 24)?;
    /// # let mut encoder = Encoder::new()?;
    /// # let event = Event::new()?;
    /// # let size = EncoderSize {
    /// #     screen_width: 800, screen_height: 480,
    /// #     cell_width: 10, cell_height: 20,
    /// #     padding_top: 0, padding_bottom: 0, padding_left: 0, padding_right: 0,
    /// # };
    /// # let mut buf = [0; 128];
    /// encoder.set_track_last_cell(true);
    ///
    /// // For each mouse event:
    /// encoder.set_options_from_terminal(&terminal);
    /// encoder.set_size(size)?;
    /// let written = encoder.encode(&event, &mut buf)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn set_track_last_cell(&mut self, value: bool) -> &mut Self {
        unsafe {
            self.setopt(Opt::TRACK_LAST_CELL, std::ptr::from_ref(&value).cast());
        }
        self
    }

    /// Reset internal encoder state.
    ///
    /// This clears motion deduplication state (last tracked cell).
    pub fn reset(&mut self) {
        crate::sys::GATE.freeze();
        unsafe { ffi::ghostty_mouse_encoder_reset(self.0.as_raw()) };
    }
}

impl Drop for Encoder<'_> {
    fn drop(&mut self) {
        crate::sys::GATE.freeze();
        unsafe { ffi::ghostty_mouse_encoder_free(self.0.as_raw()) }
    }
}

/// Normalized mouse input event containing action, button, modifiers, and
/// surface-space position.
#[derive(Debug)]
pub struct Event<'alloc>(Object<'alloc, ffi::MouseEventImpl>);

impl<'alloc> Event<'alloc> {
    /// Create a new mouse event instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new mouse event instance with a custom allocator.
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

        let mut raw: ffi::MouseEvent = std::ptr::null_mut();
        let result = unsafe { ffi::ghostty_mouse_event_new(alloc, &raw mut raw) };
        from_result(result)?;
        Ok(Self(Object::new(raw)?))
    }

    /// Set the event action.
    pub fn set_action(&mut self, action: Action) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe {
            ffi::ghostty_mouse_event_set_action(self.0.as_raw(), action as ffi::MouseAction::Type);
        }
        self
    }

    /// Get the event action.
    #[must_use]
    pub fn action(&self) -> Action {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_mouse_event_get_action(self.0.as_raw()) }
            .try_into()
            .unwrap_or(Action::Press)
    }

    /// Set the event button.
    pub fn set_button(&mut self, button: Option<Button>) -> &mut Self {
        crate::sys::GATE.freeze();

        if let Some(button) = button {
            unsafe {
                ffi::ghostty_mouse_event_set_button(
                    self.0.as_raw(),
                    button as ffi::MouseButton::Type,
                );
            }
        } else {
            unsafe { ffi::ghostty_mouse_event_clear_button(self.0.as_raw()) };
        }
        self
    }

    /// Get the event button.
    #[must_use]
    pub fn button(&self) -> Option<Button> {
        crate::sys::GATE.freeze();

        let mut button = ffi::MouseButton::UNKNOWN;
        let has_button =
            unsafe { ffi::ghostty_mouse_event_get_button(self.0.as_raw(), &raw mut button) };
        if has_button == ffi::Result::SUCCESS {
            Some(button.try_into().unwrap_or(Button::Unknown))
        } else {
            None
        }
    }

    /// Set keyboard modifiers held during the event.
    pub fn set_mods(&mut self, mods: key::Mods) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_mouse_event_set_mods(self.0.as_raw(), mods.bits()) };
        self
    }

    /// Get keyboard modifiers held during the event.
    #[must_use]
    pub fn mods(&self) -> key::Mods {
        crate::sys::GATE.freeze();

        key::Mods::from_bits_retain(unsafe { ffi::ghostty_mouse_event_get_mods(self.0.as_raw()) })
    }

    /// Set the event position in surface-space pixels.
    pub fn set_position(&mut self, pos: Position) -> &mut Self {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_mouse_event_set_position(self.0.as_raw(), pos) };
        self
    }

    /// Get the event position in surface-space pixels.
    #[must_use]
    pub fn position(&self) -> Position {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_mouse_event_get_position(self.0.as_raw()) }
    }
}

impl Drop for Event<'_> {
    fn drop(&mut self) {
        crate::sys::GATE.freeze();

        unsafe { ffi::ghostty_mouse_event_free(self.0.as_raw()) }
    }
}

/// Mouse tracking mode.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[non_exhaustive]
pub enum TrackingMode {
    /// Mouse reporting disabled.
    None = ffi::MouseTrackingMode::NONE,
    /// X10 mouse mode.
    X10 = ffi::MouseTrackingMode::X10,
    /// Normal mouse mode (press/release only).
    Normal = ffi::MouseTrackingMode::NORMAL,
    /// Button-event tracking mode.
    Button = ffi::MouseTrackingMode::BUTTON,
    /// Any-event tracking mode.
    Any = ffi::MouseTrackingMode::ANY,
}

/// Mouse output format.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[non_exhaustive]
#[expect(missing_docs, reason = "missing upstream docs")]
pub enum Format {
    X10 = ffi::MouseFormat::X10,
    Utf8 = ffi::MouseFormat::UTF8,
    Sgr = ffi::MouseFormat::SGR,
    Urxvt = ffi::MouseFormat::URXVT,
    SgrPixels = ffi::MouseFormat::SGR_PIXELS,
}

/// Mouse encoder size and geometry context.
///
/// This describes the rendered terminal geometry used to convert surface-space
/// positions into encoded coordinates.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct EncoderSize {
    /// Full screen width in pixels.
    pub screen_width: u32,
    /// Full screen height in pixels.
    pub screen_height: u32,
    /// Cell width in pixels. Must be non-zero.
    pub cell_width: u32,
    /// Cell height in pixels. Must be non-zero.
    pub cell_height: u32,
    /// Top padding in pixels.
    pub padding_top: u32,
    /// Bottom padding in pixels.
    pub padding_bottom: u32,
    /// Right padding in pixels.
    pub padding_right: u32,
    /// Left padding in pixels.
    pub padding_left: u32,
}

impl From<EncoderSize> for ffi::MouseEncoderSize {
    fn from(value: EncoderSize) -> Self {
        Self {
            size: std::mem::size_of::<Self>(),
            screen_width: value.screen_width,
            screen_height: value.screen_height,
            cell_width: value.cell_width,
            cell_height: value.cell_height,
            padding_top: value.padding_top,
            padding_bottom: value.padding_bottom,
            padding_right: value.padding_right,
            padding_left: value.padding_left,
        }
    }
}

/// Mouse event action type.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[non_exhaustive]
pub enum Action {
    /// Mouse button was pressed.
    Press = ffi::MouseAction::PRESS,
    /// Mouse button was released.
    Release = ffi::MouseAction::RELEASE,
    /// Mouse moved.
    Motion = ffi::MouseAction::MOTION,
}

/// Mouse event action identity.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[non_exhaustive]
#[expect(missing_docs, reason = "self-explanatory")]
pub enum Button {
    Unknown = ffi::MouseButton::UNKNOWN,
    Left = ffi::MouseButton::LEFT,
    Right = ffi::MouseButton::RIGHT,
    Middle = ffi::MouseButton::MIDDLE,
    Four = ffi::MouseButton::FOUR,
    Five = ffi::MouseButton::FIVE,
    Six = ffi::MouseButton::SIX,
    Seven = ffi::MouseButton::SEVEN,
    Eight = ffi::MouseButton::EIGHT,
    Nine = ffi::MouseButton::NINE,
    Ten = ffi::MouseButton::TEN,
    Eleven = ffi::MouseButton::ELEVEN,
}

/// Mouse pointer shapes based on the W3C cursor names.
///
/// Hosts map these values to their native pointer shapes; not every platform
/// supports every shape. These are pointer shapes, not terminal text cursors.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[non_exhaustive]
#[expect(missing_docs, reason = "missing upstream docs")]
pub enum Shape {
    Default = ffi::MouseShape::DEFAULT,
    ContextMenu = ffi::MouseShape::CONTEXT_MENU,
    Help = ffi::MouseShape::HELP,
    Pointer = ffi::MouseShape::POINTER,
    Progress = ffi::MouseShape::PROGRESS,
    Wait = ffi::MouseShape::WAIT,
    Cell = ffi::MouseShape::CELL,
    Crosshair = ffi::MouseShape::CROSSHAIR,
    Text = ffi::MouseShape::TEXT,
    VerticalText = ffi::MouseShape::VERTICAL_TEXT,
    Alias = ffi::MouseShape::ALIAS,
    Copy = ffi::MouseShape::COPY,
    Move = ffi::MouseShape::MOVE,
    NoDrop = ffi::MouseShape::NO_DROP,
    NotAllowed = ffi::MouseShape::NOT_ALLOWED,
    Grab = ffi::MouseShape::GRAB,
    Grabbing = ffi::MouseShape::GRABBING,
    AllScroll = ffi::MouseShape::ALL_SCROLL,
    ColResize = ffi::MouseShape::COL_RESIZE,
    RowResize = ffi::MouseShape::ROW_RESIZE,
    NResize = ffi::MouseShape::N_RESIZE,
    EResize = ffi::MouseShape::E_RESIZE,
    SResize = ffi::MouseShape::S_RESIZE,
    WResize = ffi::MouseShape::W_RESIZE,
    NeResize = ffi::MouseShape::NE_RESIZE,
    NwResize = ffi::MouseShape::NW_RESIZE,
    SeResize = ffi::MouseShape::SE_RESIZE,
    SwResize = ffi::MouseShape::SW_RESIZE,
    EwResize = ffi::MouseShape::EW_RESIZE,
    NsResize = ffi::MouseShape::NS_RESIZE,
    NeswResize = ffi::MouseShape::NESW_RESIZE,
    NwseResize = ffi::MouseShape::NWSE_RESIZE,
    ZoomIn = ffi::MouseShape::ZOOM_IN,
    ZoomOut = ffi::MouseShape::ZOOM_OUT,
}

#[cfg(all(test, not(miri)))]
mod tests {
    use super::*;

    #[test]
    fn invalid_cell_dimensions_preserve_encoder_geometry() {
        let mut encoder = Encoder::new().unwrap();
        let size = EncoderSize {
            screen_width: 100,
            screen_height: 120,
            cell_width: 10,
            cell_height: 20,
            padding_top: 0,
            padding_bottom: 0,
            padding_right: 0,
            padding_left: 0,
        };
        encoder
            .set_size(size)
            .unwrap()
            .set_tracking_mode(TrackingMode::Normal)
            .set_format(Format::Sgr);
        let mut event = Event::new().unwrap();
        event
            .set_action(Action::Press)
            .set_button(Some(Button::Left))
            .set_position(Position { x: 21.0, y: 61.0 });
        for invalid in [
            EncoderSize {
                cell_width: 0,
                ..size
            },
            EncoderSize {
                cell_height: 0,
                ..size
            },
        ] {
            assert!(matches!(
                encoder.set_size(invalid),
                Err(Error::InvalidValue)
            ));
            let mut buf = [0; 32];
            let len = encoder.encode(&event, &mut buf).unwrap();
            assert_eq!(&buf[..len], b"\x1b[<0;3;4M");
        }
    }

    /// `encode_to_vec` appends to a vector that already holds bytes and has
    /// some spare capacity, just not enough for the encoding. The retry must
    /// grow it by the whole encoding, not by what the spare capacity lacks.
    #[test]
    fn encode_to_vec_grows_a_partly_filled_vec() {
        let mut encoder = Encoder::new().unwrap();
        encoder
            .set_tracking_mode(TrackingMode::Normal)
            .set_format(Format::Sgr)
            .set_size(EncoderSize {
                screen_width: 800,
                screen_height: 600,
                cell_width: 10,
                cell_height: 20,
                padding_top: 0,
                padding_bottom: 0,
                padding_left: 0,
                padding_right: 0,
            })
            .unwrap();
        let mut event = Event::new().unwrap();
        // A left press in the top-left cell is CSI < 0;1;1M in SGR: 9 bytes.
        event
            .set_action(Action::Press)
            .set_button(Some(Button::Left))
            .set_position(Position { x: 5.0, y: 5.0 });

        let mut vec = Vec::with_capacity(12);
        vec.extend_from_slice(b"abcd");
        // The premise: not full, but too little room for the 9 bytes.
        assert!((1..9).contains(&(vec.capacity() - vec.len())));

        encoder.encode_to_vec(&event, &mut vec).unwrap();
        assert_eq!(vec, b"abcd\x1b[<0;1;1M");
    }
}
