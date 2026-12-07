use std::mem::MaybeUninit;

use crate::error::{Error, Result};

pub(crate) mod sealed {
    pub trait Sealed {}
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
    type Source<'alloc>;

    /// The type used to initialize C values.
    type Seed;

    /// The type of the field associated with the key in the C API.
    type CVal;

    /// The type of the field associated with the key in the Rust API.
    type Value<'t>;
}

/// A [`Key`] that can be used to set data in the source object.
pub trait Setter: Key {
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;

    /// Convert a Rust value into the corresponding C value.
    fn cval<'t>(seed: Self::Seed, v: Self::Value<'t>) -> Result<Self::CVal>;
}
/// A [`Key`] that can be used to get data from the source object.
pub trait Getter: Key {
    /// The underlying enum tag corresponding to the key.
    ///
    /// A key can have different tags depending on getting or setting its value.
    const TAG: std::ffi::c_int;

    /// Convert a C value into the corresponding Rust value.
    fn from_cval<'t>(v: Self::CVal) -> Result<Self::Value<'t>>;

    /// Optionally initialize the C value with the given seed.
    ///
    /// Defaults to returning an uninitialized [`MaybeUninit`].
    fn init_cval(_: Self::Seed) -> MaybeUninit<Self::CVal> {
        MaybeUninit::uninit()
    }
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
impl<S: AutoSetter> Setter for S
where
    for<'t> S::Value<'t>: TryInto<S::CVal>,
    for<'t> <S::Value<'t> as TryInto<S::CVal>>::Error: Into<Error>,
{
    const TAG: std::ffi::c_int = S::TAG;
    fn cval<'t>(_: Self::Seed, v: Self::Value<'t>) -> Result<Self::CVal> {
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
impl<G: AutoGetter> Getter for G
where
    G::CVal: for<'t> TryInto<G::Value<'t>>,
    for<'t> <G::CVal as TryInto<G::Value<'t>>>::Error: Into<Error>,
{
    const TAG: std::ffi::c_int = G::TAG;
    fn from_cval<'t>(v: Self::CVal) -> Result<Self::Value<'t>> {
        v.try_into().map_err(|e| e.into())
    }
}

/// You might be asking yourself again, isn't one ginoromous macro enough?
/// Why on earth would you make yet another huge fuck off macro?
/// To that I would say, my wrist pain rewards doing more with fewer keystrokes.

macro_rules! keys {
    // ---- Auto variant (no `= cval`) ----
    (@key [] $value:ty, $($rest:tt)*) => {
        $crate::value::keys! { @key_impl [$value] $value, $($rest)* }
    };
    (@key [$cval:ty] $value:ty, $($rest:tt)*) => {
        $crate::value::keys! { @key_impl [$cval] $value, $($rest)* }
    };

    // ---- plain variant (`= cval` given) ----
    (@key_impl [$cval:ty] $value:ty, $lt:lifetime, $vlt:lifetime, $source:ty, $gmod:ident, $smod:ident, $name:ident, {
        $(get { $($gmap:tt)* })?
        $(set { $($smap:tt)* })?
    }) => {
        impl $crate::value::Key for $name {
            type Source<$lt> = $source;
            type Seed = ();
            type CVal = $cval;
            type Value<$vlt> = $value;
        }
        $($crate::value::keys! { @getter_impl $name, $gmod, $($gmap)? })?
        $($crate::value::keys! { @setter_impl $name, $smod, $($smap)? })?
    };

    (@getter_impl $name:ident, $gmod:ident, $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))? |$gv:ident| $gbody:expr) => {
        impl $crate::value::Getter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$gmod::$gtag;
            fn from_cval<'t>($gv: Self::CVal) -> $crate::error::Result<Self::Value<'t>> { $gbody }
        }
    };
    (@getter_impl $name:ident, $gmod:ident, $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))?) => {
        impl $crate::value::AutoGetter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$gmod::$gtag;
        }
    };
    (@setter_impl $name:ident, $smod:ident, $(#[$gm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))? |$sv:ident| $sbody:expr) => {
        impl $crate::value::Setter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
            fn cval(_: Self::Seed, $sv: Self::Value<'_>) -> $crate::error::Result<Self::CVal> { $sbody }
        }
    };
    (@setter_impl $name:ident, $smod:ident, $(#[$gm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))?) => {
        impl $crate::value::AutoSetter for $name {
            const TAG: ::core::ffi::c_int = $crate::ffi::$smod::$stag;
        }
    };

    // default: setter takes Option<$value>
    (@setter_method $name:ident, $value:ty, $sfn:ident, [$(#[$m:meta])*], []) => {
        $(#[$m])*
        pub fn $sfn<'t, V>(&'t mut self, v: V) -> $crate::error::Result<&'t mut Self>
        where
            V: ::core::convert::Into<::core::option::Option<$value>>
        {
            self.set_optional2::<$name>(v.into())
        }
    };

    // `(required)`: setter takes a plain $value
    (@setter_method $name:ident, $value:ty, $sfn:ident, [$(#[$m:meta])*], [required]) => {
        $(#[$m])*
        pub fn $sfn(&mut self, v: $value) -> $crate::error::Result<&mut Self> {
            self.set2::<$name>(v)
        }
    };

    // default: getter takes $value
    (@getter_method $name:ident, $value:ty, $gfn:ident, [$(#[$m:meta])*], []) => {
        $(#[$m])*
        pub fn $gfn<'t>(&'t self) -> $crate::error::Result<$value>
        {
            self.get2::<$name>()
        }
    };

    // `(optional)`: getter takes Option<$value>
    (@getter_method $name:ident, $value:ty, $gfn:ident, [$(#[$m:meta])*], [optional]) => {
        $(#[$m])*
        pub fn $gfn(&self) -> $crate::error::Result<::core::option::Option<$value>> {
            self.get_optional2::<$name>()
        }
    };

    // ---- methods, emitted inside the shared impl block ----
    (@methods $name:ident, $value:ty, {
        $(get { $(#[$gm:meta])* $gtag:ident as $gfn:ident $(($greq:ident))? $(|$gv:ident| $gbody:expr)? })?
        $(set { $(#[$sm:meta])* $stag:ident as $sfn:ident $(($sreq:ident))? $(|$sv:ident| $sbody:expr)? })?
    }) => {
        $(
            $crate::value::keys!(@getter_method $name, $value, $gfn, [$(#[$gm])*], [$($greq)?]);
        )?
        $(
            $crate::value::keys!(@setter_method $name, $value, $sfn, [$(#[$sm])*], [$($sreq)?]);
        )?
    };

    // ---- entry point ----
    (
        $(#[$impl_meta:meta])*
        impl<$lt:lifetime, $vlt:lifetime> $source:ty {
            tags get = $gmod:ident, set = $smod:ident;
            $(
                $name:ident : $value:ty $(= $cval:ty)? { $($body:tt)* }
            )*
        }
    ) => {
        $(
            #[doc = concat!("Key type for [`", stringify!($source), "`].")]
            #[derive(Debug, Clone, Copy)]
            pub struct $name;
            impl $crate::value::sealed::Sealed for $name {}
            $crate::value::keys!(@key [$($cval)?] $value, $lt, $vlt, $source, $gmod, $smod, $name, { $($body)* });
        )*
        $(#[$impl_meta])*
        impl<$lt> $source {
            $( $crate::value::keys!(@methods $name, $value, { $($body)* }); )*
        }
    };
}
pub(crate) use keys;
