use std::mem::MaybeUninit;

use crate::error::{Error, Result};

pub(crate) mod sealed {
    pub trait Sealed {}
}

pub trait Source<'alloc> {
    fn get_optional<G>(&self, seed: G::Seed) -> Result<Option<G::Value<'_>>>
    where
        G: Getter<'alloc, For<'alloc> = Self>;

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

pub trait Target<'alloc> {
    unsafe fn set_ptr<S>(&self, v: *const S::CVal) -> Result<()>
    where
        S: Setter<'alloc, For<'alloc> = Self>;

    fn set_optional<S>(&self, seed: S::Seed, v: Option<S::Value<'_>>) -> Result<()>
    where
        S: OptionalSetter<'alloc, For<'alloc> = Self>,
    {
        let v = match v {
            Some(v) => Some(S::cval(seed, v)?),
            None => None,
        };
        let v = v.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        unsafe { self.set_ptr::<S>(v) }
    }

    fn set<S>(&self, seed: S::Seed, v: S::Value<'_>) -> Result<()>
    where
        S: Setter<'alloc, For<'alloc> = Self>,
    {
        let v = S::cval(seed, v)?;
        unsafe { self.set_ptr::<S>(&raw const v) }
    }
}

/// A key that corresponds to a field from a source object.
///
/// This is a sealed trait. Downstream users of this crate cannot implement
/// this trait. If there's a key not modelled by these bindings, please
/// open an issue on our issue tracker.
pub trait Key: sealed::Sealed {
    /// The source of the data to be accessed.
    ///
    /// The `'alloc` lifetime is here to avoid adding lifetimes to the
    /// key type itself.
    type For<'alloc>;

    /// The type used to initialize C values.
    type Seed;

    /// The type of the field associated with the key in the C API.
    type CVal;

    /// The type of the field associated with the key in the Rust API.
    type Value<'src>;
}

/// A [`Key`] that can be used to get data from the source object.
pub trait Getter<'alloc>: Key
where
    Self::For<'alloc>: Source<'alloc>,
{
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;

    /// Convert a C value into the corresponding Rust value.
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
pub trait Setter<'alloc>: Key
where
    Self::For<'alloc>: Target<'alloc>,
{
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;

    /// Convert a Rust value into the corresponding C value.
    fn cval(seed: Self::Seed, v: Self::Value<'_>) -> Result<Self::CVal>;
}

pub trait OptionalSetter<'alloc>: Setter<'alloc>
where
    Self::For<'alloc>: Target<'alloc>,
{
}

/// A [`Setter`] that performs no transformation between C and Rust values.
///
/// A blanket implementation implements [`Setter`] for all [`AutoSetter`],
/// so an [`AutoSetter`] can be used whenever a [`Setter`] is required.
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
/// A [`Getter`] that performs no transformation between C and Rust values.
///
/// A blanket implementation implements [`Getter`] for all instances of
/// [`AutoGetter`], so you cannot implement [`Getter`] manually on top of this.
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
    // ---- Auto variant (no `= cval`) ----
    (@key [$($vlt:lifetime)?] [] $value:ty, $($rest:tt)*) => {
        $crate::value::keys! { @key_impl [$value] [$($vlt)?] $value, $($rest)* }
    };
    (@key [$($vlt:lifetime)?] [$cval:ty] $value:ty, $($rest:tt)*) => {
        $crate::value::keys! { @key_impl [$cval] [$($vlt)?] $value, $($rest)* }
    };

    (@value_def [] $value:ty) => {
        type Value<'src> = $value;
    };
    (@value_def [$vlt:lifetime] $value:ty) => {
        type Value<$vlt> = $value;
    };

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
    (@getter_impl $name:ident, $gmod:ident, $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))?) => {
        impl $crate::value::AutoGetter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$gmod::$gtag;
        }
    };
    (@setter_impl $name:ident, $smod:ident, $(#[$gm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))? |$sv:ident| $sbody:expr) => {
        impl $crate::value::Setter<'_> for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
            fn cval(_: Self::Seed, $sv: Self::Value<'_>) -> $crate::error::Result<Self::CVal> { $sbody }
        }
        $crate::value::keys! { @opt_setter_impl $name, [$($sreq)?] }
    };
    (@setter_impl $name:ident, $smod:ident, $(#[$gm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))?) => {
        impl $crate::value::AutoSetter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
        }
        $crate::value::keys! { @opt_setter_impl $name, [$($sreq)?] }
    };
    (@opt_setter_impl $name:ident, []) => {
        impl $crate::value::OptionalSetter<'_> for $name {}
    };
    (@opt_setter_impl $name:ident, [required]) => {};

    // default: setter takes Option<$value>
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

    // `(required)`: setter takes a plain $value
    (@setter_method $name:ident, $value:ty, $($vlt:lifetime)?, $sfn:ident, [$(#[$m:meta])*], [required]) => {
        $(#[$m])*
        pub fn $sfn<$($vlt)?>(&$($vlt)? mut self, v: $value) -> $crate::error::Result<&mut Self> {
            <Self as $crate::value::Target>::set::<$name>(self, (), v)?;
            Ok(self)
        }
    };

    // default: getter takes $value
    (@getter_method $name:ident, $value:ty, $($vlt:lifetime)?, $gfn:ident, [$(#[$m:meta])*], []) => {
        $(#[$m])*
        pub fn $gfn$(<$vlt>)?(&$($vlt)? self) -> $crate::error::Result<$value>
        {
            <Self as $crate::value::Source>::get::<$name>(self, ())
        }
    };

    // `(optional)`: getter takes Option<$value>
    (@getter_method $name:ident, $value:ty, $($vlt:lifetime)?, $gfn:ident, [$(#[$m:meta])*], [optional]) => {
        $(#[$m])*
        pub fn $gfn$(<$vlt>)?(&$($vlt)? self) -> $crate::error::Result<::core::option::Option<$value>> {
            <Self as $crate::value::Source>::get_optional::<$name>(self, ())
        }
    };

    // ---- methods, emitted inside the shared impl block ----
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

    // ---- entry point ----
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
