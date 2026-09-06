// The model is production now, so each integration binary re-exports it from the library rather
// than compiling its own copy. Keeping the module path lets the existing `#[path]` wiring stand.
#[allow(unused_imports)]
pub(crate) use convex_crdt::protocol::*;
