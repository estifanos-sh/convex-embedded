import type { DeploymentMetadata, UserIdentity } from "convex/server";
import type { JSONValue, ValidatorJSON, Value as ConvexValue } from "convex/values";

import type { AdmissionCode } from "../lib/refusal";
import type { EmbeddedMergeMeta } from "../schema/meta";
import type {
  JobOutcome,
  ReadCounts,
  ReadSet,
  ResultEntry,
  ResultSince,
  RunFinish,
  RunFinished,
  RunRoom,
  RunStart,
  RunStarted,
  RunWrite,
  RunWritten,
  Running,
  Stand,
  Transfer,
  WatchChange,
} from "./call";

export type { ResultEntry, ResultRow } from "./call";

export interface PendingCommitTs {
  readonly kind: "commitTs";
}

export const PENDING_COMMIT_TS: PendingCommitTs = Object.freeze({ kind: "commitTs" });

/**
 * The column's pending commit timestamp marker, or `undefined` for a settled value. The marker is
 * the one instance: a document spelled like it is a document.
 */
export function pendingColumn(value: unknown): PendingCommitTs | undefined {
  return value === PENDING_COMMIT_TS ? PENDING_COMMIT_TS : undefined;
}

export type ColValue = string | number | bigint | boolean | null | undefined | PendingCommitTs;

export interface ColumnDef {
  name: string;
  field?: string;
}

export interface IndexDef {
  name: string;
  fields: string[];
  columns?: string[];
}

export type MergeFieldDef = EmbeddedMergeMeta & { field: string; optional?: true };

export interface TableDef {
  name: string;
  placement: "replicated" | "device";
  columns: ColumnDef[];
  mergeFields?: MergeFieldDef[];
  document?: ValidatorJSON;
  indexes: IndexDef[];
  /** Full-text indexes: the first field is the one searched, the rest the filter fields. */
  searchIndexes?: IndexDef[];
}

export interface StoreSchema {
  hash: string;
  tables: TableDef[];
}

export type StoredDoc = Record<string, unknown> & {
  _id: string;
  _creationTime: number;
};

export interface JobCompletion {
  jobId: string;
  nowMs: number;
}

export type Bound =
  | { kind: "eq"; value: ColValue }
  | {
      kind: "range";
      lower?: ColValue;
      lowerInclusive?: boolean;
      upper?: ColValue;
      upperInclusive?: boolean;
    };

export const DEFAULT_READ_PAGE = 1_024;

export interface ReadSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
  order: "asc" | "desc";
  pageSize?: number;
  /** The key past which the page starts: a prior page's `next`, or a key of the read's order. */
  resumeAfterKey?: ColValue[];
  /**
   * The collaborative fields a run builds ahead of its handler's first read: each is built where
   * the device has caught up on it and left out where it has not, for that read to ask for.
   * Omitting the list builds every declared field, refusing one the device has not caught up on
   * (`EMBEDDED_FIELD_PENDING`).
   */
  merge?: readonly string[];
}

/**
 * One execution of a query plan (`crates/storage/src/store/plan.rs`): the index range walked in
 * `order` past `after`, the mutation's `staged` rows laid over the store's, each row counted as
 * the index yields it and handed on only when every filter passes.
 */
export interface PlanSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
  order: "asc" | "desc";
  after?: readonly ColValue[];
  merge?: readonly string[];
  /** Each `.filter`'s expression, as convex-js serializes it. */
  filters: readonly JSONValue[];
  /** The table's collaborative field paths, which a filter reading one discloses. */
  declared: readonly string[];
  /** The staged rows inside the range and past `after`, in its order, each with its key. */
  staged: readonly { doc: StoredDoc; key: readonly ColValue[] }[];
  /** The ids of the store's rows a staged row or delete stands in for. */
  shadowed: readonly string[];
  take: number;
  page?: { rows?: number; bytes?: number; pinned: boolean };
  end?: readonly ColValue[];
  budget: { rows: number; bytes: number };
  hosted: number;
}

/** What one execution read and hands on. */
export interface PlanRead {
  /** The store's rows every filter passed, in order. */
  docs: StoredDoc[];
  /** The order rows are handed on in: `0` the next store row, `k + 1` the `k`th staged row. */
  order: readonly number[];
  /** The staged rows read, kept or not. */
  staged: number;
  read: number;
  bytes: number;
  /** The bytes of the rows read as the device holds them, which a page's limits count. */
  scanned: number;
  after?: ColValue[];
  exhausted: boolean;
  cut: boolean;
  last?: ColValue[];
  middle?: ColValue[];
  disclosed: readonly string[];
}

export interface DocPage {
  docs: StoredDoc[];
  /** The key past which the next page starts, when more rows follow. */
  next: ColValue[] | null;
  versions?: Record<string, number>;
  /** What holding the page costs, when its decoder froze it; a page holding binary has none. */
  cost?: number;
}

type IdMappingBase = {
  table: string;
  localId: string;
  createdTime: number;
  updatedTime: number;
};

export type IdMapping = IdMappingBase &
  (
    | { mapping: "local" }
    | { mapping: "mapped"; convexId: string }
    | { mapping: "deleted"; convexId?: string }
  );

export interface FileMetadata {
  storageId: string;
  sha256: string;
  size: number;
  contentType?: string;
  source?: string;
  createdTime: number;
  updatedTime: number;
}

/**
 * What a write names of the file its stage holds; the store computes its size and digest.
 * `sha256` is the digest the caller expects, base64 as `store(blob, { sha256 })` takes it.
 */
export interface FileStoreInput {
  storageId: string;
  contentType?: string;
  source?: string;
  sha256?: string;
  createdTime: number;
  updatedTime: number;
}

export interface PendingUpload {
  localStorageId: string;
  sha256: string;
  size: number;
  contentType?: string;
  state: "pending" | "claimed";
  createdTime: number;
  updatedTime: number;
}

export type ScheduledState = "pending" | "running" | "complete" | "canceled" | "failed";

export type ScheduledFunctionKind = "mutation" | "action";

export interface ScheduledJob {
  jobId: string;
  kind: ScheduledFunctionKind;
  name: string;
  args: ConvexValue;
  dueTime: number;
  state: ScheduledState;
  createdTime: number;
  updatedTime: number;
  /** A failed job's error, as Convex's `_scheduled_functions` reports it. */
  error?: string;
}

/**
 * One page of the files or jobs the device holds, by creation time (`created`) or by id, in
 * `order` and strictly past `time` and `id`. By creation time, a `time` with no `id` stands before
 * every entry created then.
 */
export interface Walk {
  created: boolean;
  order: "asc" | "desc";
  time?: number;
  id?: string;
  limit: number;
}

export interface CountSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
}

/** A result's place in relevance order: its score, then its creation time, then its id. */
export interface SearchKey {
  score: number;
  creationTime: number;
  id: string;
}

/**
 * A search read: `index`'s rows matching `query` and every equality filter, in relevance order,
 * strictly past `after`, with a mutation's staged rows laid over the store's.
 */
export interface SearchSpec {
  table: string;
  index: string;
  query: string;
  filters: ReadonlyArray<{ field: string; value: ColValue }>;
  after?: SearchKey;
  /** The mutation's staged rows of the table, and the ids it staged deletes of. */
  staged: readonly StoredDoc[];
  deleted: readonly string[];
}

/**
 * A search read's ranked ids past its cursor, each with its score and creation time, whether a
 * read from the start reached the cap, and the stored rows of the leading ids, read in the
 * transaction that ranked them.
 */
export interface SearchRanked {
  ids: readonly string[];
  scores: readonly number[];
  times: readonly number[];
  capped: boolean;
  /** The store's version the ranking read; a later read of its rows names it. */
  version: number;
  /** The stored rows of the first `rows` ranked ids in rank order, leaving out staged ones. */
  page: DocPage;
}

/** One read of a document batch. */
export type DocRead =
  | { kind: "doc"; table: string; id: string; merge?: readonly string[] }
  | { kind: "page"; spec: ReadSpec }
  | { kind: "version"; table: string; id: string };

/** What one read of a document batch answers; a failed read fails alone. */
export type DocAnswer =
  | { kind: "doc"; doc: StoredDoc | undefined }
  | { kind: "page"; page: DocPage }
  | { kind: "version"; version: number | undefined }
  | { kind: "error"; error: Error };

export interface DocSurface {
  /**
   * The rows of `table` that `ids` names, one answer for each id in its order (`undefined` where
   * no row holds it), read from one snapshot on the calling thread, building the collaborative
   * fields `merge` names, every one the device holds when `merge` is absent. A field the device
   * has not caught up on refuses the read (`EMBEDDED_FIELD_PENDING`), unless the read builds it
   * `early`, ahead of a handler's first read of it, which then asks for it.
   */
  read(
    table: string,
    ids: readonly string[],
    merge?: readonly string[],
    early?: boolean,
  ): readonly (StoredDoc | undefined)[];
  /**
   * Whether each row `ids` names holds each of `fields`, collaborative fields of `table`, row by
   * row in their order, on the calling thread.
   */
  held(table: string, ids: readonly string[], fields: readonly string[]): boolean[];
  rows: {
    /**
     * The rows of `table` that `ids` names with their creation `times`, in that order, with the
     * collaborative `fields` built, on the calling thread; a row gone is left out.
     */
    read(
      table: string,
      ids: readonly string[],
      times: readonly number[],
      fields: readonly string[],
    ): readonly StoredDoc[];
  };
  /** Every read answered in order, from one snapshot, in one call. */
  batch: { read(requests: readonly DocRead[]): Promise<DocAnswer[]> };
  /** Bytes one bounded step of store work moves, which a reader of many rows pages by. */
  step(): number;
  point: {
    /**
     * The row of `table` that `id` names, built as `read` builds it, asked with the turn's other
     * point reads in one call.
     */
    read(
      table: string,
      id: string,
      merge?: readonly string[],
      early?: boolean,
    ): Promise<StoredDoc | undefined>;
  };
  /** What the core's reads have cost so far: plain integers (`crates/device/src/reads.rs`). */
  counts(): ReadCounts;
  version: { read(table: string, id: string): Promise<number | undefined> };
  page: { read(spec: ReadSpec): Promise<DocPage> };
  plan: { read(spec: PlanSpec): Promise<PlanRead> };
  /**
   * Which of `rows` pass every filter, as the store's port of Convex's evaluator answers: the rows
   * the executor does not walk, a search's and a virtual system table's.
   */
  filter: { read(filters: readonly JSONValue[], rows: readonly StoredDoc[]): readonly boolean[] };
  count: { read(spec: CountSpec): Promise<number | null> };
  search: {
    read(spec: SearchSpec, rows: number, merge?: readonly string[]): Promise<SearchRanked>;
    /**
     * The stored rows of `table` that `ids` names with their creation `times`, in that order,
     * read at the state the ranking under `version` read; `undefined` once a commit moved it.
     */
    rows: {
      read(
        table: string,
        ids: readonly string[],
        times: readonly number[],
        version: number,
        merge?: readonly string[],
      ): Promise<DocPage | undefined>;
    };
  };
  base: { read(table: string, id: string): Promise<StoredDoc | undefined> };
}

/** Collaborative fields as a retained result names them. */
export interface FieldSurface {
  /**
   * The field of row `id` named `field` as the deployment renders it at exactly `seq`, without
   * the device's pending records: `undefined` while the device holds it at another seq.
   */
  read(table: string, id: string, field: string, seq: number): Promise<ConvexValue | undefined>;
  /** Whether any of `places` holds a record of this replica its feed has not brought back. */
  ahead(places: readonly { table: string; id: string; field: string }[]): Promise<boolean>;
}

export interface ResultSurface {
  read(key: string): Promise<ResultEntry | undefined>;
  /**
   * The result at `key` as its digest (the SHA-256 of what the store holds), and its entry unless
   * that digest is `known`, in one read: a holder of the entry under `known` decodes nothing while
   * the result is unchanged. `undefined` when the store holds none.
   */
  since(key: string, known?: Uint8Array): Promise<ResultSince | undefined>;
  delete(key: string): Promise<void>;
}

/**
 * The device's mutation ledger. A call accepted for a worker that may replay it (`owner`) keeps
 * the answer it commits or fails with as a receipt, which a replay of its id reads, until that
 * worker acknowledges the answer or ends.
 */
export interface MutationSurface {
  receipt: {
    delete(owner: string, mutationIds: readonly string[]): Promise<void>;
    clear(owner: string): Promise<void>;
    owners: { read(): Promise<string[]> };
  };
}

/**
 * The store's write path held for device mutations' runs: each run adds a holder and deletes it
 * once done, and while any holder stands the replication client's store jobs wait, in order,
 * running once the last leaves, so nothing but a mutation's own commits moves the store under
 * its reads.
 */
/** A row a mutation's run reads, as its handler sees it, and its size as Convex counts it. */
export interface RunRow {
  row: StoredDoc;
  size: number;
}

/**
 * A mutation's run, the handler port (\`crates/storage/src/store/run.rs\`): \`start\` opens it behind
 * every store job already posted and holds the store's gate, so no replication job lands between
 * its reads and its commit; the rest answer on the calling thread.
 */
export interface RunSurface {
  start(start: RunStart): Promise<RunStarted>;
  /** The row as the run's handler sees it; \`tracked\` names a read its push carries. */
  read(table: string, id: string, tracked: boolean): RunRow | undefined;
  /** Stages \`write\`, its value encoded as \`value\`, unless it costs more than \`room\` leaves. */
  write(write: RunWrite, room: RunRoom, value: Uint8Array): RunWritten;
  mark(): number;
  rewind(mark: number): void;
  finish(finish: RunFinish): RunFinished;
}

/**
 * The host's `Blob` as the store reads and writes it. Each host gives its own, so the store reaches
 * only what its platform's `Blob` has: React Native's has no `arrayBuffer` and is built from no
 * bytes, so the Expo module moves its bytes natively.
 */
export interface BlobSurface {
  readonly url: BlobUrlSurface;
  /**
   * Appends the bytes of `blob` to the stage the transfer `stage` names, in pieces of at most its
   * chunk, each read alone.
   */
  write(stage: Transfer, blob: Blob): Promise<void>;
  /** The bytes of the stored `file` as a Blob, or `undefined` when the store holds none. */
  read(file: FileMetadata): Promise<Blob | undefined>;
}

/** URLs local to this device for the files the store holds, as `ctx.storage.getUrl` answers. */
export interface BlobUrlSurface {
  /**
   * A URL over the bytes of the stored `file`, or `undefined` when the store holds none or the
   * platform has no local URL to give.
   */
  write(file: FileMetadata): Promise<string | undefined>;
  /** Gives up a URL `write` answered: what it kept of the file goes. */
  delete(url: string): void;
}

export interface IdSurface {
  write(mapping: IdMapping): Promise<void>;
  read(table: string, localId: string): Promise<IdMapping | undefined>;
  /** Whether a held upload or an unsettled local write may still map `localId`. */
  pending(table: string, localId: string): Promise<boolean>;
  /** The mapping hosted id `convexId` names: its live mapping, else the deleted one created last. */
  hosted: {
    read(table: string, convexId: string): Promise<IdMapping | undefined>;
    /** `read`, answered on the calling thread, for a read that cannot wait. */
    peek(table: string, convexId: string): IdMapping | undefined;
    /** A hosted id of `table` some mapping names: it carries the table's number. */
    any(table: string): string | undefined;
    /**
     * The length of the hosted ids `table`'s rows hold on the deployment, answered on the calling
     * thread (`crates/storage/src/store/views/id.rs` `Hosted::length`).
     */
    length(table: string): number;
  };
  /** Up to `limit` of `table`'s mappings past the local id `after`, by local id. */
  page: { read(table: string, after: string | null, limit: number): Promise<IdMapping[]> };
}

export interface FileSurface {
  /**
   * Opens a stage to stream a file's bytes into by the transfer answered, first spending the
   * upload URL `url` names, which must have been minted in the partition the store stands in.
   */
  stage(url?: string): Promise<Transfer>;
  /** Publishes the stage the transfer `op` names as the file `input` names, answering its metadata. */
  write(op: number, input: FileStoreInput): Promise<FileMetadata>;
  /** A transfer to read the bytes the hex digest `sha256` names, or `undefined` when the store holds none. */
  open(sha256: string): Promise<Transfer | undefined>;
  /** Lets go of the transfer `op`: a stage not written is dropped. */
  release(op: number): void;
  read(storageId: string): Promise<FileMetadata | undefined>;
  delete(storageId: string): Promise<void>;
  page: { read(walk: Walk): Promise<FileMetadata[]> };
  /** Whether any hosted file a held page names still waits for its bytes. */
  waiting: { read(): Promise<boolean> };
}

/**
 * The bytes of a transfer, by its operation: what a POST sends or a host reads, and where a
 * download or a host's write appends, refused once the operation is no longer outstanding.
 */
export interface TransferSurface {
  /** Chunk `index` of what the POST `op` sends, or `undefined` past its end or once it is gone. */
  chunk(op: number, index: number): Promise<Uint8Array | undefined>;
  /** Appends a piece of at most a chunk to the stage the read `op` fills. */
  append(op: number, piece: Uint8Array): Promise<void>;
}

export interface UploadSurface {
  /** Up to `limit` uploads past the upload `after`, by local storage id. */
  read(after: string | null, limit: number): Promise<PendingUpload[]>;
  url: {
    /** Mints the token of an upload URL good in the partition the store stands in. */
    write(): Promise<string>;
  };
}

/** What the core hands its host to run: a job it leased in `partition`. */
export interface JobHandler {
  /** Runs `job`, fenced to `partition`, and ends it with `finish`. */
  run(job: ScheduledJob, partition: string): void;
}

/**
 * The scheduler (`crates/device/src/schedule.rs`): the core leases the next due job in the
 * partition the store stands in and hands it to the host's `JobHandler`, one at a time; the host
 * arms the wake of the next job's time from the core's `Idle` step.
 */
export interface ScheduleSurface {
  /** Writes `job` into the partition the store stands in, under an exclusive call that holds it. */
  write(job: ScheduledJob): Promise<void>;
  read(walk: Walk): Promise<ScheduledJob[]>;
  job: { read(jobId: string): Promise<ScheduledJob | undefined> };
  /** Whether a job was canceled; with `local`, only a job of a device-only function is. */
  cancel(jobId: string, local: boolean): Promise<boolean>;
  /** A commit wrote or canceled jobs. */
  changed(): void;
  /**
   * The host runs jobs through `handler`; with `local`, of device-only functions alone, for a
   * replicating device runs no other.
   */
  run(handler: JobHandler, local: boolean): void;
  /** The job the core handed out ended. */
  finish(job: string, outcome: JobOutcome): void;
}

export interface RemoteSubscription {
  fn: string;
  args: JSONValue;
  resultCacheKey: string;
  cursor?: {
    path: string;
    boundary: {
      rowId: string;
      values: Array<{ field: string; value?: JSONValue; missing?: true }>;
    };
  };
  /**
   * Where the device pinned the page's end: past the boundary row, or at the end of the range
   * (`null`). The deployment's page ends there too.
   */
  end?: {
    boundary: {
      rowId: string;
      values: Array<{ field: string; value?: JSONValue; missing?: true }>;
    } | null;
  };
}

/**
 * What moved in the hosted subscriptions a device holds since its remote actor last heard: those
 * it took on and those it let go. A new actor holds none, so it first hears every one held.
 */
export interface RemoteScope {
  hold: RemoteSubscription[];
  release: RemoteSubscription[];
}

export interface RemoteSurface {
  start(options: RemoteStartOptions): Promise<void>;
  close(): Promise<void>;
  pull(localProgress: boolean): Promise<RemoteTick>;
  identity(): Promise<RemoteIdentity>;
  scope: { write(scope: RemoteScope): Promise<void> };
  /**
   * The host's network went up or down. Up ends every wait on the reconnect clock at once, as
   * Convex's client reconnects on the browser's `online` event.
   */
  network(online: boolean): Promise<void>;
  /**
   * The token the client's provider last handed the running session, `null` before it hands one
   * or once the session stops. It is held in memory alone: no store record or log carries it.
   */
  token: { read(): string | null };
}

/** What a watch asks of its host when the core wants its query run or has released its answer. */
export interface WatchHandler {
  /** Runs the watch's query as run `run`, and ends it with `ran`. */
  rerun(run: number): void;
  /** Releases the answer run `run` held, standing at the commit sequence `at`. */
  publish(run: number, at: number): void;
}

/**
 * The watched queries the core keeps: which commit reaches which watch, which watch owes a run,
 * and the order the answers to a commit leave in (`settlement.md`).
 */
export interface WatchSurface {
  /**
   * Opens a watch that reads as the identity token provider `provider` names (none for the
   * store's own); the core hands `handler` its first run at once.
   */
  open(handler: WatchHandler, provider?: number): number;
  close(watch: number): void;
  /** The watches run again. */
  rerun(watches: readonly number[]): void;
  /** Run `run` of `watch` ended with these reads; `answered` when it holds an answer to release. */
  ran(watch: number, run: number, reads: ReadSet, answered: boolean): void;
  /**
   * Reports what a commit changed. Resolves with the commit sequence once every watch it reached
   * has published its answer, never before. `running` is what each run out has read so far.
   */
  commit(change: WatchChange, running: readonly Running[]): Promise<number>;
  /** Told the tables a remote turn changed, ahead of the runs it owes. */
  moved(listener: (tables: ReadonlySet<string>) => void): () => void;
}

/**
 * The application's calls the core orders (`settlement.md`, `identity.md`): an exclusive call runs
 * alone, in the order it arrived, once the store stands where its `stand` says; a shared one runs
 * beside every other, and runs again if the store moved partitions while it ran. A call after the
 * store began to close rejects `EMBEDDED_STORE_ENDED`; one that needs a partition the store is not
 * in rejects `EMBEDDED_RUNTIME`. `signal` ends a shared call that has not begun.
 */
export interface CallSurface {
  /** Runs `work` alone, once the store stands where `stand` says; it runs as the `grant`'s identity. */
  exclusive<T>(stand: Stand, work: (grant: Grant) => Promise<T>): Promise<T>;
  /** Runs `work` alone in `partition`; `undefined`, and `work` never begun, once the store left it. */
  fenced<T>(
    partition: string | undefined,
    work: () => Promise<T>,
  ): Promise<{ value: T } | undefined>;
  /** Runs `work` beside every other call, again if the store moved partitions while it ran. */
  shared<T>(stand: Stand, work: (grant: Grant) => Promise<T>, signal?: AbortSignal): Promise<T>;
  /** Runs `work` beside every other call in `partition`, rejecting if the store left it. */
  held<T>(partition: string | undefined, work: () => Promise<T>): Promise<T>;
  /** Resolves once the store stands where `stand` says. */
  wait(stand: Stand, signal?: AbortSignal): Promise<void>;
  /** Where the store stands now, as `stand` needs it. */
  stood(stand: Stand): Grant & { serves: boolean };
  /** Told the partition the store moved to, ahead of the work that waits behind the move. */
  entered(listener: (key: string) => void): () => void;
}

/** What a call that began was granted: the store's moves so far, and the identity it runs as. */
export interface Grant {
  moves: number;
  identity: UserIdentity | null;
}

/**
 * What the application installs as its token provider (Convex's `setAuth`): the core reads its
 * token, and reports `change` once, as `onChange` does.
 */
export interface AuthSource {
  token(forceRefreshToken: boolean): Promise<string | null>;
  change(authenticated: boolean): void;
}

export interface DeploymentSurface {
  /** What the deployment answered `getDeploymentMetadata()` with when the store last connected. */
  read(): Promise<DeploymentMetadata | undefined>;
}

export interface RemoteTransportIngress {
  closed(socket: number, reason: string): void;
  /**
   * Queues a frame of `socket` now; resolves once the driver took it on its credit, `false` once
   * it has ended.
   */
  frame(socket: number, message: string): Promise<boolean>;
  /** The reconnect clock fired. */
  retry(): void;
}

export interface RemoteIdentity {
  identity: UserIdentity | null;
  identityKey?: string;
  contractId: string;
}

/**
 * A row a remote turn changed: the whole row when `fields` is empty, else only those
 * collaborative fields of it, which moves none of its index keys.
 */
export interface ChangedRow {
  table: string;
  id: string;
  fields: string[];
}

/** One thing the actor's turns did that the runtime acts on, in the order they did it. */
export type RemoteTickEvent =
  | { kind: "row"; row: ChangedRow }
  | { kind: "result"; key: string }
  | { kind: "refusal"; refusal: RemoteQueryRefusal }
  | { kind: "revision"; reroot: RemoteReroot }
  | { kind: "settlement"; settlement: RemoteMutationSettlement }
  | { kind: "diagnostic"; error: string }
  | { kind: "pushError"; cause: string };

/**
 * What the actor's turns did since the host last heard: their events in order, their counters
 * added, and the state they carry (connectivity, pending work, the latest turn's diagnostics)
 * current.
 */
export interface RemoteTick {
  events: RemoteTickEvent[];
  connected?: boolean;
  rowsApplied: number;
  pullAttempted: number;
  pullChangesApplied: number;
  pullSnapshots: number;
  pushAccepted: number;
  pushAttempted: number;
  pushRebases: number;
  received: number;
  reconnected: boolean;
  pushed: number;
  pushFailed: number;
  sent: number;
  storeJobs: number;
  /** Longest hosted push round trip settled this tick. */
  pushHostedMsMax: number;
  /** Completions the driver dropped as stale since it opened. */
  stale: number;
  /** The diagnostics the latest turn reported: the connection is held in error while not zero. */
  pullDiagnostics: number;
  pending?: RemotePending;
  /** Rows the actor wrote this tick; the local store's caches are stale by that much. */
  storeWrites?: number;
}

export interface RemotePending {
  inflight: number;
  mutations: number;
  refused: number;
  scope: number;
  settlements: number;
  uploads: number;
}

export interface RemoteQueryRefusal {
  resultCacheKey: string;
  message?: string;
  /** The Embedded code and refusal the deployment refused the query's page with, when typed. */
  code?: string;
  refusal?: string;
  /** The `ConvexError` data the application's handler threw, when it threw one. */
  data?: ConvexValue;
}

export interface RemoteReroot {
  table: string;
  id: string;
  revId: string;
}

export interface RemoteMutationCause {
  code?: string;
  message: string;
}

export type RemoteMutationSettlement =
  | {
      mutationId: string;
      functionName: string;
      outcome: "applied";
      retainedRevisions: RemoteReroot[];
      /** Milliseconds between dispatching the push and observing its verdict. */
      hostedMs?: number;
      /** The rows the deployment's answer carried, each as its run left it. */
      rows?: number;
    }
  | {
      mutationId: string;
      functionName: string;
      outcome: "rejected";
      code: "EMBEDDED_REJECTED" | "EMBEDDED_REPLAY_RECLAIMED";
      cause?: RemoteMutationCause;
      retainedRevisions: RemoteReroot[];
      /** Milliseconds between dispatching the push and observing its verdict. */
      hostedMs?: number;
      /** The rows the deployment's answer carried, each as its run left it. */
      rows?: number;
    }
  | {
      mutationId: string;
      functionName: string;
      outcome: "rejected";
      /** The field refused the append; `refusal` says why, and nothing else does. */
      code: "EMBEDDED_INADMISSIBLE";
      refusal: AdmissionCode;
      cause?: RemoteMutationCause;
      retainedRevisions: RemoteReroot[];
      /** Milliseconds between dispatching the push and observing its verdict. */
      hostedMs?: number;
      /** The rows the deployment's answer carried, each as its run left it. */
      rows?: number;
    };

export interface RemoteStartOptions {
  /** The token provider the session authenticates with. */
  provider?: number;
  convexClientHeader?: string;
  moduleGraphHash: string;
  notify?: (tick: RemoteTick) => void;
  contractId: string;
  schemaHash: string;
  transport?: RemoteTransportHost;
  url: string;
}

/**
 * The driver's effects as a host performs them: its socket, numbered by the driver so an event of
 * one it let go is told from its successor's; its transfers; and the reconnect clock.
 */
export interface RemoteTransportHost {
  close(args: { socket: number }): Promise<void>;
  connect(args: { socket: number; url: string; convexClientHeader: string }): Promise<void>;
  send(args: { socket: number; message: string }): Promise<void>;
  /**
   * A wait on the reconnect clock began: arm Convex's reconnect backoff, unless it is armed, and
   * answer `retry` on the ingress when it fires.
   */
  backoff(): void;
  /** Everything that failed has succeeded since the clock last fired: its failures start over. */
  synced(): void;
  /**
   * POSTs the `size` bytes the POST `op` sends, read a chunk at a time, to `uploadUrl`, answering
   * the response's status and body. The socket's loss never ends it: only its answer does.
   */
  upload(args: {
    op: number;
    size: number;
    contentType?: string;
    uploadUrl: string;
  }): Promise<{ status: number; body: string }>;
  /**
   * Appends the body of the file the deployment answered `url` for to the stage the read `op`
   * fills, in appends of at most `chunk` bytes; answers the status.
   */
  download(args: { op: number; url: string; chunk: number }): Promise<number>;
}

export interface ClockSurface {
  read(): number;
  /**
   * The newest commit timestamp the store has allocated or seen the deployment answer at, in
   * nanoseconds: every row it holds carries a `db.vars.commitTs` at or below it, and every later
   * commit allocates one past it.
   */
  commit: { read(): bigint };
}
