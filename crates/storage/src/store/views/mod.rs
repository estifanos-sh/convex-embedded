use super::EmbeddedStore;

pub(crate) mod book;
pub(crate) mod clock;
pub(crate) mod deployment;
pub(crate) mod doc;
pub(crate) mod download;
pub(crate) mod fence;
pub(crate) mod fields;
pub(crate) mod file;
pub(crate) mod gate;
pub(crate) mod held;
pub(crate) mod id;
pub(crate) mod identity;
pub(crate) mod keyrings;
pub(crate) mod maintenance;
pub(crate) mod migration;
pub(crate) mod mutation;
pub(crate) mod outbox;
pub(crate) mod remote;
pub(crate) mod replica;
pub(crate) mod result;
pub(crate) mod rooms;
pub(crate) mod run;
pub(crate) mod schedule;
pub(crate) mod stage;
pub(crate) mod upload;
pub(crate) mod wal;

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
                pub fn $name(&self) -> $module::$view<'_> {
                    $module::$view { store: self }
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
        barrier: remote::Barrier,
    }
    stepped {
        identity: identity::Identity,
        book: book::Book,
        keyrings: keyrings::Keyrings,
        remote: remote::Remote,
        schedule: schedule::Schedule,
        upload: upload::Upload,
        doc: doc::Doc,
        id: id::Id,
        file: file::File,
        download: download::Download,
        stage: stage::Stage,
        mutation: mutation::Mutation,
        result: result::Results,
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
