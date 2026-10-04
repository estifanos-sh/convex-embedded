//! The hashing every map of keys a field's history names uses.
//!
//! Those keys come from other replicas' groups, so the hasher is keyed at random per process: a
//! fixed hasher would let crafted keys collide and turn every lookup quadratic. A counted gate,
//! whose allocations follow the shape a map's hashes give it, fixes the key through the testkit,
//! so what it counts is the same on every run.

use std::collections::hash_map::{DefaultHasher, RandomState};
use std::hash::BuildHasher;

/// Builds each map's hasher: `SipHash` under a random key, or under the fixed key while a counted
/// gate holds one.
#[derive(Clone, Debug)]
pub struct Keyed(Option<RandomState>);

impl Default for Keyed {
    fn default() -> Self {
        Self((!fixed()).then(RandomState::new))
    }
}

impl BuildHasher for Keyed {
    type Hasher = DefaultHasher;

    fn build_hasher(&self) -> DefaultHasher {
        self.0
            .as_ref()
            .map_or_else(DefaultHasher::new, RandomState::build_hasher)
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

/// Whether every map built from now on hashes under the fixed key, process-wide, because a
/// native store authors on its own lane thread.
#[cfg(feature = "testkit")]
static FIXED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "testkit")]
fn fixed() -> bool {
    FIXED.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(feature = "testkit"))]
const fn fixed() -> bool {
    false
}

/// Hashes every map built from now on under the fixed key, or under a random one again.
#[cfg(feature = "testkit")]
pub fn fix(fixed: bool) {
    FIXED.store(fixed, std::sync::atomic::Ordering::Relaxed);
}
