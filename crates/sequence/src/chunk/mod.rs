//! The chunk core of the writers design (hybrid H with K2 keys, K4 re-keys and the chunk codec;
//! arch/writers build2.md, build3.md): a collaborative container is a router of chunks, each an
//! incarnation's live chars in key order with their marks, kept by a fold that applies records'
//! ops in commit order and re-keys a chunk past its bound. Text, set, count, and plain-value lists
//! and trees run on it: the device through `storage::held`, the deployment through
//! `component/chunked`.
//!
//! - `key`: keys, runs, authors and their order.
//! - `router`: a container's incarnations in order.
//! - `mint`: K2's mint.
//! - `map`: K4's re-key maps and the translation of a stale key.
//! - `text`: a text's segments.
//! - `marks`, `codec`: a chunk's mark section and its bytes.
//! - `values`: a rich text's mark values, held once a field, which marks name by id.
//! - `keyed`: a map's keys, a set's members, a count and a cell: their entries, fold and diff.
//! - `items`: a list's items, their ids and the id index.
//! - `list`: a list's value, its diff and its ids minted again at a reset.
//! - `tree`: a tree's value and its diff; `fold/nodes` its fold.
//! - `op`: a record's ops and the answer that carries them.
//! - `fold`: the kind-generic fold, view and diff.
//! - `pages`: a chunk's sequences held as pages.
//! - `bits`: a set of places, one bit a place, a diff's marks.
//! - `rank`: a framed write's rank, a keyed entry's floor.
//! - `writers`: the field's writer dictionary, which keys name by index.
//!
//! `packages/embedded/src/sequence/chunk` is the same core in TypeScript.

pub mod bits;
pub mod codec;
pub mod directory;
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

/// The hasher of every map and set keyed by what a chunk names: item ids, value ids and writers,
/// which a writer chooses, keyed by what each process draws, so no writer can choose keys that
/// collide (docs/spec/sync/peers.yaml, Bounded).
pub type Seeded = std::hash::RandomState;

pub type Chosen<K, V> = std::collections::HashMap<K, V, Seeded>;

pub type ChosenSet<K> = std::collections::HashSet<K, Seeded>;
