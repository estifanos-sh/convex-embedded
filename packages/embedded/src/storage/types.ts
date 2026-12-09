import type { UserIdentity } from "convex/server";
import type { ValidatorJSON, Value as ConvexValue } from "convex/values";

import type { AdmissionCode } from "../lib/refusal";
import type { EmbeddedMergeMeta } from "../schema/meta";
import type {
  CallRequest,
  CoreAnswer,
  Logged,
  PackFile,
  ReadCounts,
  Span,
  Stand,
  Status,
  Transfer,
  WatchChange,
  WatchEdit,
} from "./call";
import type { Transition } from "../lib/transition";
import type { Publish, Taken, Urls } from "../../../../docs/spec/queries/watches.yaml";
import type { Answered as Settled } from "../../../../docs/spec/mutations/settlement.yaml";
import type { Emitted } from "../../../../docs/spec/sync/status.yaml";
import type { Drained } from "../../../../docs/spec/storage/close.md";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type { Answered } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Paused } from "../../../../docs/spec/sync/status.yaml";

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

export type ColValue = ConvexValue | undefined | PendingCommitTs;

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

/** A sealed field: the field naming its audience row, that row's table, and its plaintext's
 * validator as `ValidatorJSON` text. */
export interface SealedFieldDef {
  field: string;
  audience: string;
  table: string;
  validator: string;
}

/**
 * A membership table's `e.readers` or `e.sealers` field, its audience field and that field's
 * table; `sealer` for `e.sealers`.
 */
export interface ReadersDef {
  field: string;
  audience: string;
  table: string;
  verified: boolean;
  sealer: boolean;
}

export interface TableDef {
  name: string;
  placement: "replicated" | "device";
  columns: ColumnDef[];
  mergeFields?: MergeFieldDef[];
  sealedFields?: SealedFieldDef[];
  readers?: ReadersDef;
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

export type Bound =
  | { kind: "eq"; value: ColValue }
  | {
      kind: "range";
      lower?: ColValue;
      lowerInclusive?: boolean;
      upper?: ColValue;
      upperInclusive?: boolean;
    };

export interface ReadSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
  order: "asc" | "desc";
  pageSize?: number;
  /** The key past which the page starts: a prior page's `next`, or a key of the read's order. */
  resumeAfterKey?: ColValue[];
}

export interface DocPage {
  docs: StoredDoc[];
  /** The key past which the next page starts, when more rows follow. */
  next: ColValue[] | null;
  /** What holding the page costs, when its decoder froze it; a page holding binary has none. */
  cost?: number;
}

type IdMappingBase = {
  table: string;
  localId: string;
  createdTime: number;
  updatedTime: number;
};

export type IdMap = IdMappingBase &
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
  state: "unclaimed" | "claimed";
  createdTime: number;
  updatedTime: number;
}

export type ScheduledState = "pending" | "inProgress" | "complete" | "canceled" | "failed";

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

export interface DocSurface {
  /**
   * The rows of `table` that `ids` names, one answer for each id in its order (`undefined` where
   * no row holds it), read from one snapshot.
   */
  read(table: string, ids: readonly string[]): Promise<readonly (StoredDoc | undefined)[]>;
  /** What the core's reads have cost so far: plain integers (`crates/kernel/src/reads.rs`). */
  counts(): Promise<ReadCounts>;
  page: { read(spec: ReadSpec): Promise<DocPage> };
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
  read(table: string, localId: string): Promise<IdMap | undefined>;
  /** Whether a held upload or an unsettled local write may still map `localId`. */
  pending(table: string, localId: string): Promise<boolean>;
  /** Up to `limit` of `table`'s mappings past the local id `after`, by local id. */
  page: { read(table: string, after: string | null, limit: number): Promise<IdMap[]> };
}

export interface FileSurface {
  /**
   * Opens a stage to stream a file's bytes into by the transfer answered, first spending the
   * upload URL `url` names, which must have been minted in the partition the store stands in.
   */
  stage(url?: string): Promise<Transfer>;
  /** Publishes the stage the transfer `op` names as the file `input` names, answering its metadata. */
  write(op: number, input: FileStoreInput): Promise<FileMetadata>;
  /**
   * A transfer to read the bytes of the file `storageId` names, a sealed file's opened under the
   * content type it answers, or `undefined` when the store holds none.
   */
  open(storageId: string): Promise<Transfer | undefined>;
  /** Lets go of the transfer `op`: a stage not written is dropped. */
  release(op: number): void;
  read(storageId: string): Promise<FileMetadata | undefined>;
  /** The metadata of each of `storageIds`, in order, read in one call. */
  readMany(storageIds: readonly string[]): Promise<(FileMetadata | undefined)[]>;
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
}

/**
 * The scheduler (`crates/kernel/src/schedule.rs`): the core leases the next due job in the
 * partition the store stands in and runs it in its own engine, one at a time; the host arms the
 * wake of the next job's time from the core's `Idle` step.
 */
export interface ScheduleSurface {
  /**
   * The core runs scheduled jobs; with `local`, of device-only functions alone, for a replicating
   * device runs no other.
   */
  run(local: boolean): void;
  /** The jobs `walk` reads. */
  read(walk: Walk): Promise<ScheduledJob[]>;
}

export interface RemoteSurface {
  /**
   * Replicates with the deployment `options` name, answered once the core took them. The core
   * attaches, reads the identity the deployment accepts and pulls, and starts its client again
   * after a failure, after the store moved partition, and under options that differ.
   */
  start(options: RemoteStartOptions): Promise<void>;
  /** Ends replication, answered once the client has ended. */
  close(): Promise<void>;
  /** Where replication stands, each time it moves. */
  reported(listener: (status: Status) => void): () => void;
  /** What each replication turn did. */
  turned(listener: (tick: RemoteTick) => void): () => void;
  /**
   * The host's network went up or down. Up ends every wait on the reconnect clock at once, as
   * Convex's client reconnects on the browser's `online` event; down lets go of the socket and
   * holds a start until it comes up.
   */
  network(online: boolean): Promise<void>;
}

/**
 * One answer the core released to the subscribers of a watch, the same record for each of them:
 * whole or as edits; neither while it loads.
 */
export interface Released {
  readonly answer: CoreAnswer | undefined;
  readonly edits: readonly WatchEdit[] | undefined;
  readonly puts: Uint8Array | undefined;
  /** The subscribers the host hands it to, each handed it once, delivered or closed. */
  readonly recipients: number;
  /** Every one of them reads its edits alone, keeping no answer ({@link WatchHandler}). */
  readonly patched: boolean;
  /** The turn it was published in, whose end its subscribers hear it at. */
  readonly transition: Transition;
  /** {@link Urls} */
  readonly owed: number | undefined;
}

/** What a watch's subscriber asks of its host when the core released an answer to it. */
export interface WatchHandler {
  /**
   * Hands the subscriber the answer `released`. One the host delivers asynchronously answers a
   * promise that ends once it has been delivered, which every settlement released after it
   * waits for.
   */
  publish(released: Released): Promise<void> | undefined;
  /** It reads an answer handed with its edits as the edits alone. */
  readonly patched: boolean;
  /** The core ended under its host: the subscriber is answered `error`, after every answer before it. */
  end(error: Error): void;
}

/**
 * The watched queries the core keeps: which commit reaches which watch, which watch owes a run,
 * what each answers, and the order the answers to a commit leave in ({@link Settled},
 * {@link Publish}).
 */
export interface WatchSurface {
  /**
   * Subscribes `handler` to the watch of the query `request`, which reads as the identity token
   * provider `provider` names (none for the store's own): the core shares one watch among every
   * subscriber of the pair, runs it once for all of them and releases each answer to them in
   * commit order. While the store replicates, a watch answers online from the deployment's copy
   * of what it reads while any of its subscribers is `hosted`.
   */
  open(handler: WatchHandler, provider: number, request: CallRequest, hosted: boolean): number;
  close(watch: number): void;
  /** The subscriber `watch` holds no answer to land edits over: the core hands it one whole. */
  unheld(watch: number): void;
  /** {@link Urls} */
  shown(watch: number, owed: number): void;
  /** {@link Urls} */
  leased(listener: (held: readonly string[], released: readonly string[]) => void): () => void;
  /**
   * Reports what a change the host made to the store reached. Resolves with the commit sequence
   * once every watch it reached has published its answer, never before.
   */
  commit(change: WatchChange): Promise<number>;
}

/**
 * The application's calls the core runs ({@link Drained}, {@link Answered}): each waits until the
 * store stands where its `stand` says, and is answered once its handler ended. A call after the
 * store began to close rejects `EMBEDDED_STORE_ENDED`; one that needs a partition the store is
 * not in answers `left`. `signal` ends a call that has not begun.
 */
export interface CallSurface {
  /**
   * `told` hears the call's answer and the transition of the turn that tells it, as it is told
   * ({@link Device}); `taken` hears the transition of a turn that took the call, after its
   * publications ({@link Taken}).
   */
  call(
    request: CallRequest,
    signal?: AbortSignal,
    told?: (answer: CoreAnswer, transition: Transition) => void,
    taken?: (transition: Transition) => void,
  ): Promise<CoreAnswer>;
  /**
   * The landing of the last answers this host's own client was handed, which its mutations name
   * ({@link Device}).
   */
  handed: number | undefined;
  /** Where the store stands now, as `stand` needs it. */
  stood(stand: Stand): Promise<Grant & { serves: boolean }>;
  /** Told the partition the store moved to, ahead of the work that waits behind the move. */
  entered(listener: (key: string) => void): () => void;
  /** Told each failure of the core's own work, by the span it is traced under. */
  faulted(listener: (span: string, error: string) => void): () => void;
  /** {@link Emitted} */
  spanned(listener: (span: Span) => void): () => void;
  /** Told the console output of each deployment answer, with the provider whose call it answers. */
  logged(listener: (provider: number | undefined, logged: Logged) => void): () => void;
  /** Told once the core ends under its host: a turn threw, or the module under it trapped. */
  ended(listener: (error: Error) => void): () => void;
}

/**
 * Where the application's pack stands for the core to install it: its manifest `root`, the
 * `files` a development server serves, which the core places beside it first (none once the host
 * placed every file), on Node and Bun the package's `icu` data file, mapped as the pack's ICU
 * section, and the public `key` the application's build wrote into its code, which the core
 * verifies the manifest under before any of the pack runs.
 */
export interface Placed {
  root: string;
  files: PackFile[];
  icu?: string;
  key?: string;
}

/** The application's functions in the core. */
export interface FunctionsSurface {
  /**
   * Installs the application's pack, whose manifest is `root`, beside the sections it names: the
   * QuickJS bytecode the core runs every handler from. The store is set up for the schema the pack
   * holds first, migrated to it when it changed.
   */
  install(pack: Placed): Promise<void>;
  /** Calls `listener` with each unit of a migration an install runs: its phase, and what it moved. */
  migrated(listener: (phase: string, records: number) => void): () => void;
  /** Every function of the pack: its name, kind and placement. */
  read(): Promise<unknown[]>;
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

export interface RemoteTransportIngress {
  closed(socket: number, reason: string, code?: number): void;
  /**
   * Queues a frame of `socket` now; resolves `undefined` once the driver took it on its credit, or
   * the reason it never will once it has ended.
   */
  frame(socket: number, message: string): Promise<string | undefined>;
}

/** One thing the driver's turns did that the runtime acts on, in the order they did it. */
export type RemoteTickEvent =
  | { kind: "result"; key: string }
  | { kind: "refusal"; refusal: RemoteQueryRefusal }
  | { kind: "revision"; reroot: RemoteReroot }
  | { kind: "settlement"; settlement: RemoteMutationSettlement }
  | { kind: "diagnostic"; cause: RemoteMutationCause }
  | { kind: "pushError"; cause: string };

/**
 * What a replication turn did, for the trace: its events in order, its counters, and what it left
 * pending.
 */
export interface RemoteTick {
  /** The tables the turn changed, a revision's included, each once. */
  tables: string[];
  /** The rows the turn changed. */
  rowsChanged: number;
  events: RemoteTickEvent[];
  rowsApplied: number;
  pullAttempted: number;
  pullChangesApplied: number;
  pullSnapshots: number;
  pushAccepted: number;
  pushAttempted: number;
  pushRebases: number;
  received: number;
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
  pending?: RemoteWork;
}

export interface RemoteWork {
  inflight: number;
  mutations: number;
  refused: number;
  scope: number;
  settlements: number;
  uploads: number;
  /**
   * What the session waits on to sign in ({@link Paused}): `token` while a token it asked of the
   * page holding it is unanswered, `identity` while the deployment has yet to answer whom that
   * token names, `null` otherwise.
   */
  paused: "token" | "identity" | null;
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
  convexClientHeader?: string;
  moduleGraphHash: string;
  contractId: string;
  schemaHash: string;
  transport?: RemoteTransportHost;
  url: string;
}

/**
 * The driver's effects as a host performs them: its socket, numbered by the driver so an event of
 * one it let go is told from its successor's, and its transfers. Its clocks are the core's.
 */
export interface RemoteTransportHost {
  close(args: { socket: number }): Promise<void>;
  connect(args: { socket: number; url: string; convexClientHeader: string }): Promise<void>;
  send(args: { socket: number; message: string }): Promise<void>;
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
   * fills, each piece as it arrives; answers the status.
   */
  download(args: { op: number; url: string; chunk: number }): Promise<number>;
  /** Stops the download `op`, which still answers. */
  cancel(args: { op: number }): void;
}
