//! Trees (architecture v2 §4.5): one order tree per sibling list, keyed by its parent node, and the
//! nested view grammar `node := 0x04 ‖ item(id) ‖ slot ‖ tree(children)`, each node's leaf naming
//! its children list's view root. Records and ops are the list forms (`list`) with `parent` naming
//! the parent node. At the head a move that closes a cycle is reverted (the cycle law), a
//! retracting unplace flags its node with its tag and retracts its subtree lazily (FIX 1), and
//! every walk visits each node once. Wave 3 (`trees-keyed`) builds them here.
