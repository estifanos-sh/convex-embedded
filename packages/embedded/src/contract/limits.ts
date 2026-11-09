import type { Document } from "../../../../docs/spec/runtime/limits/documents.yaml";
import type { Predicted, Query } from "../../../../docs/spec/runtime/limits/transactions.yaml";

import type { Commands } from "../../../../docs/spec/fields/kinds.yaml";
import type { Born } from "../../../../docs/spec/fields/log.yaml";
/**
 * Every bound the device and the deployment both enforce: the one declaration of them.
 * `tools/generate.ts` evaluates this module, folds it into the wire and storage contract IDs,
 * and generates `LIMITS` (`src/lib/limits.ts`) and `value::Limits` (`crates/value/src/limits.rs`)
 * from it, so neither language holds a copy of its own: the document bounds ({@link Document}), a
 * replicated query's page reads ({@link Query}), a replay's spend ({@link Predicted}) and what a
 * push holds back to fold ({@link Born}).
 * `recordCommands` holds {@link Commands}, and the `sequencer*` bounds.
 */
export const LIMITS_DECLARATION = {
  /**
   * What one Convex document may hold (convex-backend `common/src/document.rs` `MAX_USER_SIZE`
   * and `MAX_DOCUMENT_NESTING`, `value/src/lib.rs` `MAX_NESTING`, `MAX_OBJECT_FIELDS`,
   * `MAX_ARRAY_LEN`, convex-js `validateObjectField`, `identifier.rs` `MAX_IDENTIFIER_LEN`), and
   * the lengths a hosted id takes (`lib/table.ts`). A merge field's projection fits the same
   * document bounds alone.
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
   * The file storage one transaction may write and read (convex-backend `common/src/knobs.rs`
   * `TRANSACTION_MAX_NUM_FILES_WRITTEN`, `_FILE_WRITE_SIZE_BYTES`, `_NUM_FILES_READ`,
   * `_FILE_READ_SIZE_BYTES`), which `getTransactionMetrics` reports beside the others.
   */
  filesWritten: 10,
  fileWriteBytes: 16_777_216,
  filesRead: 10,
  fileReadBytes: 16_777_216,
  /**
   * The arguments one function call takes, as Convex measures them (convex-backend
   * `common/src/knobs.rs` `FUNCTION_MAX_ARGS_SIZE`, checked on the arguments array's size in
   * `udf/src/helpers.rs`): what bounds a device's batch push.
   */
  functionArgumentBytes: 16_777_216,
  /**
   * What one function call answers, as Convex measures it (https://docs.convex.dev/production/
   * state/limits, "Function return value size"): what bounds a feed answer.
   */
  functionResultBytes: 16_777_216,
  /** The rows a search ranks and the filters it takes (convex-backend `MAX_CANDIDATE_REVISIONS`). */
  searchResults: 1024,
  searchFilters: 8,
  /**
   * What a push holds back for each record it runs (`component/meter.ts`): `settle*`, what settling
   * a refused record reads after its run; `callIndexRanges`, what the transaction holds free as one
   * nested call starts, past what its function's modules read; `fieldIndexRanges`, a collaborative
   * field's reads and writes beyond its nested calls' loads. A device's run of a record it will push
   * holds the same back.
   */
  settleDocumentsRead: 256,
  settleBytesRead: 1_048_576,
  settleIndexRanges: 128,
  callIndexRanges: 128,
  fieldIndexRanges: 32,
  /**
   * What one run of a page's query may read beside the rows of its paginated read, which the
   * deployment tiles into pieces, and beside its render of the rows' collaborative fields
   * (`server/query.ts`, `PAGE_LIMITS`). A device's run of a replicated query is held to the same,
   * so a query the deployment refuses `limitExceeded` is refused on the device too.
   */
  pageDocumentsRead: 2048,
  pageBytesRead: 2_097_152,
  pageIndexRanges: 512,
  /**
   * The most the deployment's replay of a record spends beyond what its handler's own reads and
   * writes count (`server/mutation.ts` `replay`), which a device's meter adds to its run of a
   * record it will push, so a run the replay would carry past a Convex limit is refused on the
   * device first. Each is an upper bound read from the code it names, checked against the local
   * backend's `getTransactionMetrics` (`bench/ceiling.ts`): `replay*`, once a record: the batch's
   * own reads before the run, the replica's admission, the record's receipt and queue rows, the
   * prefix its inserts mint under, and the answer's reads; `insertBytesWritten`, the two rows each
   * insert files (`insertions` and its `rendered` lineage), besides four copies of its table's
   * name; `mintBytes`, one whole `mints` page of 32 ids, read and written once for each page a
   * record's inserts reach, besides two copies of the table's name; `field*`, each collaborative
   * field a record writes: its `B` read in the run beyond the value the device counts, and its
   * record and queue rows beyond the changes; `lineageBytesRead`, the lineage row read for each row
   * with collaborative fields the run reads or deletes; `join*`, each nested mutation call (its
   * join's rows, values and counters, and twice at the first, which opens the join; an application
   * call's `joinIndexRanges`, with its flush and its row's read, and its field's view, fold and
   * hold, comes to the 41 a call the local backend's replay spends and holds for a nested call
   * writing a text), and
   * `joinRowBytes` and `joinValueBytes` each row and value the call's flush carries beyond the
   * value itself; `componentIndexRanges`, each call of the component's own functions, a
   * mutation's in the join's place, beyond the reads the device's own run of it counts (the local
   * backend counts 8 for a `rev.create`, `rev.retain` or `rev.get` past its first);
   * `addressIndexRanges`, the `fields/lineages` lookup a `rev.create`, `rev.retain` or `rev.list`
   * makes of a row the run did not insert (10 on the local backend), a checkpoint of a row the run
   * inserted reading instead its place as it is taken.
   * `flushIndexRanges`: the component's `protocol.flush` at a join already open, beyond the row, value and effect ranges the flush itself counts (`bench/ceiling.ts`, stage flush).
   * `loadIndexRanges`: what a function's modules read at its first nested call beyond its later
   * calls, 2 on the local backend for the component as its package exports it, the one way an
   * application installs it (bundled from its source tree, every call reads 33 more);
   * `foldIndexRanges`, `bornIndexRanges` and `bornContainerIndexRanges`, what a push holds back to
   * fold the fields a record names (`fields/born`): the fold's call once a record, and
   * each field's reads in it, its log, root and rendered (3 to 5 on the local backend by kind), and
   * what settling each list or tree its kind declares reads (9);
   * `takeIndexRanges` and `takeDocumentsRead`, each checkpoint a revision call takes from the run's
   * join once the run handed it its record (`replays.take`, 8 on the local backend);
   * `viewIndexRanges` and
   * `viewContainerIndexRanges`, each collaborative field a record writes, its `B` view and logged
   * rows, and each list or tree its kind declares. `mintPage`: the ids one `mints` page
   * files (`component/sequenced/lineage.ts`); `stepArgumentBytes`: the arguments of a step the
   * component schedules itself (a sequencer wake, a field's reap, a pass's run), a `fieldRef` or a
   * key at most; `detach*`, each collaborative field of a row a record deletes
   * (`component/sequenced/detached.ts`): its marker and head read, then its first pin, or without a
   * head its first rendered and kept documents, and its marker written. `uploadBytesRead`: the upload row read for each file a record's run stores,
   * which the replay answers that file by (`component/uploads.ts`).
   */
  replayDocumentsRead: 16,
  replayBytesRead: 16_384,
  replayIndexRanges: 64,
  replayDocumentsWritten: 8,
  replayBytesWritten: 4096,
  insertBytesWritten: 512,
  mintBytes: 2304,
  fieldDocumentsRead: 5,
  fieldBytesRead: 4096,
  fieldDocumentsWritten: 4,
  fieldBytesWritten: 2048,
  lineageBytesRead: 512,
  joinDocumentsRead: 16,
  joinBytesRead: 4096,
  joinIndexRanges: 16,
  joinDocumentsWritten: 4,
  joinBytesWritten: 1024,
  joinRowBytes: 256,
  joinValueBytes: 128,
  componentIndexRanges: 7,
  flushIndexRanges: 6,
  loadIndexRanges: 7,
  foldIndexRanges: 12,
  bornIndexRanges: 5,
  bornContainerIndexRanges: 9,
  takeIndexRanges: 8,
  takeDocumentsRead: 3,
  addressIndexRanges: 10,
  viewIndexRanges: 13,
  viewContainerIndexRanges: 3,
  mintPage: 32,
  stepArgumentBytes: 256,
  detachDocumentsRead: 4,
  detachBytesRead: 8192,
  detachIndexRanges: 4,
  detachDocumentsWritten: 1,
  detachBytesWritten: 256,
  uploadBytesRead: 512,
  /**
   * The sequenced protocol's bound on one record: the edits it carries across its fields.
   */
  recordCommands: 256,
  /**
   * The sequencer's declared bounds, which no transaction metric decides:
   * Convex's one-second execution limit and an action's life are not in `getTransactionMetrics`.
   * `sequencerBatch`: records one batch mutation places at most; on a cloud deployment a batch of
   * 16 ran about 160 ms, half of it fixed, and at 32 ten typists hold with batches at most
   * 290–551 ms. `sequencerRelay`: batches one driver action starts before it hands over to a fresh
   * one, well inside an action's life at ~150 ms a batch. `sequencerRunning`: batches one driver runs
   * at once, Convex's own `SCHEDULED_JOB_EXECUTION_PARALLELISM` (convex-backend
   * `crates/common/src/knobs.rs`), half its function concurrency. `snapshotPages` and `snapshotBytes`: what
   * one snapshot answer page carries, so a device stages a bounded page whatever the field's size
   * (measured: 6.0 MB peak heap installing a million characters, against 146 MB unbounded).
   * `copyRebase`: span bytes the text copy holds before it writes a new base, however short the
   * text, so a short text is not rewritten whole every few batches. `copySpan`: level L−1 spans one
   * level-L span composes, so a cover reads fewer than `copySpan` spans a level.
   */
  sequencerBatch: 32,
  sequencerRelay: 2000,
  sequencerRunning: 8,
  snapshotPages: 256,
  snapshotBytes: 131_072,
  copyRebase: 4096,
  copySpan: 16,
} as const;

/**
 * Convex's clocks, as convex-js `WebSocketManager` keeps them: the reconnect backoff's first wait
 * after a close the client made (`clientMs`, `nextBackoff`'s reason `"client"`), after one whose
 * reason starts with a `closes` key (`serverDisconnectErrors`), and after any other (`firstMs`,
 * `defaultInitialBackoff`), doubled for each failure in a row up to `longestMs` (`maxBackoff`) and
 * jittered by up to half either way; and `silenceMs`, how long an open socket may stay silent
 * (`serverInactivityThreshold`). `tools/generate.ts` generates `value::Clocks`
 * (`crates/value/src/limits.rs`) from it, which the core's clocks wait by. It bounds nothing the
 * deployment checks, so no contract digests it.
 */
export const CLOCKS_DECLARATION = {
  clientMs: 100,
  firstMs: 1000,
  longestMs: 16_000,
  silenceMs: 60_000,
  closes: {
    InternalServerError: 1000,
    SubscriptionsWorkerFullError: 3000,
    TooManyConcurrentRequests: 3000,
    CommitterFullError: 3000,
    AwsTooManyRequestsException: 3000,
    ExecuteFullError: 3000,
    SystemTimeoutError: 3000,
    ExpiredInQueue: 3000,
    VectorIndexesUnavailable: 1000,
    SearchIndexesUnavailable: 1000,
    TableSummariesUnavailable: 1000,
    VectorIndexTooLarge: 3000,
    SearchIndexTooLarge: 3000,
    TooManyWritesInTimePeriod: 3000,
  },
} as const;
