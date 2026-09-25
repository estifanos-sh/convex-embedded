//! The store's statements over the log-structured engine (`lsm`), so the store runs the same code
//! over either backend. Every table is a keyspace ([`shape`]) of tuple-encoded keys ([`tuple`]),
//! described by the store's own DDL ([`ddl`]). A statement runs as what its SQL says when it is
//! in the subset [`sql`] reads, and as a plan written for it ([`plan`]) otherwise; either works
//! through one transaction's keyspaces ([`exec`]).

pub(crate) mod ddl;
pub(crate) mod exec;
pub(crate) mod parser;
pub(crate) mod path;
pub(crate) mod plan;
pub(crate) mod reader;
pub(crate) mod shape;
pub(crate) mod sql;
pub(crate) mod tuple;
