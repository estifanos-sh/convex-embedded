//! The Loro oplog codec used by Convex's on-demand WebAssembly compactor.

#![deny(clippy::undocumented_unsafe_blocks)]
// Preserve upstream style; correctness, performance, and unsafe-code lints remain enabled.
#![allow(clippy::pedantic)]
#![allow(dead_code, unexpected_cfgs, unreachable_pub, unused_imports)]

mod allocation;
mod arena;
mod change;
mod compactor;
#[path = "compact_configure.rs"]
mod configure;
#[path = "compact_container.rs"]
mod container;
mod dag;
#[path = "codec.rs"]
mod encoding;
mod delta {
    use std::fmt::Debug;

    pub(crate) trait DeltaValue: Debug + Sized {
        fn value_extend(&mut self, other: Self) -> Result<(), Self>;
        fn take(&mut self, length: usize) -> Self;
        fn length(&self) -> usize;
    }
}
mod diff_calc {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum DiffMode {
        Checkout,
        Import,
        ImportGreaterUpdates,
        Linear,
    }
}
mod error;
mod estimated_size;
mod id;
mod kv_store;
mod macros;
mod op;
#[path = "compact_oplog.rs"]
mod oplog;
mod parent;
mod span;
mod state {
    use enum_as_inner::EnumAsInner;
    use loro_common::{TreeID, DELETED_TREE_ROOT};
    use serde::Serialize;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumAsInner, Serialize)]
    pub(crate) enum TreeParentId {
        Node(TreeID),
        Root,
        Deleted,
        Unexist,
    }

    impl From<Option<TreeID>> for TreeParentId {
        fn from(id: Option<TreeID>) -> Self {
            match id {
                Some(id) if TreeID::is_deleted_root(&id) => Self::Deleted,
                Some(id) => Self::Node(id),
                None => Self::Root,
            }
        }
    }

    impl From<TreeID> for TreeParentId {
        fn from(id: TreeID) -> Self {
            Self::from(Some(id))
        }
    }

    impl TreeParentId {
        pub(crate) fn tree_id(self) -> Option<TreeID> {
            match self {
                Self::Node(id) => Some(id),
                Self::Root => None,
                Self::Deleted => Some(DELETED_TREE_ROOT),
                Self::Unexist => unreachable!(),
            }
        }
    }
}
mod sync;
mod version;

/// Canonical field layout shared by local storage and the hosted Wasm reader/verifier.
pub mod layout {
    /// Root map holding one embedded CRDT field.
    pub const ROOT: &str = "row";
    /// The scalar container slot for text, count, and set fields.
    pub const FIELD_VALUE: &str = "v";
    /// Reserved peer for deterministic `ctx.db.insert` initialization effects.
    pub const SEED_PEER: u64 = u64::MAX - 1;
    /// Marker that distinguishes an embedded set map from an ordinary structural map.
    pub const SET_MARKER: &str = "$embedded_set";
    /// Marker that preserves arbitrary JSON arrays and objects in a Loro register.
    pub const JSON_LEAF: &str = "$embedded_json";
}

/// The hosted verifier's deliberately narrow state/apply surface.
#[cfg(feature = "state")]
pub mod hosted_state {
    pub use loro_internal::handler::{Handler, HandlerTrait, ValueOrHandler};
    pub use loro_internal::loro::ExportMode;
    pub use loro_internal::LoroValue;

    #[derive(Debug)]
    pub struct LoroDoc(loro_internal::LoroDoc);

    #[derive(Clone, Debug)]
    pub struct LoroText(loro_internal::TextHandler);

    impl LoroText {
        pub fn insert(&self, index: usize, text: &str) -> Result<(), loro_common::LoroError> {
            self.0.insert_unicode(index, text)
        }
    }

    impl std::fmt::Display for LoroText {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str(&self.0.to_string())
        }
    }

    impl Default for LoroDoc {
        fn default() -> Self {
            Self::new()
        }
    }

    impl LoroDoc {
        #[must_use]
        pub fn new() -> Self {
            Self(loro_internal::LoroDoc::new_auto_commit())
        }

        pub fn set_peer_id(&self, peer_id: u64) -> Result<(), loro_common::LoroError> {
            self.0.set_peer_id(peer_id)
        }

        pub fn import(&self, bytes: &[u8]) -> Result<(), loro_common::LoroError> {
            self.0.import(bytes).map(|_| ())
        }

        /// Import one span and report whether every operation it carries became reachable. A
        /// `false` return means the span depends on history this document does not hold, so its
        /// operations are parked and no reader will ever observe them.
        pub fn import_applied(&self, bytes: &[u8]) -> Result<bool, loro_common::LoroError> {
            self.0.import(bytes).map(|status| status.pending.is_none())
        }

        /// Decode one causal span against this document's history and return the author peers of
        /// the operations it contributes.
        ///
        /// A span read in isolation resolves only when every operation it names travels with it,
        /// which is true of an editing session's first update and of nothing after it. The span is
        /// resolved on a fork so the caller can still decide whether to admit it, and an
        /// unresolvable span is an error rather than an empty answer.
        pub fn contributed_peers(
            &self,
            bytes: &[u8],
        ) -> Result<std::collections::BTreeSet<u64>, loro_common::LoroError> {
            let probe = self.fork();
            let before = probe.oplog_vv();
            if !probe.import_applied(bytes)? {
                return Err(loro_common::LoroError::DecodeError(
                    "Loro update depends on unavailable history".into(),
                ));
            }
            Ok(probe
                .oplog_vv()
                .sub_iter(&before)
                .map(|span| span.peer)
                .collect())
        }

        #[must_use]
        pub fn fork(&self) -> Self {
            Self(self.0.fork())
        }

        pub fn commit(&self) {
            self.0.commit_then_renew();
        }

        #[must_use]
        pub fn oplog_vv(&self) -> loro_internal::VersionVector {
            self.0.oplog_vv()
        }

        pub fn export(
            &self,
            mode: ExportMode<'_>,
        ) -> Result<Vec<u8>, loro_common::LoroEncodeError> {
            self.0.export(mode)
        }

        #[must_use]
        pub fn get_map(&self, id: &str) -> loro_internal::MapHandler {
            self.0.get_map(id)
        }

        #[must_use]
        pub fn get_text(&self, id: &str) -> LoroText {
            LoroText(self.0.get_text(id))
        }

        #[must_use]
        pub fn get_list(&self, id: &str) -> loro_internal::ListHandler {
            self.0.get_list(id)
        }

        #[must_use]
        pub fn get_movable_list(&self, id: &str) -> loro_internal::MovableListHandler {
            self.0.get_movable_list(id)
        }

        #[must_use]
        pub fn get_counter(&self, id: &str) -> loro_internal::handler::counter::CounterHandler {
            self.0.get_counter(id)
        }

        #[must_use]
        pub fn get_tree(&self, id: &str) -> loro_internal::TreeHandler {
            self.0.get_tree(id)
        }

        #[must_use]
        pub fn get_deep_value(&self) -> LoroValue {
            self.0.get_deep_value()
        }
    }
}

pub use compactor::{Compactor, CompactorError};

pub(crate) use container::ContainerType;
pub(crate) use fractional_index::FractionalIndex;
pub(crate) use loro_common::{
    Counter, CounterSpan, IdLp, IdSpan, IdSpanVector, Lamport, LoroEncodeError, LoroError,
    LoroResult, LoroTreeError, PeerID, TreeID, ID,
};
pub(crate) use loro_common::{InternalString, LoroValue};
pub(crate) use loro_common::{LoroBinaryValue, LoroListValue, LoroMapValue, LoroStringValue};
pub(crate) use oplog::OpLog;
pub(crate) use rustc_hash::FxHashMap;
pub(crate) use version::VersionVector;

pub(crate) const LORO_VERSION: &str = include_str!("../VERSION");
