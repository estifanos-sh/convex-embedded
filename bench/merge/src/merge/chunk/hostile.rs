//! The hostile span: one row naming 1,000,000 offsets of a run over a chunk of 10 chars in 10
//! segments, as a delete and as a mark. A span's length is bounded only by its message, so the
//! fold's cost must be the segments it holds in the span's range (principles.Cost), never the
//! length.
