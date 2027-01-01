//! Dealing with buffers.
use std::{mem::MaybeUninit, slice};

use crate::error::{Error, Result};

/// A growable, possibly partially uninitialized buffer.
///
/// This trait is modelled after the buffer trait found in [rustix], with
/// the exception that buffers can also grow in size in response to an
/// [`Error::OutOfSpace`] error returned by libghostty. The other difference
/// is that element types are required to be [`Copy`] to ensure maximum
/// memory safety, although this can be relaxed in the future.
///
/// A variety of types implement this trait, but most commonly you would use
/// either a `&mut [T]` or `&mut Vec<T>`. They work very similarly and both
/// return a `usize` as their [`Buffer::Output`] value, indicating the length of
/// written elements, counting from the start of the slice/vector.
///
/// Unlike all other buffer types, `&mut Vec<T>` buffers can automatically
/// grow in case that more space is required (when libghostty returns a
/// [`Error::OutOfSpace`]). Note that vectors can only grow at most **once**.
/// If an error occurred when resizing or there is still not enough space,
/// then the error is returned directly to the caller.
///
/// There are also more advanced buffer types, though their nuances will be
/// detailed in their own documentation or in their [`Buffer::Output`] type.
///
/// [rustix]: https://docs.rs/rustix/latest/rustix/buffer/trait.Buffer.html
///
/// ## Example: Direct encoding with static buffer
///
/// ```
/// use std::io::Write;
/// use libghostty_vt::Error;
/// # use libghostty_vt::key;
/// #
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # let mut encoder = key::Encoder::new()?;
/// # let mut event = key::Event::new()?;
/// # event.set_action(key::Action::Press).set_key(key::Key::Comma);
/// # let mut pty = std::io::stdout();
///
/// // Most escape sequences are short, so a static buffer often suffices
/// let mut buf = [0u8; 128];
///
/// match encoder.encode(&event, &mut buf) {
///     Ok(written) => {
///         // Write the encoded sequence to the terminal
///         pty.write_all(&buf[..written])?;
///     }
///     Err(Error::OutOfSpace { required }) => {
///         // Buffer too small, written contains required size
///         
///         // Here we deliberately allocate a boxed slice to prevent
///         // libghostty from growing the buffer. In normal code you
///         // would probably just use the vector directly.
///         let mut buf = vec![0; required].into_boxed_slice();
///         
///         let written = encoder.encode(&event, &mut buf)
///             .expect("encoding should succeed");
///
///         pty.write_all(&buf[..written])?;
/// #       assert_eq!(&buf[..written], b",")
///     }
///     Err(e) => return Err(e.into()),
/// }
/// # Ok(()) }
/// ```
///
/// # Safety
///
/// This is an **unsafe** trait, meaning that implementors must follow the
/// safety requirements for each method. See their documentation for more.
pub unsafe trait Buffer<T>
where
    Self: Sized,
    T: Copy,
{
    /// Ban ZSTs since they do not make sense in a FFI context, and they cause
    /// methods like [`Vec::capacity`] to behave very strangely.
    #[doc(hidden)]
    const SIZE_ASSERT: () = { assert!(size_of::<T>() > 0, "Buffer elements cannot be zero-sized") };

    /// The output of the buffer.
    ///
    /// For always-initialized buffer types (e.g. slices, arrays, [`Vec`]s)
    /// this is an `usize`, representing the number of elements that have
    /// been successfully written. For fixed-size buffers, reads can exceed
    /// this range and still be memory-safe, though it does not make sense
    /// logically; for [`Vec`]s, the vector's length is set to the number of
    /// written elements.
    ///
    /// For potentially-uninitialized buffer types (e.g. slices, arrays,
    /// [`Vec`]s of `MaybeUninit<T>`s), this is instead a tuple of two
    /// half-slices: the first slice is a `&mut [T]` containing the
    /// *initialized* portion of the buffer, and the second is a
    /// `&mut [MaybeUninit<T>]` containing the unused, potentially
    /// uninitialized portion of the buffer.
    ///
    /// Special buffer types like [`Append`] or [`Counter`] have
    /// their own intricacies. See their documentation for more details.
    type Output;

    /// Return a raw pointer to the underlying memory.
    ///
    /// If the returned pointer is null (as in the case of [`Counter`]),
    /// libghostty guarantees that no writes would be performed and only
    /// the required buffer size would be calculated.
    ///
    /// # Safety
    ///
    /// If non-null, the pointer must be valid to write to for up to
    /// [`Self::buffer_len`] elements. Any non-null pointer that does not
    /// point to writable memory or any write exceeding the buffer length
    /// **unconditionally** trigger Undefined Behavior.
    ///
    /// However, the pointer may *not* be valid to read from, since the
    /// memory region it points to may be uninitialized. Reading from it
    /// may therefore cause Undefined Behavior.
    fn buffer_ptr(&mut self) -> *mut T;

    /// Return the size of the buffer that is valid to write to.
    fn buffer_len(&self) -> usize;

    /// Assume the first `len` elements of the buffer have been initialized.
    ///
    /// # Safety
    ///
    /// Caller must guarantee that `len` elements have already been initialized
    /// and valid to read from the buffer.
    unsafe fn assume_init(self, len: usize) -> Self::Output;

    /// Reserve enough space in the buffer to a minimum size of `required`.
    ///
    /// If this returns `Ok(())`, then libghostty will assume the buffer has
    /// enough memory to contain `required` elements, and retry whichever
    /// operation that had failed *once*. `grow_to` therefore will be called
    /// at most once for each operation.
    ///
    /// Since most buffer types cannot be grown, the default implementation
    /// just returns `Err(Error::OutOfSpace { required })`.
    fn grow_to(&mut self, required: usize) -> Result<()> {
        Err(Error::OutOfSpace { required })
    }
}

// Always-initialized impls
unsafe impl<T: Copy> Buffer<T> for &'_ mut [T] {
    type Output = usize;

    fn buffer_ptr(&mut self) -> *mut T {
        self.as_mut_ptr()
    }
    fn buffer_len(&self) -> usize {
        self.len()
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        len
    }
}
unsafe impl<const N: usize, T: Copy> Buffer<T> for &'_ mut [T; N] {
    type Output = usize;

    fn buffer_ptr(&mut self) -> *mut T {
        self.as_mut_ptr()
    }
    fn buffer_len(&self) -> usize {
        N
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        len
    }
}
unsafe impl<T: Copy> Buffer<T> for &'_ mut Box<[T]> {
    type Output = usize;

    fn buffer_ptr(&mut self) -> *mut T {
        self.as_mut_ptr()
    }
    fn buffer_len(&self) -> usize {
        self.len()
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        len
    }
}
unsafe impl<T: Copy> Buffer<T> for &'_ mut Vec<T> {
    type Output = usize;

    fn buffer_ptr(&mut self) -> *mut T {
        // NOTE: Since T: Copy there are no destructors to run before libghostty
        // can write to the pointer, so we do not have to call `clear` at all.
        // This is NOT safe in the general case.
        self.as_mut_ptr()
    }
    fn buffer_len(&self) -> usize {
        self.capacity()
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        // SAFETY: The caller asserts that the first `len <= self.capacity()`
        // elements have been initialized. Since `T: Copy`, we also don't need
        // to run any destructors for stale elements outside `len`.
        unsafe {
            self.set_len(len);
        }
        len
    }
    fn grow_to(&mut self, required: usize) -> Result<()> {
        // Reserve enough total capacity for `required` elements.
        //
        // TODO: Try to catch the allocation failure returned by try_reserve
        // once the `try_reserve_kind` feature stabilizes.
        self.try_reserve(required.saturating_sub(self.len()))
            .map_err(|_| Error::OutOfSpace { required })
    }
}

// MaybeUninit impls

unsafe impl<'a, T: Copy> Buffer<T> for &'a mut [MaybeUninit<T>] {
    type Output = (&'a mut [T], &'a mut [MaybeUninit<T>]);

    fn buffer_ptr(&mut self) -> *mut T {
        self.as_mut_ptr().cast()
    }
    fn buffer_len(&self) -> usize {
        self.len()
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        let (init, uninit) = self.split_at_mut(len);
        // SAFETY: The caller asserts that at least `len` elements of the
        // buffer have been initialized.
        let init = unsafe { slice::from_raw_parts_mut(init.as_mut_ptr().cast(), init.len()) };
        (init, uninit)
    }
}
unsafe impl<'a, const N: usize, T: Copy> Buffer<T> for &'a mut [MaybeUninit<T>; N] {
    type Output = (&'a mut [T], &'a mut [MaybeUninit<T>]);

    fn buffer_ptr(&mut self) -> *mut T {
        self.as_mut_ptr().cast()
    }
    fn buffer_len(&self) -> usize {
        N
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        let (init, uninit) = self.split_at_mut(len);
        // SAFETY: The caller asserts that at least `len` elements of the
        // buffer have been initialized.
        let init = unsafe { slice::from_raw_parts_mut(init.as_mut_ptr().cast(), init.len()) };
        (init, uninit)
    }
}
unsafe impl<'a, T: Copy> Buffer<T> for &'a mut Box<[MaybeUninit<T>]> {
    type Output = (&'a mut [T], &'a mut [MaybeUninit<T>]);

    fn buffer_ptr(&mut self) -> *mut T {
        self.as_mut_ptr().cast()
    }
    fn buffer_len(&self) -> usize {
        self.len()
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        let (init, uninit) = self.split_at_mut(len);
        // SAFETY: The caller asserts that at least `len` elements of the
        // buffer have been initialized.
        let init = unsafe { slice::from_raw_parts_mut(init.as_mut_ptr().cast(), init.len()) };
        (init, uninit)
    }
}
unsafe impl<'a, T: Copy> Buffer<T> for &'a mut Vec<MaybeUninit<T>> {
    type Output = (&'a mut [T], &'a mut [MaybeUninit<T>]);

    fn buffer_ptr(&mut self) -> *mut T {
        self.as_mut_ptr().cast()
    }
    fn buffer_len(&self) -> usize {
        self.capacity()
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        // SAFETY: The caller asserts that the first `len <= self.capacity()`
        // elements have been initialized. Since `T: Copy`, we also don't need
        // to run any destructors for stale elements outside `len`.

        let cap = self.capacity();
        // SAFETY: Every slot up to `cap` is valid as `MaybeUninit<T>`, and
        // `cap <= isize::MAX` because `T` is non-ZST.
        unsafe {
            self.set_len(cap);
        }

        let (init, uninit) = self.split_at_mut(len);
        // SAFETY: The caller asserts that at least `len` elements of the
        // buffer have been initialized.
        let init = unsafe { slice::from_raw_parts_mut(init.as_mut_ptr().cast(), init.len()) };
        (init, uninit)
    }
    fn grow_to(&mut self, required: usize) -> Result<()> {
        // Reserve enough total capacity for `required` elements.
        //
        // TODO: Try to catch the allocation failure returned by try_reserve
        // once the `try_reserve_kind` feature stabilizes.
        self.try_reserve(required.saturating_sub(self.len()))
            .map_err(|_| Error::OutOfSpace { required })
    }
}

// Special impls

/// A "buffer" that can be used to query the size required by an operation.
///
/// libghostty allows you to calculate the amount of memory required for an
/// operation before actually performing it. This is useful to avoid
/// reallocation when doing so is unergonomic or impossible.
///
/// When the operation does not require writing anything to a buffer, the
/// operation would return `Ok(())`. If a buffer is indeed required, its
/// minimum size is contained within [`Error::OutOfSpace`]. The size can
/// then be used to initialize a buffer, and the operation should be called
/// again.
///
/// ## Example: Calculate required buffer size
///
/// ```
/// use std::io::Write;
/// use libghostty_vt::{buf, Error};
/// # use libghostty_vt::key;
/// #
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # let mut encoder = key::Encoder::new()?;
/// # let mut event = key::Event::new()?;
/// # event.set_action(key::Action::Press).set_key(key::Key::Comma);
///
/// // Query the required size with a Counter
/// match encoder.encode(&event, buf::Counter) {
///     // This event produces no output, so there is nothing to send
///     Ok(()) => {},
///     Err(Error::OutOfSpace { required }) => {
///         // Allocate buffer of required size
///
///         // Here we deliberately allocate a boxed slice to prevent
///         // libghostty from growing the buffer. In normal code you
///         // would probably just use the vector directly.
///         let mut buf = vec![0; required].into_boxed_slice();
///
///         let written = encoder.encode(&event, &mut buf)
///             .expect("encoding should succeed");
///
///         // Use the encoded sequence...
/// #       assert_eq!(&buf[..written], b",")
///     },
///     Err(e) => return Err(e.into()),
/// }
/// # Ok(()) }
/// ```
///
#[derive(Debug, Clone, Copy)]
pub struct Counter;
unsafe impl<T: Copy> Buffer<T> for Counter {
    /// The required length is communicated via [`Error::OutOfSpace`].
    type Output = ();

    fn buffer_ptr(&mut self) -> *mut T {
        // All encode APIs treat a null pointer as a size query,
        // so this is absolutely fine.
        std::ptr::null_mut()
    }

    fn buffer_len(&self) -> usize {
        0
    }

    unsafe fn assume_init(self, _: usize) -> Self::Output {}
}

/// A buffer that appends into the spare capacity of a [`Vec<T>`].
///
/// By default, using a `Vec` as a buffer uses its total capacity and could
/// overwrite existing elements. If appending new elements is desired instead,
/// then [`Append`] will make sure to only use the *spare* capacity of the
/// `Vec`, so that existing elements are never overwritten.
///
/// Unlike `rustix`'s `spare_capacity`, since libghostty's [`Buffer`] trait
/// allows growing the underlying buffer, it is correct to use this adapter
/// with `Vec`s that have no remaining capacity (including empty `Vec`s).
/// The buffer will simply grow to the required size on demand.
#[derive(Debug)]
pub struct Append<'a, T>(pub &'a mut Vec<T>);
unsafe impl<T: Copy> Buffer<T> for Append<'_, T> {
    type Output = usize;

    fn buffer_ptr(&mut self) -> *mut T {
        self.0.spare_capacity_mut().as_mut_ptr().cast()
    }
    fn buffer_len(&self) -> usize {
        // `Vec::capacity` is `usize::MAX` for ZSTs, which exceeds the maximum
        // valid slice length (`isize::MAX`).
        const { assert!(size_of::<T>() > 0, "Buffer elements cannot be zero-sized") };
        self.0.capacity() - self.0.len()
    }
    unsafe fn assume_init(self, len: usize) -> Self::Output {
        // SAFETY: Caller asserts that at least `len` more elements have been
        // successfully initialized.
        unsafe {
            self.0.set_len(self.0.len() + len);
        }
        len
    }
    fn grow_to(&mut self, required: usize) -> Result<()> {
        // This is different to the plain Vec implementation since we want
        // the spare capacity to be at least `required` in size, not the
        // entire capacity of the Vec.
        //
        // TODO: Try to catch the allocation failure returned by try_reserve
        // once `try_reserve_kind` stabilizes.
        self.0
            .try_reserve(required)
            .map_err(|_| Error::OutOfSpace { required })
    }
}

/// Write into a [`Buffer`], growing and retrying once on [`Error::OutOfSpace`].
///
/// # Safety
///
/// `f` must only write within the `len` elements starting at `ptr` (and must
/// not read uninitialized memory from `ptr`). When `f` returns `Ok(written)`,
/// at least `written <= len` elements at `ptr` must have been initialized.
pub(crate) unsafe fn write_buf<T, B>(
    mut buf: B,
    mut f: impl FnMut(*mut T, usize) -> Result<usize>,
) -> Result<B::Output>
where
    T: Copy,
    B: Buffer<T>,
{
    // Read `buffer_len` before `buffer_ptr` so taking `&buf` does not
    // invalidate the mutable pointer's provenance for slice/array buffers.
    let cap = buf.buffer_len();
    let ptr = buf.buffer_ptr();
    let len = match f(ptr, cap) {
        Ok(v) => v,
        Err(Error::OutOfSpace { required }) => {
            // Try again once after growing the buffer.
            buf.grow_to(required)?;
            let cap = buf.buffer_len();
            let ptr = buf.buffer_ptr();
            f(ptr, cap)?
        }
        Err(e) => return Err(e),
    };

    // SAFETY: Upheld by caller: a successful call guarantees `len` elements
    // have been initialized.
    Ok(unsafe { buf.assume_init(len) })
}

/// Optional variant of [`write_buf`] for operations that can report `NO_VALUE`.
///
/// # Safety
///
/// Same safety contract as [`write_buf`] whenever `f` returns `Ok(Some(written))`.
pub(crate) unsafe fn write_buf_optional<T, B>(
    mut buf: B,
    mut f: impl FnMut(*mut T, usize) -> Result<Option<usize>>,
) -> Result<Option<B::Output>>
where
    T: Copy,
    B: Buffer<T>,
{
    // Read `buffer_len` before `buffer_ptr` so taking `&buf` does not
    // invalidate the mutable pointer's provenance for slice/array buffers.
    let cap = buf.buffer_len();
    let ptr = buf.buffer_ptr();
    let len = match f(ptr, cap) {
        Ok(v) => v,
        Err(Error::OutOfSpace { required }) => {
            // Try again once after growing the buffer.
            buf.grow_to(required)?;
            let cap = buf.buffer_len();
            let ptr = buf.buffer_ptr();
            f(ptr, cap)?
        }
        Err(e) => return Err(e),
    };

    // SAFETY: Upheld by caller: `Ok(Some(len))` guarantees `len` elements
    // have been initialized.
    Ok(len.map(|v| unsafe { buf.assume_init(v) }))
}
