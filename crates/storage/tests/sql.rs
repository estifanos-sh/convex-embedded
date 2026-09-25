//! SQLite's query plans for the store's statements; the engine keeps no SQL plans.
#![cfg(not(feature = "lsm"))]

#[path = "sql/plans.rs"]
mod plans;
