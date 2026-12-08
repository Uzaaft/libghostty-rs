//! Transferring values to and from the C API.
//!
//! libghostty-vt uses a fully type-erased, extensible key-based system to
//! interface with its opaque handle types. While it provides great API and ABI
//! stability, it sacrifices type safety so completely that the raw API is
//! completely unsafe to expose in Rust bindings.
//!
//! Instead, we have created a framework that models each data [key](Key)
//! using independent types and traits that together carry enough information
//! to interact with the C API completely safely.
//!
//! All traits listed here are **sealed traits**, meaning they cannot be
//! implemented by other crates. They are meant to be implemented by the
//! library only. Check out the documentation accompanying each trait for
//! what they all do.

use std::mem::MaybeUninit;

use crate::error::{Error, Result};

pub(crate) mod sealed {
    pub trait Sealed {}
    pub struct Private;
}

/// A source of data that can be fetched using type-safe [keys](Key).
///
/// This trait is usually implemented by opaque objects like [`crate::Terminal`]
/// responsible for issuing FFI calls and converting the return value into
/// Rust-friendly types.
pub trait Source<'alloc>: sealed::Sealed {
    /// Get an optional value from the source using the given [`Getter`] key.
    fn get_optional<G>(&self, seed: G::Seed) -> Result<Option<G::Value<'_>>>
    where
        G: Getter<'alloc, For<'alloc> = Self>;

    /// Get a non-optional value from the source using the given [`Getter`] key.
    ///
    /// This is currently implemented by calling [`Self::get_optional`],
    /// and returning [`Error::InvalidValue`] when it is `None`.
    fn get<G>(&self, seed: G::Seed) -> Result<G::Value<'_>>
    where
        G: Getter<'alloc, For<'alloc> = Self>,
    {
        match self.get_optional::<G>(seed)? {
            Some(v) => Ok(v),
            None => Err(Error::InvalidValue),
        }
    }
}

/// A target of data that can be written using type-safe [keys](Key).
///
/// This trait is usually implemented by opaque objects like [`crate::Terminal`]
/// responsible for issuing FFI calls and converting the input value
/// into C-friendly types.
pub trait Target<'alloc>: sealed::Sealed {
    /// Set the value corresponding to the given [`Getter`] key to a (nullable) pointer.
    ///
    /// This is the fundamental primitive of [`Target`], but can be used rather
    /// dangerously due to the presence of the raw pointer. As such we don't
    /// trust general consumers with this method. Use [`Self::set_optional`]
    /// and [`Self::set`] instead.
    ///
    /// # Safety
    ///
    /// Caller must ensure that either `v` is null, or `v` points to a valid
    /// value of `S::CVal`, as expected by the C API.
    #[doc(hidden)]
    unsafe fn set_ptr<S>(&self, v: *const S::CVal, _: sealed::Private) -> Result<()>
    where
        S: Setter<'alloc, For<'alloc> = Self>;

    /// Set the value corresponding to the given [`Setter`] key.
    ///
    /// Note that since all [`OptionalSetter`]s are also [`Setter`]s, an
    /// optional setter key can be set via either this method or [`Self::set_optional`].
    fn set<S>(&self, seed: S::Seed, v: S::Value<'_>) -> Result<()>
    where
        S: Setter<'alloc, For<'alloc> = Self>,
    {
        let v = S::cval(seed, v)?;
        unsafe { self.set_ptr::<S>(&raw const v, sealed::Private) }
    }

    /// Set the optional value corresponding to the given [`OptionalSetter`] key.
    ///
    /// Some keys may only implement [`Setter`] instead of [`OptionalSetter`]
    /// as the C API forbids setting them to a null value, which makes this method
    /// impossible to call with them. Use [`Self::set`] instead.
    fn set_optional<S>(&self, seed: S::Seed, v: Option<S::Value<'_>>) -> Result<()>
    where
        S: OptionalSetter<'alloc, For<'alloc> = Self>,
    {
        let v = match v {
            Some(v) => Some(S::cval(seed, v)?),
            None => None,
        };
        let v = v.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        unsafe { self.set_ptr::<S>(v, sealed::Private) }
    }
}

/// An accessor key that corresponds to a field of an opaque object.
///
/// A key by itself doesn't do anything useful. A type implementing [`Key`]
/// must therefore also implement [`Getter`], [`Setter`], or both to be
/// used with [`Source`]s and [`Target`]s, but the [`Key`] trait is here
/// to store common information between the subtraits.
pub trait Key: sealed::Sealed {
    /// The source of the data to be accessed.
    ///
    /// The `'alloc` lifetime is here to avoid adding lifetimes to the
    /// key type itself.
    type For<'alloc>;

    /// The type used to initialize C values, before they're written to
    /// by the C library during fetching ([`Getter`]) or received by
    /// the C library during updating ([`Setter`]).
    ///
    /// The vast majority of keys do not need a seed value, so this type
    /// is usually `()`.
    type Seed;

    /// The type of the field associated with the key in the C API.
    type CVal;

    /// The type of the field associated with the key in the Rust API.
    ///
    /// Since the field data can borrow from the owning C object, there's
    /// a `'src` lifetime marker to denote the borrow relationship.
    type Value<'src>;
}

/// A [`Key`] that can be used to fetch data from the source object.
///
/// This can only be implemented for keys whose `For` associated type
/// implements [`Source`], in other words, keys for a C object whose
/// data can be read from.
pub trait Getter<'alloc>: Key
where
    Self::For<'alloc>: Source<'alloc>,
{
    /// The underlying enum tag corresponding to the key.
    ///
    /// This is distinct from [`Setter::TAG`] since the same field in the
    /// C object can use different tags depending on whether it is being read
    /// from or written to.
    const TAG: std::ffi::c_int;

    /// Convert a C value into the corresponding Rust value.
    ///
    /// A borrow of the source is required for certain keys and their return values.
    fn from_cval<'src>(
        src: &'src Self::For<'alloc>,
        v: Self::CVal,
    ) -> Result<Option<Self::Value<'src>>>;

    /// Optionally initialize the C value with the given seed.
    ///
    /// Defaults to returning an uninitialized [`MaybeUninit`].
    fn init_cval(_: Self::Seed) -> MaybeUninit<Self::CVal> {
        MaybeUninit::uninit()
    }
}

/// A [`Key`] that can be used to set data in the source object.
///
/// This can only be implemented for keys whose `For` associated type
/// implements [`Target`], in other words, keys for a C object whose
/// data can be written to.
pub trait Setter<'alloc>: Key
where
    Self::For<'alloc>: Target<'alloc>,
{
    /// The underlying enum tag corresponding to the key.
    ///
    /// This is distinct from [`Getter::TAG`] since the same field in the
    /// C object can use different tags depending on whether it is being read
    /// from or written to.
    const TAG: std::ffi::c_int;

    /// Convert a Rust value into the corresponding C value.
    fn cval(seed: Self::Seed, v: Self::Value<'_>) -> Result<Self::CVal>;
}

/// A marker trait for setters that can be supplied with optional values.
///
/// In the C API, certain setters are notable for disallowing null pointers,
/// which are normally used to restore a field back to its original value.
///
/// Since in Rust it's not possible to subtract a method based on traits
/// (not until negative trait assertions like !Optional) come along, we
/// decided to mark most setters with this trait instead.
pub trait OptionalSetter<'alloc>: Setter<'alloc>
where
    Self::For<'alloc>: Target<'alloc>,
{
}

/// A [`Setter`] that works for most types.
///
/// More specifically, we implement `AutoSetter` when the underlying C value
/// can be converted into the Rust value via the standard [`TryInto`] trait,
/// provided the [`TryInto`] implementation returns a libghostty error.
///
/// While this is satisfied by most types in the API, for special types that
/// require specialized conversion logic, we implement [`Setter`] directly
/// instead.
///
/// A blanket implementation implements [`Setter`] for all [`AutoSetter`],
/// fulfilling the above criteria, so in practice an [`AutoSetter`] can be
/// used whenever a [`Setter`] is required.
pub trait AutoSetter: Key {
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;
}
impl<'alloc, S: AutoSetter> Setter<'alloc> for S
where
    Self::For<'alloc>: Target<'alloc>,
    for<'src> S::Value<'src>: TryInto<S::CVal>,
    for<'src> <S::Value<'src> as TryInto<S::CVal>>::Error: Into<Error>,
{
    const TAG: std::ffi::c_int = S::TAG;
    fn cval(_: Self::Seed, v: Self::Value<'_>) -> Result<Self::CVal> {
        v.try_into().map_err(|e| e.into())
    }
}
/// A [`Getter`] that works for most types.
///
/// More specifically, we implement `AutoGetter` when the Rust value can be
/// converted into the underlying C value via the standard [`TryInto`] trait,
/// provided the [`TryInto`] implementation returns a libghostty error.
///
/// While this is satisfied by most types in the API, for special types that
/// require specialized conversion logic, we implement [`Getter`] directly
/// instead.
///
/// A blanket implementation implements [`Getter`] for all [`AutoGetter`],
/// fulfilling the above criteria, so in practice an [`AutoGetter`] can be
/// used whenever a [`Getter`] is required.
pub trait AutoGetter: Key {
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;
}
impl<'alloc, G: AutoGetter> Getter<'alloc> for G
where
    Self::For<'alloc>: Source<'alloc>,
    G::CVal: for<'src> TryInto<G::Value<'src>>,
    for<'src> <G::CVal as TryInto<G::Value<'src>>>::Error: Into<Error>,
{
    const TAG: std::ffi::c_int = G::TAG;
    fn from_cval<'src>(
        _: &'src Self::For<'alloc>,
        v: Self::CVal,
    ) -> Result<Option<Self::Value<'src>>> {
        v.try_into().map_err(|e| e.into()).map(Some)
    }
}

/// You might be asking yourself again, isn't one ginoromous macro enough?
/// Why on earth would you make yet another huge fuck off macro?
/// To that I would say, my wrist pain rewards doing more with fewer keystrokes.
macro_rules! keys {
    // Assume CVal = Value if a CVal is not given, and move on
    (@key [$($vlt:lifetime)?] [] $value:ty, $($rest:tt)*) => {
        $crate::value::keys! { @key_impl [$value] [$($vlt)?] $value, $($rest)* }
    };
    (@key [$($vlt:lifetime)?] [$cval:ty] $value:ty, $($rest:tt)*) => {
        $crate::value::keys! { @key_impl [$cval] [$($vlt)?] $value, $($rest)* }
    };

    // Fallback to a dummy 'src lifetime if one is not given
    (@value_def [] $value:ty) => {
        type Value<'src> = $value;
    };
    (@value_def [$vlt:lifetime] $value:ty) => {
        type Value<$vlt> = $value;
    };

    // Main key implementation
    (@key_impl [$cval:ty] [$($vlt:lifetime)?] $value:ty, $lt:lifetime, $source:ty, $gmod:ident, $smod:ident, $name:ident, {
        $(get { $($gmap:tt)* })?
        $(set { $($smap:tt)* })?
    }) => {
        impl $crate::value::Key for $name {
            type For<$lt> = $source;
            type Seed = ();
            type CVal = $cval;
            $crate::value::keys! { @value_def [$($vlt)?] $value }
        }
        $($crate::value::keys! { @getter_impl $name, $gmod, $($gmap)* })?
        $($crate::value::keys! { @setter_impl $name, $smod, $($smap)* })?
    };

    // Manual getter impl via fake closure
    (@getter_impl $name:ident, $gmod:ident, $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))? |$gv:ident $(, $src:ident)?| $gbody:expr) => {
        impl<'alloc> $crate::value::Getter<'alloc> for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$gmod::$gtag;
            fn from_cval<'src>(
                _src: &'src Self::For<'alloc>,
                $gv: Self::CVal
            ) -> $crate::error::Result<Option<Self::Value<'src>>> {
                $(let $src = _src;)?
                $gbody
            }
        }
    };
    // Auto getter impl
    (@getter_impl $name:ident, $gmod:ident, $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))?) => {
        impl $crate::value::AutoGetter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$gmod::$gtag;
        }
    };
    // Manual setter impl via fake closure
    (@setter_impl $name:ident, $smod:ident, $(#[$gm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))? |$sv:ident| $sbody:expr) => {
        impl $crate::value::Setter<'_> for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
            fn cval(_: Self::Seed, $sv: Self::Value<'_>) -> $crate::error::Result<Self::CVal> { $sbody }
        }
        $crate::value::keys! { @opt_setter_impl $name, [$($sreq)?] }
    };
    // Auto setter impl
    (@setter_impl $name:ident, $smod:ident, $(#[$gm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))?) => {
        impl $crate::value::AutoSetter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
        }
        $crate::value::keys! { @opt_setter_impl $name, [$($sreq)?] }
    };

    // Optional setter impl. Only adds the impl block if marked as (required)
    (@opt_setter_impl $name:ident, []) => {
        impl $crate::value::OptionalSetter<'_> for $name {}
    };
    (@opt_setter_impl $name:ident, [required]) => {};

    // Regular setter method (optional by default)
    (@setter_method $name:ident, $value:ty, $($vlt:lifetime)?, $sfn:ident, [$(#[$m:meta])*], []) => {
        $(#[$m])*
        pub fn $sfn<$($vlt,)? V>(&$($vlt)? mut self, v: V) -> $crate::error::Result<&$($vlt)? mut Self>
        where
            V: ::core::convert::Into<::core::option::Option<$value>>
        {
            <Self as $crate::value::Target>::set_optional::<$name>(self, (), v.into())?;
            Ok(self)
        }
    };

    // Strict setter method (no optional values to be found)
    (@setter_method $name:ident, $value:ty, $($vlt:lifetime)?, $sfn:ident, [$(#[$m:meta])*], [required]) => {
        $(#[$m])*
        pub fn $sfn<$($vlt)?>(&$($vlt)? mut self, v: $value) -> $crate::error::Result<&mut Self> {
            <Self as $crate::value::Target>::set::<$name>(self, (), v)?;
            Ok(self)
        }
    };

    // Regular getter method (returns plain value by default)
    (@getter_method $name:ident, $value:ty, $($vlt:lifetime)?, $gfn:ident, [$(#[$m:meta])*], []) => {
        $(#[$m])*
        pub fn $gfn$(<$vlt>)?(&$($vlt)? self) -> $crate::error::Result<$value>
        {
            <Self as $crate::value::Source>::get::<$name>(self, ())
        }
    };

    // Regular getter method (returns optional value by default)
    (@getter_method $name:ident, $value:ty, $($vlt:lifetime)?, $gfn:ident, [$(#[$m:meta])*], [optional]) => {
        $(#[$m])*
        pub fn $gfn$(<$vlt>)?(&$($vlt)? self) -> $crate::error::Result<::core::option::Option<$value>> {
            <Self as $crate::value::Source>::get_optional::<$name>(self, ())
        }
    };

    // Inject the value's lifetime token into each method. (Does this look silly? Yes. Is this necessary? Also yes.)
    //
    // Case with custom lifetime
    (@methods $name:ident, $value:ty, $vlt:lifetime, {
        $(get { $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))? $(|$gv:ident $(,$src: ident)?| $gbody:expr)? })?
        $(set { $(#[$sm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))? $(|$sv:ident| $sbody:expr)? })?
    }) => {
        $(
            $crate::value::keys!(@getter_method $name, $value, $vlt, $gfn, [$(#[$gm])*], [$($greq)?]);
        )?
        $(
            $crate::value::keys!(@setter_method $name, $value, $vlt, $sfn, [$(#[$sm])*], [$($sreq)?]);
        )?
    };
    // Case without custom lifetime
    (@methods $name:ident, $value:ty, , {
        $(get { $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))? $(|$gv:ident| $gbody:expr)? })?
        $(set { $(#[$sm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))? $(|$sv:ident| $sbody:expr)? })?
    }) => {
        $(
            $crate::value::keys!(@getter_method $name, $value, , $gfn, [$(#[$gm])*], [$($greq)?]);
        )?
        $(
            $crate::value::keys!(@setter_method $name, $value, , $sfn, [$(#[$sm])*], [$($sreq)?]);
        )?
    };

    // Finally, the main entrypoint that ties everything together:
    (
        $(#[$impl_meta:meta])*
        impl<$lt:lifetime> $source:ty {
            tags get = $gmod:ident, set = $smod:ident;
            $(
                $name:ident $(<$vlt:lifetime>)? : $value:ty $(= $cval:ty)? { $($body:tt)* }
            )*
        }
    ) => {
        $(
            #[doc = concat!("Key type for [`", stringify!($source), "`].")]
            #[derive(Debug, Clone, Copy)]
            pub struct $name;
            impl $crate::value::sealed::Sealed for $name {}

            $crate::value::keys!(@key [$($vlt)?] [$($cval)?] $value, $lt, $source, $gmod, $smod, $name, { $($body)* });
        )*
        $(#[$impl_meta])*
        impl<$lt> $source {
            $( $crate::value::keys!(@methods $name, $value, $($vlt)?, { $($body)* }); )*
        }
    };
}
pub(crate) use keys;
