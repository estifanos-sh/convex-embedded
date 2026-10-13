/**
 * Every bound the device and the deployment both enforce: the one declaration of them. `tool
 * contract` evaluates this module, folds it into the wire and storage contract IDs, and generates
 * `LIMITS` (`src/lib/limits.ts`) and `value::Limits` (`crates/value/src/limits.rs`) from it, so
 * neither language holds a copy of its own.
 */
export const LIMITS_DECLARATION = {
  /**
   * What one Convex document may hold (convex-backend `common/src/document.rs` `MAX_USER_SIZE`
   * and `MAX_DOCUMENT_NESTING`, `value/src/lib.rs` `MAX_NESTING`, `MAX_OBJECT_FIELDS`,
   * `MAX_ARRAY_LEN`, convex-js `validateObjectField`, `identifier.rs` `MAX_IDENTIFIER_LEN`), and
   * the lengths a hosted id takes (`lib/table.ts`). A merge field's projection fits the same
   * document bounds alone (AGENTS.md, "Bounds").
   */
  documentBytes: 1_048_576,
  documentNesting: 16,
  valueNesting: 64,
  objectFields: 1024,
  arrayItems: 8192,
  fieldNameLength: 1024,
  identifierLength: 64,
  shortestId: 31,
  longestId: 37,
  /**
   * Convex's limits on one transaction (convex-backend `common/src/knobs.rs`
   * `TRANSACTION_MAX_READ_SIZE_ROWS`, `_READ_SIZE_BYTES`, `_READ_SET_INTERVALS`,
   * `_NUM_USER_WRITES`, `_USER_WRITE_SIZE_BYTES`, `_NUM_SCHEDULED`,
   * `_SCHEDULED_TOTAL_ARGUMENT_SIZE_BYTES`; https://docs.convex.dev/production/state/limits).
   */
  documentsRead: 32_000,
  bytesRead: 16_777_216,
  indexRanges: 4096,
  documentsWritten: 16_000,
  bytesWritten: 16_777_216,
  functionsScheduled: 1000,
  scheduledArgumentBytes: 16_777_216,
  /**
   * The arguments one function call takes, as Convex measures them (convex-backend
   * `common/src/knobs.rs` `FUNCTION_MAX_ARGS_SIZE`, checked on the arguments array's size in
   * `udf/src/helpers.rs`): what bounds a device's batch push.
   */
  functionArgumentBytes: 16_777_216,
  /** The rows a search ranks and the filters it takes (convex-backend `MAX_CANDIDATE_REVISIONS`). */
  searchResults: 1024,
  searchFilters: 8,
  /**
   * The merge protocol's bounds: commands a group holds; scalars one insertion, retraction or mark
   * addresses (each by a 16-bit offset); the hunks a text window's diff splits into before it is
   * one hunk; actors a witness names past its base (admitting one reads a group row per change,
   * inside a transaction's index ranges); witnesses one replay carries; and how deep a field's
   * value nests, counted from one since the field sits one level inside its row, a render past it
   * inert.
   */
  groupCommands: 256,
  insertionScalars: 65_536,
  diffHunks: 64,
  witnessChanges: 1024,
  mergeWitnesses: 8192,
  fieldDepth: 16,
  /**
   * The sequenced protocol's bound on one record: the edits it carries across its fields (spec
   * §2.4, `K`). It replaces `groupCommands` when the sequenced protocol cuts over.
   */
  recordCommands: 256,
  /**
   * The sequencer's declared bounds (protocol §3.4, §4.2), which no transaction metric decides:
   * Convex's one-second execution limit and an action's life are not in `getTransactionMetrics`.
   * `sequencerBatch`: records one batch mutation places at most; on a cloud deployment a batch of
   * 16 ran about 160 ms, half of it fixed, and at 32 ten typists hold with batches at most
   * 290–551 ms (findings 37, 38). `sequencerListing`: queue documents one listing query reads, so
   * a backlog never runs a listing past its time (finding 55: no listing came near it).
   * `sequencerRelay`: batches one driver action starts before it hands over to a fresh one, well
   * inside an action's life at ~150 ms a batch. `snapshotPages` and `snapshotBytes`: what one
   * snapshot answer page carries, so a device stages a bounded page whatever the field's size
   * (finding 31: 6.0 MB peak heap installing a million characters, against 146 MB unbounded).
   * `copyRebase`: span bytes the text copy holds before it writes a new base, however short the
   * text, so a short text is not rewritten whole every few batches. `copySpan`: level L−1 spans
   * one level-L span composes, so a cover reads fewer than `copySpan` spans a level.
   */
  sequencerBatch: 32,
  sequencerListing: 1024,
  sequencerRelay: 2000,
  snapshotPages: 256,
  snapshotBytes: 131_072,
  copyRebase: 4096,
  copySpan: 16,
} as const;
