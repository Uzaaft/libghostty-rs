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

    #[doc(hidden)]
    #[derive(Debug, Clone, Copy)]
    pub struct Private;
}

/// A source of data that can be fetched using type-safe [keys](Key).
///
/// This trait is usually implemented by opaque objects like [`crate::Terminal`]
/// responsible for issuing FFI calls and converting the return value into
/// Rust-friendly types.
pub trait Source: sealed::Sealed {
    /// Get an optional value from the source using the given [`Getter`] key.
    fn get_optional<G>(&self, seed: G::Seed) -> Result<Option<G::Value<'_>>>
    where
        G: Getter<Self>;

    /// Get a non-optional value from the source using the given [`Getter`] key.
    ///
    /// This is currently implemented by calling [`Self::get_optional`],
    /// and returning [`Error::InvalidValue`] when it is `None`.
    fn get<G>(&self, seed: G::Seed) -> Result<G::Value<'_>>
    where
        G: Getter<Self>,
    {
        match self.get_optional::<G>(seed)? {
            Some(v) => Ok(v),
            None => Err(Error::InvalidValue),
        }
    }
}

/// A [`Source`] that supports reading from multiple keys in one batched operation.
///
/// In critical sections (such as rendering logic) batching reads can be used to
/// improve performance order to avoid FFI overhead. However because the ergonomics
/// of batched reads can be quite poor, we recommend using the normal [`Source::get`]
/// and [`Source::get_optional`] methods when batching does not significantly
/// increase performance.
///
/// If a source does not implement this trait, then it means there's no
/// way to read data that's more efficient than going through each key one-by-one.
pub trait MultiSource: Source {
    /// Get the values of multiple keys in one single batched operation.
    ///
    /// Only succeeds if all fetches succeed.
    ///
    /// # Example
    ///
    /// ```rust
    /// use libghostty_vt::{
    ///     Terminal,
    ///     terminal::keys,
    ///     value::MultiSource,
    /// };
    /// # use libghostty_vt::error::Result;
    /// # fn main() -> Result<()> {
    /// let mut terminal = Terminal::new(80, 24)?;
    ///
    /// // Resize to ensure we have pixel sizes as well
    /// terminal.resize(69, 42, 12, 20)?;
    ///
    /// let (cols, rows, width_px, height_px) = terminal.get_multi::<
    ///     (keys::Cols, keys::Rows, keys::WidthPx, keys::HeightPx),
    /// >(Default::default())?;
    ///
    /// assert_eq!(cols, Some(69));
    /// assert_eq!(rows, Some(42));
    /// assert_eq!(width_px, Some(69 * 12));
    /// assert_eq!(height_px, Some(42 * 20));
    /// # Ok(()) }
    ///
    /// ```
    fn get_multi<M>(&self, seeds: M::Seeds) -> Result<M::Values<'_>>
    where
        M: MultiGetter<Self>;
}

/// A target of data that can be written using type-safe [keys](Key).
///
/// This trait is usually implemented by opaque objects like [`crate::Terminal`]
/// responsible for issuing FFI calls and converting the input value
/// into C-friendly types.
pub trait Target: sealed::Sealed {
    /// Set the value corresponding to the given [`Setter`] key to a (nullable) pointer.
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
    unsafe fn set_ptr<S>(&mut self, v: *const S::CVal, _: sealed::Private) -> Result<()>
    where
        S: Setter<Self>;

    /// Set the value corresponding to the given [`Setter`] key.
    ///
    /// Note that since all [`OptionalSetter`]s are also [`Setter`]s, an
    /// optional setter key can be set via either this method or [`Self::set_optional`].
    ///
    /// Mutating a target requires exclusive access, so a setter cannot invalidate
    /// live borrows from the same object:
    ///
    /// ```compile_fail,E0502
    /// use libghostty_vt::{Terminal, terminal::keys, value::Target};
    /// let mut terminal = Terminal::new(80, 24).unwrap();
    /// let title = terminal.title().unwrap();
    /// terminal.set::<keys::Title>((), b"new title").unwrap();
    /// let _ = title;
    /// ```
    fn set<S>(&mut self, seed: S::Seed, v: S::Value<'_>) -> Result<()>
    where
        S: Setter<Self>,
    {
        let v = S::cval(seed, v)?;
        unsafe { self.set_ptr::<S>(&raw const v, sealed::Private) }
    }

    /// Set the optional value corresponding to the given [`OptionalSetter`] key.
    ///
    /// Some keys may only implement [`Setter`] instead of [`OptionalSetter`]
    /// as the C API forbids setting them to a null value, which makes this method
    /// impossible to call with them. Use [`Self::set`] instead.
    fn set_optional<S>(&mut self, seed: S::Seed, v: Option<S::Value<'_>>) -> Result<()>
    where
        S: OptionalSetter<Self>,
    {
        let v = match v {
            Some(v) => Some(S::cval(seed, v)?),
            None => None,
        };
        let v = v.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        unsafe { self.set_ptr::<S>(v, sealed::Private) }
    }
}

/// An accessor key that corresponds to a field of an opaque object `S`.
///
/// A key by itself doesn't do anything useful. A type implementing [`Key`]
/// must therefore also implement [`Getter`], [`Setter`], or both to be
/// used with [`Source`]s and [`Target`]s, but the [`Key`] trait is here
/// to store common information between the subtraits.
pub trait Key<S: ?Sized>: sealed::Sealed {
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

/// A [`Key`] that can be used to fetch data from the source object `S`.
///
/// This can only be implemented for keys whose `S` implements [`Source`],
/// in other words, keys for a C object whose data can be read from.
///
/// Methods are for internal use only and have been hidden.
pub trait Getter<S: Source + ?Sized>: Key<S> {
    /// The underlying enum tag corresponding to the key.
    ///
    /// This is distinct from [`Setter::TAG`] since the same field in the
    /// C object can use different tags depending on whether it is being read
    /// from or written to.
    const TAG: std::ffi::c_int;

    /// Convert a C value into the corresponding Rust value.
    ///
    /// A borrow of the source is required for certain keys and their return values.
    #[doc(hidden)] // impl detail
    fn from_cval(src: &S, v: Self::CVal) -> Result<Option<Self::Value<'_>>>;

    /// Optionally initialize the C value with the given seed.
    ///
    /// Defaults to returning an uninitialized [`MaybeUninit`].
    #[doc(hidden)] // impl detail
    #[must_use]
    fn init_cval(_: Self::Seed) -> MaybeUninit<Self::CVal> {
        MaybeUninit::uninit()
    }
}

/// A [`Key`] that can be used to set data in the target object `S`.
///
/// This can only be implemented for keys whose `S` implements [`Target`],
/// in other words, keys for a C object whose data can be written to.
///
/// Methods are for internal use only and have been hidden.
pub trait Setter<S: Target + ?Sized>: Key<S> {
    /// The underlying enum tag corresponding to the key.
    ///
    /// This is distinct from [`Getter::TAG`] since the same field in the
    /// C object can use different tags depending on whether it is being read
    /// from or written to.
    const TAG: std::ffi::c_int;

    /// Convert a Rust value into the corresponding C value.
    #[doc(hidden)] // impl detail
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
pub trait OptionalSetter<S: Target + ?Sized>: Setter<S> {}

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
pub trait AutoSetter<S: Target + ?Sized>: Key<S> {
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;
}
impl<S: Target + ?Sized, K: AutoSetter<S>> Setter<S> for K
where
    for<'src> K::Value<'src>: TryInto<K::CVal>,
    for<'src> <K::Value<'src> as TryInto<K::CVal>>::Error: Into<Error>,
{
    const TAG: std::ffi::c_int = K::TAG;
    fn cval(_: Self::Seed, v: Self::Value<'_>) -> Result<Self::CVal> {
        v.try_into().map_err(Into::into)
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
pub trait AutoGetter<S: Source + ?Sized>: Key<S> {
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;
}
impl<S: Source + ?Sized, K: AutoGetter<S>> Getter<S> for K
where
    K::CVal: for<'src> TryInto<K::Value<'src>>,
    for<'src> <K::CVal as TryInto<K::Value<'src>>>::Error: Into<Error>,
{
    const TAG: std::ffi::c_int = K::TAG;
    fn from_cval(_: &S, v: Self::CVal) -> Result<Option<Self::Value<'_>>> {
        v.try_into().map_err(Into::into).map(Some)
    }
}

/// You might be asking yourself again, isn't one ginoromous macro enough?
/// Why on earth would you make yet another huge fuck off macro?
/// To that I would say, my wrist pain rewards doing more with fewer keystrokes.
macro_rules! keys {
    (@value_def [] $value:ty) => {
        type Value<'src> = $value;
    };
    (@value_def [$vlt:lifetime] $value:ty) => {
        type Value<$vlt> = $value;
    };

    (@getter_impl [$(#[$kmeta:meta])*] [$($impl_lt:lifetime),*], $source:ty, $name:ident, $gmod:ident, $gtag:ident $(as $gfn:ident)? $(($greq:ident))? |$gv:ident $(, $src:ident)?| $gbody:expr) => {
        $(#[$kmeta])*
        impl<$($impl_lt),*> $crate::value::Getter<$source> for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$gmod::$gtag;
            #[allow(
                clippy::elidable_lifetime_names,
                reason = "required when $source has its own lifetime parameters"
            )]
            fn from_cval<'src>(
                _src: &'src $source,
                $gv: Self::CVal
            ) -> $crate::error::Result<Option<Self::Value<'src>>> {
                $(let $src = _src;)?
                $gbody
            }
        }
    };
    (@getter_impl [$(#[$kmeta:meta])*] [$($impl_lt:lifetime),*], $source:ty, $name:ident, $gmod:ident, $gtag:ident $(as $gfn:ident)? $(($greq:ident))?) => {
        $(#[$kmeta])*
        impl<$($impl_lt),*> $crate::value::AutoGetter<$source> for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$gmod::$gtag;
        }
    };

    (@setter_impl [$(#[$kmeta:meta])*] [$($impl_lt:lifetime),*], $source:ty, $name:ident, $smod:ident, $stag:ident $(as $sfn:ident)? $(($sreq:ident))? |$sv:ident| $sbody:expr) => {
        $(#[$kmeta])*
        impl<$($impl_lt),*> $crate::value::Setter<$source> for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
            fn cval((): Self::Seed, $sv: Self::Value<'_>) -> $crate::error::Result<Self::CVal> { $sbody }
        }
        $crate::value::keys! { @opt_setter_impl [$(#[$kmeta])*] [$($impl_lt),*], $source, $name, [$($sreq)?] }
    };
    (@setter_impl [$(#[$kmeta:meta])*] [$($impl_lt:lifetime),*], $source:ty, $name:ident, $smod:ident, $stag:ident $(as $sfn:ident)? $(($sreq:ident))?) => {
        $(#[$kmeta])*
        impl<$($impl_lt),*> $crate::value::AutoSetter<$source> for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
        }
        $crate::value::keys! { @opt_setter_impl [$(#[$kmeta])*] [$($impl_lt),*], $source, $name, [$($sreq)?] }
    };

    (@opt_setter_impl [$(#[$kmeta:meta])*] [$($impl_lt:lifetime),*], $source:ty, $name:ident, []) => {
        $(#[$kmeta])*
        impl<$($impl_lt),*> $crate::value::OptionalSetter<$source> for $name {}
    };
    (@opt_setter_impl $kmeta:tt [$($impl_lt:lifetime),*], $source:ty, $name:ident, [required]) => {};

    (@setter_method $kmeta:tt $name:ident, $value:ty, $vlt:tt, [], $sm:tt, $sreq:tt) => {};
    (@setter_method [$(#[$kmeta:meta])*] $name:ident, $value:ty, [$($vlt:lifetime)?], [$sfn:ident], [$(#[$m:meta])*], []) => {
        $(#[$kmeta])*
        $(#[$m])*
        pub fn $sfn<$($vlt,)? V>(&$($vlt)? mut self, v: V) -> $crate::error::Result<&$($vlt)? mut Self>
        where
            V: ::core::convert::Into<::core::option::Option<$value>>
        {
            <Self as $crate::value::Target>::set_optional::<$name>(self, (), v.into())?;
            Ok(self)
        }
    };

    (@setter_method [$(#[$kmeta:meta])*] $name:ident, $value:ty, [$($vlt:lifetime)?], [$sfn:ident], [$(#[$m:meta])*], [required]) => {
        $(#[$kmeta])*
        $(#[$m])*
        pub fn $sfn<$($vlt)?>(&$($vlt)? mut self, v: $value) -> $crate::error::Result<&mut Self> {
            <Self as $crate::value::Target>::set::<$name>(self, (), v)?;
            Ok(self)
        }
    };

    (@getter_method $kmeta:tt $name:ident, $value:ty, $vlt:tt, [], $gm:tt, $greq:tt) => {};
    (@getter_method [$(#[$kmeta:meta])*] $name:ident, $value:ty, [$($vlt:lifetime)?], [$gfn:ident], [$(#[$m:meta])*], []) => {
        $(#[$kmeta])*
        $(#[$m])*
        pub fn $gfn$(<$vlt>)?(&$($vlt)? self) -> $crate::error::Result<$value>
        {
            <Self as $crate::value::Source>::get::<$name>(self, ())
        }
    };

    (@getter_method [$(#[$kmeta:meta])*] $name:ident, $value:ty, [$($vlt:lifetime)?], [$gfn:ident], [$(#[$m:meta])*], [optional]) => {
        $(#[$kmeta])*
        $(#[$m])*
        pub fn $gfn$(<$vlt>)?(&$($vlt)? self) -> $crate::error::Result<::core::option::Option<$value>> {
            <Self as $crate::value::Source>::get_optional::<$name>(self, ())
        }
    };

    (@src_list $head:ty $(, $tail:ty)*) => {
        concat!("[`", stringify!($head), "`]" $(, ", [`", stringify!($tail), "`]")*)
    };
    (@method_list $fn:ident, $head:ty $(, $tail:ty)*) => {
        concat!("[`", stringify!($head), "::", stringify!($fn), "`]" $(, ", [`", stringify!($tail), "::", stringify!($fn), "`]")*)
    };
    (@key_doc [$($source:ty),+], [], []) => {
        concat!("Key type for ", $crate::value::keys!(@src_list $($source),+), ".")
    };
    (@key_doc [$($source:ty),+], [$gfn:ident], []) => {
        concat!(
            "Key type for ", $crate::value::keys!(@src_list $($source),+), ".\n\n",
            "Corresponding getter: ", $crate::value::keys!(@method_list $gfn, $($source),+), ".",
        )
    };
    (@key_doc [$($source:ty),+], [], [$sfn:ident]) => {
        concat!(
            "Key type for ", $crate::value::keys!(@src_list $($source),+), ".\n\n",
            "Corresponding setter: ", $crate::value::keys!(@method_list $sfn, $($source),+), ".",
        )
    };
    (@key_doc [$($source:ty),+], [$gfn:ident], [$sfn:ident]) => {
        concat!(
            "Key type for ", $crate::value::keys!(@src_list $($source),+), ".\n\n",
            "Corresponding getter: ", $crate::value::keys!(@method_list $gfn, $($source),+), ".\n\n",
            "Corresponding setter: ", $crate::value::keys!(@method_list $sfn, $($source),+), ".",
        )
    };

    (@struct_def [$(#[$kmeta:meta])*] [$vis:vis] $sources:tt, $gfn:tt, $sfn:tt, $name:ident) => {
        $(#[$kmeta])*
        #[doc = $crate::value::keys!(@key_doc $sources, $gfn, $sfn)]
        #[derive(Debug, Clone, Copy)]
        $vis struct $name;
        $(#[$kmeta])*
        impl $crate::value::sealed::Sealed for $name {}
    };

    (@impl_targets
        [],
        $impl_lt:tt, $kmeta:tt, $name:ident, $vlt:tt, $cval:ty, $gmod:ident, $smod:ident, $value:ty,
        $(get $get_body:tt)?
        $(set $set_body:tt)?
    ) => {};
    (@impl_targets
        [$head:ty $(, $tail:ty)*],
        $impl_lt:tt, $kmeta:tt, $name:ident, $vlt:tt, $cval:ty, $gmod:ident, $smod:ident, $value:ty,
        $(get { $(#[$gm:meta])* $gtag:ident $(as $gfn:ident)? $(($greq:ident))? $(|$gv:ident $(, $src:ident)?| $gbody:expr)? })?
        $(set { $(#[$sm:meta])* $stag:ident $(as $sfn:ident)? $(($sreq:ident))? $(|$sv:ident| $sbody:expr)? })?
    ) => {
        $crate::value::keys! { @key_trait_impl $kmeta $impl_lt, $head, $name, $vlt, $cval, $value }
        $($crate::value::keys! { @getter_impl $kmeta $impl_lt, $head, $name, $gmod, $gtag $(as $gfn)? $(($greq))? $(|$gv $(, $src)?| $gbody)? })?
        $($crate::value::keys! { @setter_impl $kmeta $impl_lt, $head, $name, $smod, $stag $(as $sfn)? $(($sreq))? $(|$sv| $sbody)? })?
        $crate::value::keys! {
            @impl_targets
            [$($tail),*],
            $impl_lt, $kmeta, $name, $vlt, $cval, $gmod, $smod, $value,
            $(get { $(#[$gm])* $gtag $(as $gfn)? $(($greq))? $(|$gv $(, $src)?| $gbody)? })?
            $(set { $(#[$sm])* $stag $(as $sfn)? $(($sreq))? $(|$sv| $sbody)? })?
        }
    };

    (@key_impl
        $impl_meta:tt $impl_lt:tt $sources:tt, $gmod:ident, $smod:ident,
        $kmeta:tt $vis:tt $name:ident, $vlt:tt, [$cval:ty $(, $_:ty)?], $value:ty,
        $(get { $(#[$gm:meta])* $gtag:ident $(as $gfn:ident)? $(($greq:ident))? $(|$gv:ident $(, $src:ident)?| $gbody:expr)? })?
        $(set { $(#[$sm:meta])* $stag:ident $(as $sfn:ident)? $(($sreq:ident))? $(|$sv:ident| $sbody:expr)? })?
        => [$($methods:tt)*]
        => $($rest:tt)*
    ) => {
        $crate::value::keys! {
            @struct_def $kmeta $vis $sources, [$($($gfn)?)?], [$($($sfn)?)?], $name
        }

        $crate::value::keys! {
            @impl_targets
            $sources,
            $impl_lt, $kmeta, $name, $vlt, $cval, $gmod, $smod, $value,
            $(get { $(#[$gm])* $gtag $(as $gfn)? $(($greq))? $(|$gv $(, $src)?| $gbody)? })?
            $(set { $(#[$sm])* $stag $(as $sfn)? $(($sreq))? $(|$sv| $sbody)? })?
        }

        $crate::value::keys! {
            @items $impl_meta $impl_lt $sources, $gmod, $smod,
            [
                $($methods)*
                $( $crate::value::keys!(@getter_method $kmeta $name, $value, $vlt, [$($gfn)?], [$(#[$gm])*], [$($greq)?]); )?
                $( $crate::value::keys!(@setter_method $kmeta $name, $value, $vlt, [$($sfn)?], [$(#[$sm])*], [$($sreq)?]); )?
            ]
            $($rest)*
        }
    };

    (@key_trait_impl [$(#[$kmeta:meta])*] [$($impl_lt:lifetime),*], $source:ty, $name:ident, $vlt:tt, $cval:ty, $value:ty) => {
        $(#[$kmeta])*
        impl<$($impl_lt),*> $crate::value::Key<$source> for $name {
            type Seed = ();
            type CVal = $cval;
            $crate::value::keys! { @value_def $vlt $value }
        }
    };

    (@emit_methods $impl_meta:tt $impl_lt:tt [], $methods:tt) => {};
    (@emit_methods [$(#[$impl_meta:meta])*] [$($impl_lt:lifetime),*] [$head:ty $(, $tail:ty)*], [$($methods:tt)*]) => {
        $(#[$impl_meta])*
        impl<$($impl_lt),*> $head {
            $($methods)*
        }
        $crate::value::keys! { @emit_methods [$(#[$impl_meta])*] [$($impl_lt),*] [$($tail),*], [$($methods)*] }
    };

    (@items
        $impl_meta:tt $impl_lt:tt $sources:tt, $gmod:ident, $smod:ident,
        $methods:tt
        $(#[$kmeta:meta])* ($vis:vis) $name:ident $(<$vlt:lifetime>)? : $value:ty $(= $cval:ty)? { $($body:tt)* }
        $($rest:tt)*
    ) => {
        $crate::value::keys! {
            @key_impl
            $impl_meta $impl_lt $sources, $gmod, $smod,
            [$(#[$kmeta])*] [$vis] $name, [$($vlt)?], [$($cval,)? $value], $value,
            $($body)*
            => $methods
            => $($rest)*
        }
    };
    (@items
        $impl_meta:tt $impl_lt:tt $sources:tt, $gmod:ident, $smod:ident,
        $methods:tt
        $(#[$kmeta:meta])* $name:ident $(<$vlt:lifetime>)? : $value:ty $(= $cval:ty)? { $($body:tt)* }
        $($rest:tt)*
    ) => {
        $crate::value::keys! {
            @key_impl
            $impl_meta $impl_lt $sources, $gmod, $smod,
            [$(#[$kmeta])*] [pub] $name, [$($vlt)?], [$($cval,)? $value], $value,
            $($body)*
            => $methods
            => $($rest)*
        }
    };
    (@items
        $impl_meta:tt $impl_lt:tt $sources:tt, $gmod:ident, $smod:ident,
        []
    ) => {};
    (@items
        $impl_meta:tt $impl_lt:tt $sources:tt, $gmod:ident, $smod:ident,
        $methods:tt
    ) => {
        $crate::value::keys!(@emit_methods $impl_meta $impl_lt $sources, $methods);
    };

    (
        $(#[$impl_meta:meta])*
        impl<$($impl_lt:lifetime),* $(,)?> [$($source:ty),+ $(,)?] {
            tags get = $gmod:ident, set = $smod:ident;
            $($items:tt)*
        }
    ) => {
        $crate::value::keys!(@items [$(#[$impl_meta])*] [$($impl_lt),*] [$($source),+], $gmod, $smod, [] $($items)*);
    };
    (
        $(#[$impl_meta:meta])*
        impl [$($source:ty),+ $(,)?] {
            tags get = $gmod:ident, set = $smod:ident;
            $($items:tt)*
        }
    ) => {
        $crate::value::keys!(@items [$(#[$impl_meta])*] [] [$($source),+], $gmod, $smod, [] $($items)*);
    };
    (
        $(#[$impl_meta:meta])*
        impl<$($impl_lt:lifetime),* $(,)?> $source:ty {
            tags get = $gmod:ident, set = $smod:ident;
            $($items:tt)*
        }
    ) => {
        $crate::value::keys!(@items [$(#[$impl_meta])*] [$($impl_lt),*] [$source], $gmod, $smod, [] $($items)*);
    };
    (
        $(#[$impl_meta:meta])*
        impl $source:ty {
            tags get = $gmod:ident, set = $smod:ident;
            $($items:tt)*
        }
    ) => {
        $crate::value::keys!(@items [$(#[$impl_meta])*] [] [$source], $gmod, $smod, [] $($items)*);
    };
}
pub(crate) use keys;

/// Trait for tuples of [`Getter`] keys.
///
/// Methods are for internal use only and have been hidden.
pub trait MultiGetter<S: Source + ?Sized>: sealed::Sealed {
    /// Array of getter tags for this key tuple.
    const TAGS: &'static [::std::ffi::c_int];

    /// Tuple of the types used to initialize C values, before they're
    /// written to by the C library during fetching ([`Getter`]) or
    /// received by the C library during updating ([`Setter`]).
    ///
    /// The vast majority of keys do not need a seed value, so most of
    /// the seed types are `()`.
    type Seeds;

    /// Tuple of the types of the fields associated with the keys in the C API,
    /// wrapped in [`MaybeUninit`]s.
    type CVals;

    /// `[*mut c_void; N]` for the impl's arity.
    #[doc(hidden)] // impl detail
    type OutPtrs: AsMut<[*mut ::core::ffi::c_void]>;

    /// Tuple of the types of the fields associated with the keys in the Rust API.
    ///
    /// Since field data can borrow from the owning C object, there's
    /// a `'src` lifetime marker to denote the borrow relationship.
    type Values<'src>
    where
        S: 'src;

    /// Optionally initialize the tuple of C values given a tuple of seeds,
    /// delegating to each tuple member's [`Getter::init_cval`] implementation.
    #[doc(hidden)] // impl detail
    #[must_use]
    fn init_cvals(seeds: Self::Seeds) -> Self::CVals;

    /// Convert a mutable tuple of (possibly uninitialized) C values
    /// into an array of type-erased out pointers for the FFI call.
    #[doc(hidden)] // impl detail
    fn out_ptrs(raw: &mut Self::CVals) -> Self::OutPtrs;

    /// Convert the tuple of C values back into Rust values.
    #[doc(hidden)] // impl detail
    fn from_cvals(src: &S, raw: Self::CVals) -> Result<Self::Values<'_>>;
}

/// We love macros in this household.
macro_rules! impl_multi_getter {
    ($N:literal; ($T0:ident, $i0:tt) $(, ($Tn:ident, $in:tt))* $(,)?) => {
        impl<$T0 $(, $Tn)*> $crate::value::sealed::Sealed for ($T0, $($Tn,)*)
        where
            $T0: $crate::value::sealed::Sealed,
            $( $Tn: $crate::value::sealed::Sealed, )*
        {}

        impl<S, $T0 $(, $Tn)*> $crate::value::MultiGetter<S> for ($T0, $($Tn,)*)
        where
            S: $crate::value::Source + ?::core::marker::Sized,
            $T0: $crate::value::Getter<S>,
            $( $Tn: $crate::value::Getter<S>, )*
        {
            const TAGS: &'static [::core::ffi::c_int] = &[$T0::TAG, $($Tn::TAG),*];

            type Seeds = ($T0::Seed, $($Tn::Seed,)*);
            type CVals = (
                ::core::mem::MaybeUninit::<$T0::CVal>,
                $(::core::mem::MaybeUninit<$Tn::CVal>,)*
            );
            type OutPtrs = [*mut ::core::ffi::c_void; $N];
            type Values<'src> = (
                ::core::option::Option::<$T0::Value<'src>>,
                $(::core::option::Option<$Tn::Value<'src>>,)*
            ) where S: 'src;

            fn init_cvals(seeds: Self::Seeds) -> Self::CVals {
                ($T0::init_cval(seeds.$i0), $($Tn::init_cval(seeds.$in),)*)
            }

            fn out_ptrs(raw: &mut Self::CVals) -> Self::OutPtrs {
                [(&raw mut raw.$i0).cast() $(, (&raw mut raw.$in).cast())*]
            }

            fn from_cvals(
                src: &S,
                raw: Self::CVals,
            ) -> $crate::error::Result<Self::Values<'_>> {
                Ok((
                    $T0::from_cval(src, unsafe { raw.$i0.assume_init() })?,
                    $( $Tn::from_cval(src, unsafe { raw.$in.assume_init() })?, )*
                ))
            }
        }
    };
}

impl_multi_getter!(1; (T0, 0));
impl_multi_getter!(2; (T0, 0), (T1, 1));
impl_multi_getter!(3; (T0, 0), (T1, 1), (T2, 2));
impl_multi_getter!(4; (T0, 0), (T1, 1), (T2, 2), (T3, 3));
impl_multi_getter!(5; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4));
impl_multi_getter!(6; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4), (T5, 5));
impl_multi_getter!(7; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4), (T5, 5), (T6, 6));
impl_multi_getter!(8; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4), (T5, 5), (T6, 6), (T7, 7));
impl_multi_getter!(9; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4), (T5, 5), (T6, 6), (T7, 7), (T8, 8));
impl_multi_getter!(10; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4), (T5, 5), (T6, 6), (T7, 7), (T8, 8), (T9, 9));
impl_multi_getter!(11; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4), (T5, 5), (T6, 6), (T7, 7), (T8, 8), (T9, 9), (T10, 10));
impl_multi_getter!(12; (T0, 0), (T1, 1), (T2, 2), (T3, 3), (T4, 4), (T5, 5), (T6, 6), (T7, 7), (T8, 8), (T9, 9), (T10, 10), (T11, 11));
// The standard library stops at arity 12.
// If you need more, please stop and examine yourself and
// ask yourself: "How's my life gone so terribly wrong!?"
