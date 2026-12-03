import type { Document } from "../../../../docs/spec/runtime/limits/documents.yaml";
import type {
  Predicted,
  Query,
  Room,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";

import type { Commands } from "../../../../docs/spec/fields/kinds.yaml";
import type { Born } from "../../../../docs/spec/fields/log.yaml";
/**
 * Every bound the device and the deployment both enforce: the one declaration of them.
 * `tools/generate.ts` evaluates this module, folds it into the wire and storage contract IDs,
 * and generates `LIMITS` (`src/lib/limits.ts`) and `value::Limits` (`crates/value/src/limits.rs`)
 * from it, so neither language holds a copy of its own: the document bounds ({@link Document}), a
 * replicated query's page reads ({@link Query}), a replay's spend ({@link Predicted}) and what a
 * push holds back to fold ({@link Born}).
 * `recordCommands` holds {@link Commands}, `pushContexts` and `settleContexts` {@link Room}, and
 * the `sequencer*` bounds.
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
   * What a push holds back for each record it runs (`component/meter.ts`, `SETTLE`):
   * `settle*`, what settling a refused record reads after its run, its one component call, of the
   * module the call's admit loaded, whose start spends that module's reused context again (the
   * component's 5 index ranges, 2026-11-25), on the admission row the call holds
   * (`mutations/replay.yaml`, Held): a new replica's root's last ancestry row, which its settle
   * files the replica beside, or a resent record's receipt, one component row
   * (`componentRowBytes`) and its range, read by reasoning from `component/sequenced/replicas.ts`
   * `open` and `settle` (2026-11-28, not yet counted on a deployment);
   * `staleIndexRanges`, what a stale read of the rows a refused record's fields name
   * costs the push (3 on a cloud deployment, 2026-11-25), each row read again besides as large as a
   * document may be; `callIndexRanges`, what the transaction holds free as a nested call a run
   * makes starts where the build counted no context for its module: the most a record's first two
   * calls' modules read together on a cloud deployment, its transport's 12 index ranges and the
   * component's 5 (2026-11-25); every call, the first and each later one, spends its module's
   * reused context, which the build counts into the pack beside each function and into the
   * generated `_embedded/schema.ts`, and holds that back where it is counted
   * (`docs/spec/runtime/limits/transactions.yaml`, Guarded);
   * checked as each call starts, never held to the end. A device's run of a record it will push,
   * and of a page, checks the same.
   */
  settleDocumentsRead: 1,
  settleBytesRead: 256,
  settleIndexRanges: 6,
  staleIndexRanges: 3,
  callIndexRanges: 17,
  /**
   * What the deployment's run of a page's query spends past its handler's reads, which a
   * replicated query's reads outside its paginated read are held to Convex's limits less, on the
   * device and on the deployment alike ({@link Query}, `server/query.ts` `PAGE_LIMITS`), so a
   * query the deployment refuses `limitExceeded` is refused on the device too: the run's load (17
   * index ranges on a cloud deployment, its first run, 2026-11-25), which reads no secret, for the
   * page hands its run the keys (`server/page.ts`), and the page call's own reads before its first
   * run, counted from `component/rows.ts` `page` rather than measured: the component's load (5),
   * the `contracts` row its standing reads and the secret's `keys` row, a range and a document of
   * a component row's bytes (`componentRowBytes`) each. A nested call the handler makes checks a
   * call's load free as it starts (`callIndexRanges`) and spends its own load, so none is reserved
   * for it.
   */
  pageDocumentsRead: 2,
  pageBytesRead: 512,
  pageIndexRanges: 24,
  /**
   * What the deployment's push of a record spends beyond what its handler's own reads and writes
   * count (`server/call.ts`, `server/replays.ts` `replay`), which a device's meter adds to its run
   * of a record it will push, so a run the replay would carry past a Convex limit is refused on the
   * device first; each counted on a cloud deployment with `getTransactionMetrics` (2026-11-26):
   * `start*`, what the call's admit, its first component call, pays once before any record runs:
   * the component's load (15, counted on a cloud deployment, 2026-11-26) and its two rows, the
   * `contracts` row holding the stamp and the epoch and the replica's admission row (by reading),
   * which binds a replica admitted before by its own `root`; a new replica's bind reads besides
   * its root's last ancestry row (`settle*`), which each settle of it, a replay's and a refusal's,
   * reads again to file it, three reads while no record of the replica was answered;
   * `stamp*`, what it pays besides on the deployment's first push, which names no epoch since
   * none was stamped before it: the stamp's read of each table a reset clears (29), its secret
   * and the `contracts` row it reads again (31), and the 2 rows it writes, its secret and the
   * `contracts` row naming the stamp and the first epoch; `replay*`, once a record: the admit's
   * two rows (`start*`), 2 documents of a component row's bytes each, its settle after the
   * handler reading none, a row the record inserted among them, which it answers from the value
   * its insert wrote (`docs/spec/sync/push.yaml`, Answered), a component call of the module the admit loaded on the admission row
   * the call holds (`mutations/replay.yaml`, Held), so it loads and reads nothing but its module's
   * context, which it spends again as it starts (`settleIndexRanges`),
   * the 2 rows it writes, its receipt and the replica's admission row with its acknowledgement,
   * and a new replica's ancestry besides, one row while no record of the replica was answered,
   * within the bytes, and the one job it schedules to retire the receipts that acknowledgement
   * passed (`stepArgumentBytes`); `insertDocumentsWritten` and `insertBytesWritten`, the row each
   * insert of a minted id into a table a collaborative value may name files beyond the row itself,
   * its `insertions` row (`component/sequenced/insertions.ts`, `docs/spec/fields/lineage.yaml`,
   * Filed), which the record's `fields/push` writes in the push's transaction, besides four copies
   * of its table's name; an insert into any other table files none; and, for every insert, once a record for each id prefix
   * its inserts name, the prefix's `minters` row, read, and written where no record filed it
   * before, a component row; `mintBytes`, one whole `mints` page of 32 ids, read and written once for each page a
   * record's inserts reach, besides two copies of the table's name; `field*`, each collaborative
   * field a record writes: its `B` read in the run beyond the value the device counts, and its
   * record and queue rows beyond the changes, and the record's first besides the secret's `keys`
   * row its settle reads to check a capability, a component row; `lineageBytesRead`, the lineage row read for each row
   * a lineage lookup sends (a row it reads, by `get` or a query, reads none: a
   * cloud deployment counts 1 a nested call that reads and writes its row, its point read, as the
   * device does); `componentRowBytes` the row a mutation of the component's reads and writes, a
   * call of the component's spending no more than the reads the device's own run of it counts (1
   * for a `rev.create` or `rev.list` past its function's load on a cloud deployment, 2026-11-10);
   * `addressIndexRanges`, the `fields/lineages` lookup a `rev.create`, `rev.retain` or `rev.list`
   * makes of each row it sends, the row and each id its value holds that the run did not insert
   * nor an earlier lookup name by another lineage, besides its load once, a checkpoint of a row the run
   * inserted reading instead its place as it is taken (a cloud deployment counts 8 for a record's
   * first, its load among them, and 1 for each later one, 2026-11-10).
   * `loadIndexRanges`: what a function's modules read at its first nested call beyond its later
   * calls, the most measured on a cloud deployment: a transport module's 12, the component's 5
   * (2026-11-25); each call spends its module's reused context besides, which the build counts;
   * `foldIndexRanges`, `bornIndexRanges` and `bornContainerIndexRanges`, what a push holds back to
   * fold the fields a record names (`fields/born`): the fold's call once a record, and
   * each field's reads in it, its log, root and rendered (3 to 5 on the local backend by kind), and
   * what settling each list or tree its kind declares reads (9); `viewIndexRanges` and
   * `viewContainerIndexRanges`, each collaborative field a record writes, its `B` view and logged
   * rows, and each list or tree its kind declares: a text's view on its stale snapshot, a
   * transaction of its own whose load it counts, read 17 on a cloud deployment (2026-11-10).
   * `mintPage`: the ids one `mints` page files (`component/sequenced/lineage.ts`), which the
   * replay's `fields/named` binding of a record's arguments reads for each minted id they hold;
   * `stepArgumentBytes`: the arguments of a step the component schedules itself (a sequencer wake,
   * a field's reap, a pass's run), a `fieldRef` or a marker's id at most. `uploadBytesRead`: the upload row read for each file a record's run stores, which the
   * replay answers that file by (`component/uploads.ts`).
   * `held*`, once a record writing fields the device holds as chunks (`server/heads.ts`): the
   * push's stale `_settle:rows` and `_settle:checking` reads, the call's `chunks/log` and
   * `chunks/hold`, the `_settle` module's load and the chunks component's (`callIndexRanges`), and
   * what they read and write of the writer's once (its markers and admission row, the state's
   * stamp, the receipt its verdicts are kept on, the capability secret the hold opens);
   * `heldRowIndexRanges`, each row of those fields: the hold's read of the row, whose patch Convex
   * counts a read, the one interval an unstarted row's check reads it by in its transaction where
   * its stale snapshot is older (`runtime/meta.yaml`, Stale) and the record's handler patches it
   * by, which runs under limits that leave it this term (`Meter.written`); an unstarted row's
   * controls range, which the check reads again in its transaction (its stale snapshot is trusted
   * for nothing there, `Meter.UNSTARTED`, `component/chunked/reads.ts`, `by_row`); a field's hold
   * reads its log past its control's cursor (`Meter.LOGGED`), and a started field's hold its control
   * alone and a map's entries, the writer's dictionary entry taken unread from the check at the
   * control's version and its row's adoption log read only where the control counts one
   * (`Meter.RESUMED`), and an unstarted text field's hold, as it starts the field, its maps,
   * the writer's dictionary entry and the writer's own rows, a range each, which the device alone
   * holds (`Meter.STARTS`); `heldField*`, each held field the record
   * writes: its containers' documents the fold reads, its logged rows, its fold's
   * documents, the patch of its value into its row, and the wake that settles it
   * (`stepArgumentBytes`); the call's one wake of every row it logs is the once term's. A held
   * field of a row a record inserts is bare and spends none of the row or field terms, only the
   * check's read of the row, a document and no range, for Convex counts no range for a read of a
   * row its transaction inserted: the insert's id range holds it (Convex's database crate,
   * `register_new_id` and `record_indexed_directly`, at cc67c95) (docs/spec/fields/log.yaml, Born). A record writing one held field spent 93 index ranges past
   * its handler's own on a cloud deployment (2026-11-30, `ceilings:ends`: 58 in the call's rows and
   * check past the admit's 17, 14 in `chunks/log`, 21 in `chunks/hold`) while the check still
   * read a range of applied rows, which keeping the state on the writer's row removed: 92 by that
   * count, not measured again on a cloud deployment, which an unstarted field's once, row and
   * `Meter.LOGGED` terms sum to, a started field's holding back 4 more. In process (`bench/oracle` `carry`, 2026-11-30, a point read counted as a range)
   * one record naming 1,000 held fields of one row read 1.0 ranges a field unstarted and 2.0
   * started past 15 a call and row; one naming one held field of each of 1,000 rows read 7 a row
   * unstarted, reborn as unstarted, 5 deferred and 10 started, of them 3, 3, 2 and 2 point reads,
   * past 9 to 11 a call, and 1 a row born (the cloud's module loads and the admit not counted),
   * held back 7, 7, 7 and 11 (1.01x, 1.01x, 1.41x, 1.11x); a started field's term keeps one more
   * for the chunk its ops reach, not counted. In process (`bench/oracle` `carry rows`, 2026-12-02, the
   * transaction's own ranges and point reads, the check's stale reads charging none) one record
   * naming one held field of each of 1,000 rows spent 3,008 unstarted and reborn, 1,006 deferred
   * (logged, never held) and 4,005 started, held back 4,085 (1.36x, 4.06x, 1.02x); a started map's
   * entries hold back one more a row, 5,085, past Convex's 4,096. A started field's hold read 4
   * ranges and a point read a row before it took the writer's dictionary entry from the check, and
   * 3 ranges and a point read once it read its row's adoption log only where its control counts
   * one (2026-12-03). The documents and bytes read are counted from the reads
   * `component/chunked/reads.ts` names, not measured. `heldFieldDocumentsWritten` is what
   * one held field's hold writes past the documents of its containers, which both meters add from
   * the value it holds (`Meter.bodies`, `sequence::chunk::fold::documents`: a container's first
   * chunk, a list's or tree's index, and past the chunk bound each chunk a re-key halves it into
   * and its map, and each index or entry chunk a split halves it into): its control, the
   * dictionary entries of the row value's adoption and of its writer, and the patch of the value
   * into its row, each once, a field the meter knows started writing the second and the last of
   * none (`Meter.START`) (`bench/oracle` `carry rows`, 2026-11-30, every write counted as Convex
   * counts it). An unstarted list whose row holds items without ids wrote 5 a field at 1 to 10,000
   * rows (4 and 1 body, predicted 6), a map of two lists 9 (predicted 9), of six lists and trees 17
   * (predicted 17), of three texts 7 (predicted 8), a 12 KB text 8 (predicted 11), a list of 300
   * items 11 (predicted 13); a started field 1 with no ops (predicted 4), a reborn list 3.
   */
  startIndexRanges: 17,
  stampIndexRanges: 31,
  stampDocumentsWritten: 2,
  stampBytesWritten: 1024,
  replayDocumentsRead: 2,
  replayBytesRead: 512,
  replayDocumentsWritten: 2,
  replayBytesWritten: 4096,
  insertBytesWritten: 512,
  mintBytes: 2304,
  fieldDocumentsRead: 5,
  fieldBytesRead: 4096,
  fieldDocumentsWritten: 4,
  fieldBytesWritten: 2048,
  lineageBytesRead: 512,
  componentRowBytes: 256,
  loadIndexRanges: 12,
  foldIndexRanges: 12,
  bornIndexRanges: 5,
  bornContainerIndexRanges: 9,
  addressIndexRanges: 1,
  viewIndexRanges: 17,
  viewContainerIndexRanges: 3,
  mintPage: 32,
  stepArgumentBytes: 256,
  uploadBytesRead: 512,
  insertDocumentsWritten: 1,
  heldIndexRanges: 85,
  heldDocumentsRead: 5,
  heldBytesRead: 1280,
  heldDocumentsWritten: 2,
  heldBytesWritten: 512,
  heldRowIndexRanges: 1,
  heldFieldDocumentsRead: 13,
  heldFieldBytesRead: 4096,
  heldFieldDocumentsWritten: 4,
  heldFieldBytesWritten: 2048,
  /**
   * The sequenced protocol's bound on one record: the edits it carries across its fields.
   */
  recordCommands: 256,
  pushContexts: 64,
  settleContexts: 2,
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
