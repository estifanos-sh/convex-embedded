//! The v2 engine (`arch/architecture-v2.md`): one persistent state per collaborative field, the
//! same on the deployment and the device. Each sequence container keeps an order tree (every
//! placement in the shared order, tombstones included, with each writer's few overrides), and
//! every container a view tree (its visible leaves and their content, hashed content-defined).
//! Records carry resolved identities, so a record's `B` is a version root and its writer's
//! in-flight records folded once each, and placement is one integrate (`FugueMax`) per insert.
//!
//! - `tag`, `run`, `summary`: an order entry, its tags, and what a node knows of its subtree.
//! - `store`: the page store's port, rows by position and version, and the id index.
//! - `order`, `view`: the two trees.
//! - `frame`: a writer's branch, the shared order with its overrides spliced in.
//! - `integrate`, `resolve`: placement by `FugueMax`, and positions on `B` to identities
//!   (framed ranges, FIX 4), expanded at the head into intervals.
//! - `ops`, `mint`: the record and canonical forms, and the one mint walk.
//! - `collect`: drop, purge with contraction, and expiry by pin.
//! - `text`, `marks`, `list`, `tree`, `keyed`: the kinds.
//!
//! `packages/embedded/src/sequence/v2` is the same engine in TypeScript.

pub mod order;
pub mod run;
pub mod store;
pub mod summary;
pub mod tag;
pub mod view;

pub use order::{Body, Child, Order, OrderPage, Spot};
pub use run::{Origins, Run};
pub use store::{Key, Layer, Memory, Nodes, Page, Position, Tree};
pub use summary::{Lazy, Summary};
pub use tag::{Tag, Under};
pub use view::{Hashes, Item, Leaf, Node, View, ViewPage};
