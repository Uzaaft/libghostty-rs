//! Terminal screen cell and row types.
//!
//! These types represent the contents of a terminal screen.
//! A [`Cell`] is a single grid cell and a [`Row`] is a single row.
//! Both are opaque values whose fields are accessed via their methods.

use crate::{
    error::{Error, Result, from_optional_result_uninit, from_result},
    ffi, value,
};

/// Terminal screen identifier.
///
/// Identifies which screen buffer is active in the terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, int_enum::IntEnum)]
#[repr(i32)]
pub enum Screen {
    /// The primary (normal) screen.
    #[default]
    Primary = ffi::TerminalScreen::PRIMARY,
    /// The alternate screen.
    Alternate = ffi::TerminalScreen::ALTERNATE,
}
/// Represents a single terminal row.
///
/// The internal layout is opaque and must be queried via its methods.
/// Obtain cell values from terminal query APIs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row(pub(crate) ffi::Row);

impl From<ffi::Row> for Row {
    fn from(v: ffi::Row) -> Self {
        Self(v)
    }
}

impl value::sealed::Sealed for Row {}
impl value::Source for Row {
    fn get_optional<G>(&self, seed: G::Seed) -> Result<Option<G::Value<'_>>>
    where
        G: value::Getter<Self>,
    {
        crate::sys::GATE.freeze();
        let mut value = G::init_cval(seed);
        let result = unsafe { ffi::ghostty_row_get(self.0, G::TAG, value.as_mut_ptr().cast()) };
        match from_optional_result_uninit(result, value) {
            Ok(Some(v)) => G::from_cval(self, v),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

impl value::MultiSource for Row {
    fn get_multi<M>(&self, seeds: M::Seeds) -> Result<M::Values<'_>>
    where
        M: value::MultiGetter<Self>,
    {
        crate::sys::GATE.freeze();
        let mut values = M::init_cvals(seeds);
        let mut ptrs = M::out_ptrs(&mut values);
        let ptrs = ptrs.as_mut();

        let mut written = 0usize;
        let result = unsafe {
            ffi::ghostty_row_get_multi(
                self.0,
                ptrs.len(),
                M::TAGS.as_ptr(),
                ptrs.as_mut_ptr(),
                &raw mut written,
            )
        };
        from_result(result)?;

        if written != ptrs.len() {
            return Err(Error::InvalidValue);
        }
        M::from_cvals(self, values)
    }
}

/// Represents a single terminal cell.
///
/// The internal layout is opaque and must be queried via its methods.
/// Obtain cell values from terminal query APIs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell(pub(crate) ffi::Cell);

impl From<ffi::Cell> for Cell {
    fn from(v: ffi::Cell) -> Self {
        Self(v)
    }
}

impl value::sealed::Sealed for Cell {}
impl value::Source for Cell {
    fn get_optional<G>(&self, seed: G::Seed) -> Result<Option<G::Value<'_>>>
    where
        G: value::Getter<Self>,
    {
        crate::sys::GATE.freeze();
        let mut value = G::init_cval(seed);
        let result = unsafe { ffi::ghostty_cell_get(self.0, G::TAG, value.as_mut_ptr().cast()) };
        match from_optional_result_uninit(result, value) {
            Ok(Some(v)) => G::from_cval(self, v),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
impl value::MultiSource for Cell {
    fn get_multi<M>(&self, seeds: M::Seeds) -> Result<M::Values<'_>>
    where
        M: value::MultiGetter<Self>,
    {
        crate::sys::GATE.freeze();
        let mut values = M::init_cvals(seeds);
        let mut ptrs = M::out_ptrs(&mut values);
        let ptrs = ptrs.as_mut();

        let mut written = 0usize;
        let result = unsafe {
            ffi::ghostty_cell_get_multi(
                self.0,
                ptrs.len(),
                M::TAGS.as_ptr(),
                ptrs.as_mut_ptr(),
                &raw mut written,
            )
        };
        from_result(result)?;

        if written != ptrs.len() {
            return Err(Error::InvalidValue);
        }
        M::from_cvals(self, values)
    }
}

/// Accessor keys for [`Row`] and [`Cell`].
pub mod keys {
    use crate::{error::Error, ffi};

    crate::value::keys! {
        impl super::Row {
            tags get = RowData, set = DoesNotExist;

            Wrap: bool {
                get {
                    /// Whether this row is soft-wrapped.
                    WRAP as is_wrapped
                }
            }
            WrapContinuation: bool {
                get {
                    /// Whether this row is a continuation of a soft-wrapped row.
                    WRAP_CONTINUATION as is_wrap_continuation
                }
            }
            Grapheme: bool {
                get {
                    /// Whether any cells in this row have grapheme clusters.
                    GRAPHEME as has_grapheme_cluster
                }
            }
            Styled: bool {
                get {
                    /// Whether any cells in this row have styling (may have false positives).
                    STYLED as is_styled
                }
            }
            Hyperlink: bool {
                get {
                    /// Whether any cells in this row have hyperlinks (may have false positives).
                    HYPERLINK as has_hyperlink
                }
            }
            SemanticPrompt: super::RowSemanticPrompt = ffi::RowSemanticPrompt::Type {
                get {
                    /// The semantic prompt state of this row.
                    SEMANTIC_PROMPT as semantic_prompt |v| v.try_into().map_err(|_| Error::Unsupported).map(Some)
                }
            }
            KittyVirtualPlaceholder: bool {
                get {
                    /// Whether this row contains a Kitty virtual placeholder.
                    KITTY_VIRTUAL_PLACEHOLDER as has_kitty_virtual_placeholder
                }
            }
            Dirty: bool {
                get {
                    /// Whether this row is dirty and requires a redraw.
                    DIRTY as is_dirty
                }
            }
        }
    }

    crate::value::keys! {
        impl super::Cell {
            tags get = CellData, set = DoesNotExist;

            Codepoint: char = u32 {
                get {
                    /// The codepoint of the cell (0 if empty or bg-color-only).
                    CODEPOINT as codepoint |v| char::from_u32(v).ok_or(Error::InvalidValue).map(Some)
                }
            }
            ContentTag: super::CellContentTag = ffi::CellContentTag::Type {
                get {
                    /// The content tag describing what kind of content is in the cell.
                    CONTENT_TAG as content_tag |v| v.try_into().map_err(|_| Error::Unsupported).map(Some)
                }
            }
            Wide: super::CellWide = ffi::CellWide::Type {
                get {
                    /// The wide property of the cell.
                    WIDE as wide |v| v.try_into().map_err(|_| Error::Unsupported).map(Some)
                }
            }
            HasText: bool {
                get {
                    /// Whether the cell has text to render.
                    HAS_TEXT as has_text
                }
            }
            HasStyling: bool {
                get {
                    /// Whether the cell has non-default styling.
                    HAS_STYLING as has_styling
                }
            }
            StyleId: crate::style::Id = ffi::StyleId {
                get {
                    /// The style ID for the cell (for use with style lookups).
                    STYLE_ID as style_id
                }
            }
            HasHyperlink: bool {
                get {
                    /// Whether the cell has a hyperlink.
                    HAS_HYPERLINK as has_hyperlink
                }
            }
            Protected: bool {
                get {
                    /// Whether the cell is protected.
                    PROTECTED as is_protected
                }
            }
            SemanticContent: super::CellSemanticContent = ffi::CellSemanticContent::Type {
                get {
                    /// The semantic content type of the cell (from OSC 133).
                    SEMANTIC_CONTENT as semantic_content |v| v.try_into().map_err(|_| Error::Unsupported).map(Some)
                }
            }
            BgColorPalette: crate::color::PaletteIndex = ffi::ColorPaletteIndex {
                get {
                    /// The palette index for the cell's background color.
                    ///
                    /// Only valid when the content tag is
                    /// [`CellContentTag::BgColorPalette`](super::CellContentTag::BgColorPalette).
                    COLOR_PALETTE as bg_color_palette
                }
            }
            BgRgbColor: crate::color::Rgb = ffi::ColorRgb {
                get {
                    /// The RGB value for the cell's background color.
                    ///
                    /// Only valid when the content tag is
                    /// [`CellContentTag::BgColorPalette`](super::CellContentTag::BgColorPalette).
                    COLOR_RGB as bg_rgb_color
                }
            }
        }
    }
}

/// Row semantic prompt state.
///
/// Indicates whether any cells in a row are part of a shell prompt, as reported by OSC 133 sequences.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
pub enum RowSemanticPrompt {
    /// No prompt cells in this row.
    None = ffi::RowSemanticPrompt::NONE,
    /// Prompt cells exist and this is a primary prompt line.
    Prompt = ffi::RowSemanticPrompt::PROMPT,
    /// Prompt cells exist and this is a continuation line.
    Continuation = ffi::RowSemanticPrompt::PROMPT_CONTINUATION,
}

/// Cell content tag.
///
/// Describes what kind of content a cell holds.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
pub enum CellContentTag {
    /// A single codepoint (may be zero for empty).
    Codepoint = ffi::CellContentTag::CODEPOINT,
    /// A codepoint that is part of a multi-codepoint grapheme cluster.
    CodepointGrapheme = ffi::CellContentTag::CODEPOINT_GRAPHEME,
    /// No text; background color from palette.
    BgColorPalette = ffi::CellContentTag::BG_COLOR_PALETTE,
    /// No text; background color as RGB.
    BgColorRgb = ffi::CellContentTag::BG_COLOR_RGB,
}

/// Cell wide property.
///
/// Describes the width behavior of a cell.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
pub enum CellWide {
    /// Not a wide character, cell width 1.
    Narrow = ffi::CellWide::NARROW,
    /// Wide character, cell width 2.  
    Wide = ffi::CellWide::WIDE,
    /// Spacer after wide character. Do not render.
    SpacerTail = ffi::CellWide::SPACER_TAIL,
    /// Spacer at end of soft-wrapped line for a wide character.
    SpacerHead = ffi::CellWide::SPACER_HEAD,
}

/// Semantic content type of a cell.
///
/// Set by semantic prompt sequences (OSC 133) to distinguish between
/// command output, user input, and shell prompt text.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
pub enum CellSemanticContent {
    /// Regular output content, such as command output.
    Output = ffi::CellSemanticContent::OUTPUT,
    /// Content that is part of user input.
    Input = ffi::CellSemanticContent::INPUT,
    /// Content that is part of a shell prompt.
    Prompt = ffi::CellSemanticContent::PROMPT,
}
