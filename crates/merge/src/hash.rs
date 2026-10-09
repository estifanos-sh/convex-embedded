//! The hashing every map of keys a field's history names uses.
//!
//! Those keys come from other replicas' groups, so the hasher is keyed at random per process: a
//! fixed hasher would let crafted keys collide and turn every lookup quadratic.

use std::collections::hash_map::{DefaultHasher, RandomState};
use std::hash::BuildHasher;

/// Builds each map's hasher: `SipHash` under a random key.
#[derive(Clone, Debug, Default)]
pub struct Keyed(RandomState);

impl BuildHasher for Keyed {
    type Hasher = DefaultHasher;

    fn build_hasher(&self) -> DefaultHasher {
        self.0.build_hasher()
    }
}

/// A map hashed by [`Keyed`].
pub type HashMap<K, V> = std::collections::HashMap<K, V, Keyed>;
/// A set hashed by [`Keyed`].
pub type HashSet<A> = std::collections::HashSet<A, Keyed>;
/// A persistent map hashed by [`Keyed`].
pub type PersistentMap<K, V> =
    imbl::GenericHashMap<K, V, Keyed, imbl::shared_ptr::DefaultSharedPtr>;
/// A persistent set hashed by [`Keyed`].
pub type PersistentSet<A> = imbl::GenericHashSet<A, Keyed, imbl::shared_ptr::DefaultSharedPtr>;
