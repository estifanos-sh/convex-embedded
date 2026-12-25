pub mod bits;
pub mod codec;
pub mod directory;
pub mod dropped;
pub mod fold;
pub mod items;
pub mod key;
pub mod keyed;
pub mod list;
pub mod map;
pub mod marks;
pub mod mint;
pub mod op;
pub mod pages;
pub mod rank;
pub mod router;
pub mod text;
pub mod tree;
pub mod values;
pub mod writers;

/// docs/spec/sync/peers.yaml, Bounded
pub type Seeded = std::hash::RandomState;

pub type Chosen<K, V> = std::collections::HashMap<K, V, Seeded>;

pub type ChosenSet<K> = std::collections::HashSet<K, Seeded>;
