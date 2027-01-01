//! [Selection gestures](Gesture) provide a reusable state machine for turning
//! UI pointer interactions into selection snapshots.
//!
//! A caller creates one [`Gesture`] per active gesture stream, reuses typed
//! gesture event objects for synthetic [press](PressEvent), [drag](DragEvent),
//! [release](ReleaseEvent), [autoscroll tick](AutoscrollTickEvent),
//! and [deep-press](DeepPressEvent) events, and applies each event with
//! their respective `apply` method (e.g. [`PressEvent::apply`]). The returned
//! [`Selection`] is a snapshot; the embedder decides whether to render it,
//! format/copy it, or install it as the terminal's active selection.

use std::marker::PhantomData;

use crate::{
    alloc::{Allocator, Object},
    error::{Error, Result, from_optional_result, from_optional_result_uninit, from_result},
    ffi,
    grid_ref::GridRef,
    point,
    selection::Selection,
    terminal::TerminalView,
    value::{self, Target},
};

#[doc(inline)]
pub use ffi::SelectionGestureGeometry as Geometry;

/// Opaque handle to state for interpreting terminal selection gestures.
///
/// The gesture owns only the state required to interpret pointer events.
/// Calls that use a gesture are not concurrency-safe and must be serialized
/// with terminal mutations.
///
/// # Memory management
///
/// When dropped, this type will temporarily **leak** a small amount of memory
/// belonging to the internal [`TrackedGridRef`](crate::grid_ref::TrackedGridRef)s.
/// They will instead be reclaimed when the terminal they belong to is dropped.
/// This memory can be preemptively reclaimed by calling the [`Gesture::reset`]
/// method if needed.
#[derive(Debug)]
pub struct Gesture<'alloc> {
    inner: Object<'alloc, ffi::SelectionGestureImpl>,
}
impl<'alloc> Gesture<'alloc> {
    /// Create a new selection gesture instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new selection gesture instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        let mut raw: ffi::SelectionGesture = std::ptr::null_mut();
        let result = unsafe { ffi::ghostty_selection_gesture_new(alloc, &raw mut raw) };
        from_result(result)?;
        Ok(Self {
            inner: Object::new(raw)?,
        })
    }

    /// Bind this gesture to a [`TerminalView`] for querying gesture state.
    #[must_use]
    pub fn query<'g, 't>(&'g self, terminal: &'t TerminalView<'_>) -> Query<'g, 't> {
        Query {
            gesture: self.inner.as_raw(),
            terminal: terminal.as_raw(),
            _phan: PhantomData,
        }
    }

    /// Reset any active selection gesture state.
    ///
    /// This cancels the active click sequence and releases any tracked terminal
    /// references owned by the gesture without dropping the gesture object.
    pub fn reset(&mut self, terminal: &TerminalView<'_>) {
        unsafe {
            ffi::ghostty_selection_gesture_reset(self.inner.as_raw(), terminal.as_raw());
        }
    }
}

/// A [`Gesture`] bound to a [`TerminalView`] for querying gesture state.
///
/// Obtain one with [`Gesture::query`]. Also implements
/// [`Source`](value::Source) and [`MultiSource`](value::MultiSource) for
/// batched queries.
#[derive(Clone, Copy, Debug)]
pub struct Query<'g, 't> {
    gesture: ffi::SelectionGesture,
    terminal: ffi::Terminal,
    _phan: PhantomData<(&'g Gesture<'static>, &'t TerminalView<'static>)>,
}

impl value::sealed::Sealed for Query<'_, '_> {}
impl value::Source for Query<'_, '_> {
    fn get_optional<G>(&self, seed: G::Seed) -> Result<Option<G::Value<'_>>>
    where
        G: value::Getter<Self>,
    {
        crate::sys::GATE.freeze();
        let mut value = G::init_cval(seed);
        let result = unsafe {
            ffi::ghostty_selection_gesture_get(
                self.gesture,
                self.terminal,
                G::TAG,
                value.as_mut_ptr().cast(),
            )
        };
        match from_optional_result_uninit(result, value) {
            Ok(Some(v)) => G::from_cval(self, v),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        }
    }
}
impl value::MultiSource for Query<'_, '_> {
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
            ffi::ghostty_selection_gesture_get_multi(
                self.gesture,
                self.terminal,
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
impl Drop for Gesture<'_> {
    fn drop(&mut self) {
        // NOTE: We can't pass the terminal in here to eagerly reclaim memory
        // taken up by the tracked grid refs, since that would require taking
        // a reference to the terminal and hold it within the selection gesture
        // struct and thereby prevent any mutation.
        //
        // However, leaking a bit of memory here is mostly fine since the
        // memory will eventually be reclaimed by the terminal anyway,
        // (which in the typical use case will be shortly after freeing
        // the selection gesture), and memory-conscious embedders can simply
        // call `reset` to manually reclaim memory if needed.
        unsafe {
            ffi::ghostty_selection_gesture_free(self.inner.as_raw(), std::ptr::null_mut());
        }
    }
}

#[derive(Debug)]
struct Event<'alloc> {
    inner: Object<'alloc, ffi::SelectionGestureEventImpl>,
}
impl Event<'_> {
    unsafe fn new_inner(
        alloc: *const ffi::Allocator,
        ty: ffi::SelectionGestureEventType::Type,
    ) -> Result<Self> {
        let mut raw: ffi::SelectionGestureEvent = std::ptr::null_mut();
        let result = unsafe { ffi::ghostty_selection_gesture_event_new(alloc, &raw mut raw, ty) };
        from_result(result)?;
        Ok(Self {
            inner: Object::new(raw)?,
        })
    }

    unsafe fn set_ptr(
        &self,
        field: ffi::SelectionGestureEventOption::Type,
        v: *const std::ffi::c_void,
    ) -> Result<()> {
        crate::sys::GATE.freeze();
        let result =
            unsafe { ffi::ghostty_selection_gesture_event_set(self.inner.as_raw(), field, v) };
        from_result(result)
    }

    fn set<T>(&mut self, field: ffi::SelectionGestureEventOption::Type, v: &T) -> Result<()> {
        // SAFETY: `v` points to a valid value for `field`.
        unsafe { self.set_ptr(field, std::ptr::from_ref(v).cast()) }
    }

    fn unset(&mut self, field: ffi::SelectionGestureEventOption::Type) -> Result<()> {
        let result = unsafe {
            ffi::ghostty_selection_gesture_event_set(self.inner.as_raw(), field, std::ptr::null())
        };
        from_result(result)?;
        Ok(())
    }

    fn apply<'t>(
        &mut self,
        gesture: &mut Gesture<'_>,
        terminal: &'t TerminalView<'_>,
    ) -> Result<Option<Selection<'t>>> {
        let mut selection = ffi::Selection::default();

        let result = unsafe {
            ffi::ghostty_selection_gesture_event(
                gesture.inner.as_raw(),
                terminal.as_raw(),
                self.inner.as_raw(),
                &raw mut selection,
            )
        };
        let selection = from_optional_result(result, selection)?;

        // SAFETY: We trust that libghostty will give us a
        // selection object with correct lifetimes.
        Ok(selection.map(|v| unsafe { Selection::from_raw(terminal.as_raw(), v) }))
    }
}
impl Drop for Event<'_> {
    fn drop(&mut self) {
        unsafe {
            ffi::ghostty_selection_gesture_event_free(self.inner.as_raw());
        }
    }
}

/// Opaque handle to reusable input data for selection gesture press operations.
#[derive(Debug)]
pub struct PressEvent<'alloc> {
    base: Event<'alloc>,
}
impl<'alloc> PressEvent<'alloc> {
    /// Create a new selection gesture press event instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new selection gesture press event instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        Ok(Self {
            base: unsafe { Event::new_inner(alloc, ffi::SelectionGestureEventType::PRESS)? },
        })
    }

    /// Set the surface-space pointer position.
    #[inline]
    pub fn set_position(&mut self, x: f64, y: f64) -> Result<&mut Self> {
        self.set::<keys::Position>((), (x, y))?;
        Ok(self)
    }

    /// Apply a selection gesture press event and return the resulting selection snapshot.
    #[inline]
    pub fn apply<'t>(
        &mut self,
        gesture: &mut Gesture<'_>,
        terminal: &'t TerminalView<'_>,
        grid_ref: GridRef<'t>,
    ) -> Result<Option<Selection<'t>>> {
        self.base
            .set(ffi::SelectionGestureEventOption::REF, &grid_ref.inner)?;
        self.base.apply(gesture, terminal)
    }
}

impl value::sealed::Sealed for PressEvent<'_> {}
impl value::Target for PressEvent<'_> {
    unsafe fn set_ptr<S>(&mut self, v: *const S::CVal, _: value::sealed::Private) -> Result<()>
    where
        S: value::Setter<Self>,
    {
        unsafe { self.base.set_ptr(S::TAG, v.cast()) }
    }
}

/// Opaque handle to reusable input data for selection gesture release operations.
#[derive(Debug)]
pub struct ReleaseEvent<'alloc> {
    base: Event<'alloc>,
}
impl<'alloc> ReleaseEvent<'alloc> {
    /// Create a new selection gesture release event instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new selection gesture release event instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        Ok(Self {
            base: unsafe { Event::new_inner(alloc, ffi::SelectionGestureEventType::RELEASE)? },
        })
    }

    /// Apply a selection gesture release event and return the resulting selection snapshot.
    #[inline]
    pub fn apply<'t>(
        &mut self,
        gesture: &mut Gesture<'_>,
        terminal: &'t TerminalView<'_>,
        grid_ref: Option<GridRef<'t>>,
    ) -> Result<()> {
        match grid_ref {
            Some(g) => self
                .base
                .set(ffi::SelectionGestureEventOption::REF, &g.inner)?,
            None => self.base.unset(ffi::SelectionGestureEventOption::REF)?,
        }

        // A release event always returns None.
        _ = self.base.apply(gesture, terminal)?;
        Ok(())
    }
}

/// Opaque handle to reusable input data for selection gesture drag operations.
#[derive(Debug)]
pub struct DragEvent<'alloc> {
    base: Event<'alloc>,
}
impl<'alloc> DragEvent<'alloc> {
    /// Create a new selection gesture drag event instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new selection gesture drag event instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        Ok(Self {
            base: unsafe { Event::new_inner(alloc, ffi::SelectionGestureEventType::DRAG)? },
        })
    }

    /// Set the surface-space pointer position.
    #[inline]
    pub fn set_position(&mut self, x: f64, y: f64) -> Result<&mut Self> {
        self.set::<keys::Position>((), (x, y))?;
        Ok(self)
    }

    /// Apply a selection gesture drag event and return the resulting selection snapshot.
    #[inline]
    pub fn apply<'t>(
        &mut self,
        gesture: &mut Gesture<'_>,
        terminal: &'t TerminalView<'_>,
        grid_ref: GridRef<'t>,
        geometry: Geometry,
    ) -> Result<Option<Selection<'t>>> {
        self.base
            .set(ffi::SelectionGestureEventOption::REF, &grid_ref.inner)?;
        self.base
            .set(ffi::SelectionGestureEventOption::GEOMETRY, &geometry)?;
        self.base.apply(gesture, terminal)
    }
}

impl value::sealed::Sealed for DragEvent<'_> {}
impl value::Target for DragEvent<'_> {
    unsafe fn set_ptr<S>(&mut self, v: *const S::CVal, _: value::sealed::Private) -> Result<()>
    where
        S: value::Setter<Self>,
    {
        unsafe { self.base.set_ptr(S::TAG, v.cast()) }
    }
}

/// Opaque handle to reusable input data for selection gesture autoscroll tick operations.
#[derive(Debug)]
pub struct AutoscrollTickEvent<'alloc> {
    base: Event<'alloc>,
}
impl<'alloc> AutoscrollTickEvent<'alloc> {
    /// Create a new selection gesture autoscroll tick event instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new selection gesture autoscroll tick event instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        Ok(Self {
            base: unsafe {
                Event::new_inner(alloc, ffi::SelectionGestureEventType::AUTOSCROLL_TICK)?
            },
        })
    }

    /// Set the surface-space pointer position.
    #[inline]
    pub fn set_position(&mut self, x: f64, y: f64) -> Result<&mut Self> {
        self.set::<keys::Position>((), (x, y))?;
        Ok(self)
    }

    /// Apply a selection gesture autoscroll tick event and return the resulting selection snapshot.
    #[inline]
    pub fn apply<'t>(
        &mut self,
        gesture: &mut Gesture<'_>,
        terminal: &'t TerminalView<'_>,
        viewport: point::Coordinate,
        geometry: Geometry,
    ) -> Result<Option<Selection<'t>>> {
        let viewport = ffi::PointCoordinate::from(viewport);
        self.base
            .set(ffi::SelectionGestureEventOption::VIEWPORT, &viewport)?;
        self.base
            .set(ffi::SelectionGestureEventOption::GEOMETRY, &geometry)?;
        self.base.apply(gesture, terminal)
    }
}

impl value::sealed::Sealed for AutoscrollTickEvent<'_> {}
impl value::Target for AutoscrollTickEvent<'_> {
    unsafe fn set_ptr<S>(&mut self, v: *const S::CVal, _: value::sealed::Private) -> Result<()>
    where
        S: value::Setter<Self>,
    {
        unsafe { self.base.set_ptr(S::TAG, v.cast()) }
    }
}

/// Opaque handle to reusable input data for selection gesture deep press operations.
#[derive(Debug)]
pub struct DeepPressEvent<'alloc> {
    base: Event<'alloc>,
}
impl<'alloc> DeepPressEvent<'alloc> {
    /// Create a new selection gesture deep press event instance.
    pub fn new() -> Result<Self> {
        // SAFETY: A NULL allocator is always valid
        unsafe { Self::new_inner(std::ptr::null()) }
    }

    /// Create a new selection gesture deep press event instance with a custom allocator.
    ///
    /// See [Memory] regarding custom memory management and lifetimes.
    ///
    #[doc = crate::book_ref!("Memory", "memory")]
    pub fn new_in<'ctx: 'alloc>(alloc: &'alloc Allocator<'ctx>) -> Result<Self> {
        // SAFETY: Borrow checking should forbid invalid allocators
        unsafe { Self::new_inner(alloc.to_raw()) }
    }

    unsafe fn new_inner(alloc: *const ffi::Allocator) -> Result<Self> {
        Ok(Self {
            base: unsafe { Event::new_inner(alloc, ffi::SelectionGestureEventType::DEEP_PRESS)? },
        })
    }

    /// Apply a selection gesture deep press event and return the resulting selection snapshot.
    #[inline]
    pub fn apply<'t>(
        &mut self,
        gesture: &mut Gesture<'_>,
        terminal: &'t TerminalView<'_>,
    ) -> Result<Option<Selection<'t>>> {
        self.base.apply(gesture, terminal)
    }
}

impl value::sealed::Sealed for DeepPressEvent<'_> {}
impl value::Target for DeepPressEvent<'_> {
    unsafe fn set_ptr<S>(&mut self, v: *const S::CVal, _: value::sealed::Private) -> Result<()>
    where
        S: value::Setter<Self>,
    {
        unsafe { self.base.set_ptr(S::TAG, v.cast()) }
    }
}

/// Accessor keys for [`Query`] and selection gesture events ([`PressEvent`],
/// [`DragEvent`], [`AutoscrollTickEvent`], and [`DeepPressEvent`]).
pub mod keys {
    use std::time::Duration;

    use crate::{error::Error, ffi, grid_ref::GridRef, value};

    value::keys! {
        impl<'g, 't> super::Query<'g, 't> {
            tags get = SelectionGestureData, set = DoesntExist;

            ClickCount: u8 {
                get {
                    /// Get the current click count. 0 means inactive.
                    CLICK_COUNT as click_count
                }
            }
            Dragged: bool {
                get {
                    /// Whether the current/last left-click gesture has dragged.
                    DRAGGED as dragged
                }
            }
            Autoscroll: super::Autoscroll = ffi::SelectionGestureAutoscroll::Type {
                get {
                    /// Get the current autoscroll request.
                    AUTOSCROLL as autoscroll |v| v.try_into().map_err(|_| Error::Unsupported).map(Some)
                }
            }
            Behavior: super::Behavior = ffi::SelectionGestureBehavior::Type {
                get {
                    /// Get the current gesture behavior.
                    BEHAVIOR as behavior |v| v.try_into().map_err(|_| Error::Unsupported).map(Some)
                }
            }
            Anchor: GridRef<'t> = ffi::GridRef {
                get {
                    /// Get the current left-click anchor.
                    ///
                    /// Returns `None` if there is no valid active anchor.
                    ANCHOR as anchor (optional) |v| Ok(Some(unsafe {
                        // SAFETY: We trust libghostty to return a GridRef valid
                        // for the terminal borrow `'t`.
                        GridRef::from_raw(v)
                    }))
                }
            }
        }
    }

    value::keys! {
        impl<'alloc> super::PressEvent<'alloc> {
            tags get = SelectionGestureEventOption, set = SelectionGestureEventOption;

            RepeatDistance: f64 {
                set {
                    /// Set the maximum repeat-click distance in pixels.
                    REPEAT_DISTANCE as set_repeat_distance
                }
            }
            Time: Duration = u64 {
                set {
                    /// Set the monotonic event time.
                    ///
                    /// If unset or `None`, press treats the event as untimed and only
                    /// single-click behavior is available.
                    ///
                    /// Intervals above [`u64::MAX`] nanoseconds in length are clamped to
                    /// that.
                    TIME_NS as set_time |v| Ok(u64::try_from(v.as_nanos()).unwrap_or(u64::MAX))
                }
            }
            RepeatInterval: Duration = u64 {
                set {
                    /// Set the maximum interval between repeat clicks.
                    ///
                    /// Intervals above [`u64::MAX`] nanoseconds in length are clamped to
                    /// that.
                    REPEAT_INTERVAL_NS as set_repeat_interval |v| {
                        Ok(u64::try_from(v.as_nanos()).unwrap_or(u64::MAX))
                    }
                }
            }
            Behaviors<'s>: &'s super::Behaviors = ffi::SelectionGestureBehaviors {
                set {
                    /// Set the selection behavior table.
                    ///
                    /// If unset or `None`, press uses the default behavior table: cell, word, line.
                    BEHAVIORS as set_behaviors |v| Ok(v.inner)
                }
            }
        }
    }

    value::keys! {
        impl<'alloc> [super::PressEvent<'alloc>, super::DragEvent<'alloc>, super::AutoscrollTickEvent<'alloc>] {
            tags get = SelectionGestureEventOption, set = SelectionGestureEventOption;

            // Keep `set_position(x, y)` two-argument for API compatibility.
            Position: (f64, f64) = ffi::SurfacePosition {
                set {
                    POSITION |v| Ok(ffi::SurfacePosition { x: v.0, y: v.1 })
                }
            }
        }
    }

    value::keys! {
        impl<'alloc> [super::DragEvent<'alloc>, super::AutoscrollTickEvent<'alloc>] {
            tags get = SelectionGestureEventOption, set = SelectionGestureEventOption;

            Rectangle: bool {
                set {
                    /// Set whether this drag should produce a rectangular selection.
                    RECTANGLE as set_rectangle
                }
            }
        }
    }

    value::keys! {
        impl<'alloc> [
            super::PressEvent<'alloc>,
            super::DragEvent<'alloc>,
            super::AutoscrollTickEvent<'alloc>,
            super::DeepPressEvent<'alloc>,
        ] {
            tags get = SelectionGestureEventOption, set = SelectionGestureEventOption;

            WordBoundaryCodepoints<'s>: &'s [char] = ffi::Codepoints {
                set {
                    /// Set the word-boundary codepoints.
                    ///
                    /// The codepoints are copied into event-owned storage when set.
                    /// If unset or `None`, operations that need word boundaries use Ghostty's defaults.
                    WORD_BOUNDARY_CODEPOINTS as set_word_boundary_codepoints |v| Ok(ffi::Codepoints {
                        // It is safe to cast char -> u32 in a readonly fashion.
                        ptr: v.as_ptr().cast(),
                        len: v.len(),
                    })
                }
            }
        }
    }
}

/// Current autoscroll direction for an active selection drag gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[repr(i32)]
#[non_exhaustive]
pub enum Autoscroll {
    /// No selection autoscroll is requested.
    None,
    /// Selection dragging should autoscroll the viewport upward.
    Up,
    /// Selection dragging should autoscroll the viewport downward.
    Down,
}

/// Selection behavior chosen for a gesture's click sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, int_enum::IntEnum)]
#[repr(i32)]
#[non_exhaustive]
pub enum Behavior {
    /// Cell-granular drag selection.
    Cell = ffi::SelectionGestureBehavior::CELL,
    /// Word selection on press and word-granular drag selection.
    Word = ffi::SelectionGestureBehavior::WORD,
    /// Line selection on press and line-granular drag selection.
    Line = ffi::SelectionGestureBehavior::LINE,
    /// Semantic command output selection on press and drag.
    Output = ffi::SelectionGestureBehavior::OUTPUT,
}

/// Selection behaviors for single-, double-, and triple-click gestures.
#[derive(Clone, Copy, Debug, Default)]
pub struct Behaviors {
    inner: ffi::SelectionGestureBehaviors,
}
impl Behaviors {
    /// Create the default selection behaviors.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the single click behavior.
    #[must_use]
    pub fn with_single_click_behavior(mut self, behavior: Behavior) -> Self {
        self.inner.single_click = behavior.into();
        self
    }
    /// Set the double click behavior.
    #[must_use]
    pub fn with_double_click_behavior(mut self, behavior: Behavior) -> Self {
        self.inner.double_click = behavior.into();
        self
    }
    /// Set the triple click behavior.
    #[must_use]
    pub fn with_triple_click_behavior(mut self, behavior: Behavior) -> Self {
        self.inner.triple_click = behavior.into();
        self
    }
}
