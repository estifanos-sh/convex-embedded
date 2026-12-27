use std::marker::PhantomData;

use super::EmbeddedStore;
use crate::store::documents::view as documents;
use crate::store::file::view as files;
use crate::store::held::view as held;
use crate::store::id::view as ids;
use crate::store::keyrings;
use crate::store::maintenance;
use crate::store::migration::view as migration;
use crate::store::mutation::view as mutation;
use crate::store::outbox;
use crate::store::pages;
use crate::store::remote::view as remote;
use crate::store::run::view as run;
use crate::store::schedule::view as schedules;
use crate::store::writes::view as writes;
use crate::store::writes::view::Writes;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldAt<'a> {
    pub(crate) table: &'a str,
    pub(crate) row_id: &'a str,
    pub(crate) field: &'a str,
}

impl<'a> FieldAt<'a> {
    #[must_use]
    pub const fn new(table: &'a str, row_id: &'a str, field: &'a str) -> Self {
        Self {
            table,
            row_id,
            field,
        }
    }
}

/// docs/spec/storage/lifecycle.yaml, Stepped
pub struct Stepped;

/// docs/spec/storage/lifecycle.yaml, Stepped
pub struct Unstepped;

#[cfg(feature = "counters")]
type Outer = Stepped;
#[cfg(not(feature = "counters"))]
type Outer = Unstepped;

// docs/engineering/shape.yaml, Composition
macro_rules! receivers {
    (open { $($open:ident: $omodule:ident::$oview:ident),* $(,)? }
     stepped { $($name:ident: $module:ident::$view:ident),* $(,)? }
     mixed { $($mixed:ident: $mview:ident),* $(,)? }) => {
        // docs/spec/storage/lifecycle.yaml, Stepped
        impl EmbeddedStore {
            $(
                #[must_use]
                pub fn $open(&self) -> $omodule::$oview<'_> {
                    $omodule::$oview { store: self }
                }
            )*
            $(
                #[must_use]
                #[cfg(feature = "counters")]
                pub fn $name(&self) -> $module::$view<'_> {
                    $module::$view { store: self }
                }
            )*
            $(
                #[must_use]
                pub fn $mixed(&self) -> $mview<'_, Outer> {
                    $mview { store: self, at: PhantomData }
                }
            )*
        }

        impl super::Step<'_> {
            $(
                #[must_use]
                pub fn $open(&self) -> $omodule::$oview<'_> {
                    $omodule::$oview { store: self.store }
                }
            )*
            $(
                #[must_use]
                pub fn $name(&self) -> $module::$view<'_> {
                    $module::$view { store: self.store }
                }
            )*
            $(
                #[must_use]
                pub fn $mixed(&self) -> $mview<'_, Stepped> {
                    $mview { store: self.store, at: PhantomData }
                }
            )*
        }
    };
}

receivers! {
    open {
        pages: pages::Pages,
        names: ids::Names,
        ids: ids::Ids,
    }
    stepped {
        documents: documents::Documents,
        writes: writes::Writes,
        files: files::Files,
        schedules: schedules::Schedules,
        held: held::Held,
        keyrings: keyrings::Keyrings,
        migration: migration::Migration,
    }
    mixed {
        identity: Identity,
        rooms: Rooms,
        lifecycle: Lifecycle,
    }
}

macro_rules! scoped {
    ($($(#[$attr:meta])* $view:ident),* $(,)?) => {
        $(
            $(#[$attr])*
            pub struct $view<'a> {
                pub(crate) store: &'a $crate::store::EmbeddedStore,
            }
        )*
    };
}

// docs/spec/storage/lifecycle.yaml, Stepped
macro_rules! mixed {
    ($($view:ident),* $(,)?) => {
        $(
            pub struct $view<'a, At> {
                pub(crate) store: &'a $crate::store::EmbeddedStore,
                pub(crate) at: std::marker::PhantomData<At>,
            }
        )*
    };
}

macro_rules! subviews {
    ($parent:ident { $($(#[$attr:meta])* $name:ident: $($view:ident)::+),* $(,)? }) => {
        impl<'a> $parent<'a> {
            $(
                $(#[$attr])*
                #[must_use]
                pub fn $name(&self) -> $($view)::+<'a> {
                    $($view)::+ { store: self.store }
                }
            )*
        }
    };
}

pub(super) use {scoped, subviews};

subviews!(Writes {
    run: run::Run,
    receipt: mutation::Receipt,
    remote: remote::Remote,
});

mixed! { Identity, Rooms, Lifecycle }

impl<'a> Lifecycle<'a, Stepped> {
    #[must_use]
    pub const fn maintenance(&self) -> maintenance::Maintenance<'a> {
        maintenance::Maintenance { store: self.store }
    }

    #[must_use]
    pub const fn outbox(&self) -> outbox::Outbox<'a> {
        outbox::Outbox { store: self.store }
    }
}
