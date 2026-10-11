/// The stack of every thread the browser module runs Rust on: the owner worker's, which
/// `crates/node/build.rs` links (`-zstack-size`), the remote actor's, and the executor's, which
/// polls a call's answer and encodes it.
///
/// Sized off the linked module's call graph and each function's shadow-stack frame. The deepest
/// direct chain is a settlement write under `store_call`, about 95 KiB; a `dyn` call adds at most
/// the deepest chain behind any function of its signature, about 71 KiB. The deepest recursions
/// are a value's nesting, at most `value::Limits::VALUE_NESTING` (64) levels of about 4.5 KiB each: the sync
/// JSON's `storage::json::nested` and an author plan's `MergeFieldDraft::value`. Every other
/// recursion stops at a field's 16 levels, a 32-bit hash, or a balanced tree's height. Three
/// nested `dyn` calls and one such recursion stay under 600 KiB, so this is Rust's own default
/// for wasm (1 MiB).
pub const STACK_BYTES: usize = 1 << 20;
