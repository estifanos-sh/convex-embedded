//! A mark as the old fold and the write law render it.

use value::Value;

/// A mark as it renders: its scalars `from..to`, its key and its value.
pub type Rendered = (u64, u64, String, Value);
