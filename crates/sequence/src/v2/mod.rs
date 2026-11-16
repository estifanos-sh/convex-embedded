//! The v2 engine: one persistent state per collaborative field, the
//! same on the deployment and the device. Each sequence container keeps an order tree (every
//! placement in the shared order, tombstones included, with each writer's few overrides), and
//! every container a view tree (its visible leaves and their content, hashed content-defined).
//! Records carry resolved identities, so a record's `B` is a version root and its writer's
//! in-flight records folded once each, and placement is one integrate per insert.
//!
//! - `tag`, `run`, `summary`: an order entry, its tags, and what a node knows of its subtree.
//! - `store`: the page store's port, the persistence boundary: rows by position and version.
//! - `inline`: a small container's pages, held in its directory entry.
//! - `pack`: a stored order page's runs, spelled against each other.
//! - `order`, `view`: the two trees.
//! - `frame`: a writer's branch, the shared order with its overrides spliced in.
//! - `integrate`, `resolve`: placement from the left origin, and positions on `B` to identities
//!   (framed ranges), expanded at the head into intervals.
//! - `ops`, `mint`: the record and canonical forms, and the one mint walk.
//! - `collect`: drop, purge with contraction, and expiry by pin.
//! - `text`, `marks`, `list`, `tree`, `keyed`: the kinds.
//!
//! `packages/embedded/src/sequence/v2` is the same engine in TypeScript.

pub mod aliases;
pub mod codec;
pub mod collect;
pub mod field;
pub mod frame;
pub mod held;
pub mod inline;
pub mod integrate;
pub mod keyed;
pub mod lane;
pub mod list;
pub mod marks;
pub mod mint;
pub mod ops;
pub mod order;
pub mod pack;
pub mod resolve;
pub mod rope;
pub mod run;
pub mod shapes;
pub mod store;
mod stretches;
pub mod summary;
pub mod tag;
pub mod text;
pub mod view;

pub use aliases::Aliases;
#[cfg(feature = "bench")]
pub use field::RESIDENT;
pub use field::{Container, Field};
pub use frame::{Frame, Override, Segment};
pub use held::{Held, Track};
#[cfg(feature = "bench")]
pub use integrate::known;
pub use integrate::{FOLD, Integrate, Placement, absent};
pub use keyed::{KeyedEdit, Map, Set};
#[cfg(feature = "bench")]
pub use list::CLIMBED;
pub use list::{Climb, Content, List, ListEdit, ListOp, Settle, Sibling};
pub use marks::{MarkEdit, MarkOp, Rendered};
pub use mint::Mint;
pub use ops::{Edit, EditForm, Op, OpForm};
pub use order::{Body, Child, Order, OrderPage, Spot};
pub use resolve::{Interval, Range, Resolve};
pub use run::{Branch, Extra, Run};
#[cfg(feature = "bench")]
pub use store::Memory;
pub use store::{Key, Nodes, Page, Position, Tree};
pub use summary::{Lazy, Summary};
pub use tag::{Tag, Under};
pub use text::{Mark, Placed, Placing, Roots, Text, TextEdit, TextOp};
pub use view::{Hashes, Item, Leaf, Node, View, ViewPage};
