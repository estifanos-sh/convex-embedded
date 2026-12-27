use super::EmbeddedStore;
use crate::store::book;
use crate::store::clock;
use crate::store::deployment;
use crate::store::documents::view as doc;
use crate::store::download;
use crate::store::fence;
use crate::store::fields::view as fields;
use crate::store::file::view as file;
use crate::store::gate;
use crate::store::held::view as held;
use crate::store::id::view as id;
use crate::store::identity;
use crate::store::keyrings;
use crate::store::maintenance;
use crate::store::migration::view as migration;
use crate::store::mutation::view as mutation;
use crate::store::outbox;
use crate::store::pages;
use crate::store::remote::view as remote;
use crate::store::replica::view as replica;
use crate::store::room::view as rooms;
use crate::store::run::view as run;
use crate::store::schedule::view as schedule;
use crate::store::stage;
use crate::store::upload::view as upload;
use crate::store::wal;
use crate::store::writes::view as writes;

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

// docs/engineering/shape.yaml, Composition
macro_rules! receivers {
    (held { $($held:ident: $hmodule:ident::$hview:ident),* $(,)? }
     stepped { $($name:ident: $module:ident::$view:ident),* $(,)? }) => {
        // docs/spec/storage/lifecycle.yaml, Stepped
        impl EmbeddedStore {
            $(
                #[must_use]
                pub fn $held(&self) -> $hmodule::$hview<'_> {
                    $hmodule::$hview { store: self }
                }
            )*
            $(
                #[must_use]
                #[cfg(feature = "counters")]
                pub fn $name(&self) -> $module::$view<'_> {
                    $module::$view { store: self }
                }
            )*
        }

        impl super::Step<'_> {
            $(
                #[must_use]
                pub fn $held(&self) -> $hmodule::$hview<'_> {
                    $hmodule::$hview { store: self.store }
                }
            )*
            $(
                #[must_use]
                pub fn $name(&self) -> $module::$view<'_> {
                    $module::$view { store: self.store }
                }
            )*
        }
    };
}

receivers! {
    held {
        standing: identity::Standing,
        rooms: rooms::Rooms,
        clock: clock::Clock,
        gate: gate::Gate,
        session: remote::Session,
        id: id::Id,
        pages: pages::Pages,
    }
    stepped {
        identity: identity::Identity,
        book: book::Book,
        keyrings: keyrings::Keyrings,
        remote: remote::Remote,
        schedule: schedule::Schedule,
        upload: upload::Upload,
        doc: doc::Doc,
        file: file::File,
        download: download::Download,
        stage: stage::Stage,
        mutation: mutation::Mutation,
        writes: writes::Writes,
        migration: migration::Migration,
        deployment: deployment::Deployment,
        fence: fence::Fence,
        fields: fields::Fields,
        held: held::Held,
        run: run::Run,
        wal: wal::Wal,
        maintenance: maintenance::Maintenance,
        replica: replica::Replicas,
        outbox: outbox::Outbox,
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

macro_rules! subviews {
    ($parent:ident { $($(#[$attr:meta])* $name:ident: $view:ident),* $(,)? }) => {
        impl<'a> $parent<'a> {
            $(
                $(#[$attr])*
                #[must_use]
                pub fn $name(&self) -> $view<'a> {
                    $view { store: self.store }
                }
            )*
        }
    };
}

pub(super) use {scoped, subviews};
