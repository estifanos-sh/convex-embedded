import type { UserIdentity } from "convex/server";
import type { ValidatorJSON, Value as ConvexValue } from "convex/values";

import type { AdmissionCode } from "../lib/refusal";
import type { EmbeddedMergeMeta } from "../schema/meta";
import type {
  CallRequest,
  CoreAnswer,
  Failure,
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
import type { Signed } from "../../../../docs/spec/runtime/client.yaml";
import type {
  Fan,
  Publish,
  RefusalCodes,
  Taken,
  Thrown,
  Unheld,
  Urls,
} from "../../../../docs/spec/queries/watches.yaml";
import type { Refetch } from "../../../../docs/spec/sync/auth/switch.yaml";
import type { Emitted, Paused } from "../../../../docs/spec/sync/status.yaml";
import type { Admitted } from "../../../../docs/spec/runtime/kernel.yaml";
import type { Drained } from "../../../../docs/spec/storage/close.md";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type { Answered } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type {
  Audiences,
  Call,
  Commit,
  Download,
  Files,
  Install,
  Moved,
  Providers,
  Reads,
  Replication,
  Scheduler,
  Socket,
  Ticks,
  Trace,
  Upload,
  Watch,
} from "../../../../docs/spec/runtime/calls.yaml";
import type { Answer } from "../../../../docs/spec/files/upload.yaml";
import type {
  Chunked,
  Crossed,
  Ended,
  Performed,
  Reused,
  Sockets,
} from "../../../../docs/spec/runtime/port.yaml";
import type { Answered as Settled } from "../../../../docs/spec/mutations/settlement.yaml";
import type { Network } from "../../../../docs/spec/sync/driver.yaml";
import type { Local } from "../../../../docs/spec/files/reads.yaml";
import type { Defined } from "../../../../docs/spec/search/vector.yaml";
import type { Scope } from "../../../../docs/spec/mutations/revisions.yaml";

export interface PendingCommitTs {
  readonly kind: "commitTs";
}

export const PENDING_COMMIT_TS: PendingCommitTs = Object.freeze({ kind: "commitTs" });

/** {@link Crossed} */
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

/** {@link Audiences} */
export interface SealedFieldDef {
  field: string;
  audience: string;
  table: string;
  validator: string;
}

/** {@link Audiences} */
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
  /** {@link Audience} */
  keyed?: { field: string; keyed: string | number | boolean };
  /** {@link Audiences} */
  audience?: { field: string; table: string };
  /** {@link Scope} */
  scope?: string;
  document?: ValidatorJSON;
  indexes: IndexDef[];
  /** {@link Crossed} */
  searchIndexes?: IndexDef[];
  /** {@link Defined} */
  vectorIndexes?: VectorIndexDef[];
}

/** {@link Defined} */
export interface VectorIndexDef {
  name: string;
  field: string;
  dimensions: number;
  filters: string[];
  staged: boolean;
}

export interface StoreSchema {
  hash: string;
  tables: TableDef[];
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

export interface ReadSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
  order: "asc" | "desc";
  pageSize?: number;
  /** {@link Reads} */
  resumeAfterKey?: ColValue[];
}

export interface DocPage {
  docs: Record<string, unknown>[];
  /** {@link Reads} */
  next: ColValue[] | null;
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
  url?: string;
  createdTime: number;
  updatedTime: number;
}

/** {@link Files} */
export interface FileStoreInput {
  storageId: string;
  contentType?: string;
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
  /** {@link Scheduler} */
  error?: string;
}

/** {@link Reads} */
export interface Walk {
  created: boolean;
  order: "asc" | "desc";
  time?: number;
  id?: string;
  limit: number;
}

export interface DocSurface {
  /** {@link Reads} */
  counts(): Promise<ReadCounts>;
  page: { read(spec: ReadSpec): Promise<DocPage> };
}

/** {@link Chunked} */
export type UploadBody = Blob | Uint8Array;

/** {@link Chunked} */
export interface BlobSurface {
  readonly url: BlobUrlSurface;
  /** {@link Chunked} */
  write(stage: Transfer, body: UploadBody): Promise<void>;
  /** {@link Chunked} */
  read(file: FileMetadata): Promise<Blob | undefined>;
}

/** {@link Reused} {@link Local} */
export interface BlobUrlSurface {
  /** {@link Reused} {@link Local} */
  write(file: FileMetadata): Promise<string | undefined>;
  /** {@link Reused} {@link Local} */
  delete(url: string): void;
}

export interface IdSurface {
  read(table: string, localId: string): Promise<IdMap | undefined>;
  /** {@link Files} */
  pending(table: string, localId: string): Promise<boolean>;
  /** {@link Files} */
  page: { read(table: string, after: string | null, limit: number): Promise<IdMap[]> };
}

export interface FileSurface {
  /** {@link Files} */
  stage(url?: string): Promise<Transfer>;
  /** {@link Files} */
  write(op: number, input: FileStoreInput): Promise<FileMetadata>;
  /** {@link Files} */
  open(storageId: string): Promise<Transfer | undefined>;
  /** {@link Files} */
  release(op: number): void;
  read(storageId: string): Promise<FileMetadata | undefined>;
  /** {@link Files} */
  readMany(storageIds: readonly string[]): Promise<(FileMetadata | undefined)[]>;
}

/** {@link Files} */
export interface TransferSurface {
  /** {@link Files} */
  chunk(op: number, index: number): Promise<Uint8Array | undefined>;
  /** {@link Files} */
  append(op: number, piece: Uint8Array): Promise<void>;
}

export interface UploadSurface {
  /** {@link Files} */
  read(after: string | null, limit: number): Promise<PendingUpload[]>;
}

/** {@link Scheduler} */
export interface ScheduleSurface {
  /** {@link Scheduler} */
  run(local: boolean): void;
  /** {@link Scheduler} */
  read(walk: Walk): Promise<ScheduledJob[]>;
}

export interface RemoteSurface {
  /** {@link Replication} */
  start(options: RemoteStartOptions): Promise<void>;
  /** {@link Replication} */
  close(): Promise<void>;
  /** {@link Replication} */
  reported(listener: (status: Status) => void): () => void;
  /** {@link Replication} */
  turned(listener: (tick: RemoteTick) => void): () => void;
  /** {@link Replication} {@link Network} */
  network(online: boolean): Promise<void>;
}

/** {@link Publish} {@link Performed} */
export interface Released {
  readonly answer: CoreAnswer | undefined;
  readonly edits: readonly WatchEdit[] | undefined;
  readonly puts: Uint8Array | undefined;
  /** {@link Publish} {@link Performed} */
  readonly recipients: number;
  /** {@link Publish} {@link Performed} */
  readonly patched: boolean;
  /** {@link Publish} {@link Performed} */
  readonly transition: Transition;
  /** {@link Urls} */
  readonly owed: number | undefined;
}

/** {@link Publish} {@link Performed} */
export interface WatchHandler {
  /** {@link Publish} {@link Performed} */
  publish(released: Released): Promise<void> | undefined;
  /** {@link Publish} {@link Performed} */
  readonly patched: boolean;
  /** {@link Publish} {@link Performed} */
  end(error: Error): void;
}

/** {@link Settled} {@link Publish} */
export interface WatchSurface {
  /** {@link Watch} {@link Fan} */
  open(handler: WatchHandler, provider: number, request: CallRequest, hosted: boolean): number;
  close(watch: number): void;
  /** {@link Unheld} */
  unheld(watch: number): void;
  /** {@link Urls} */
  shown(watch: number, owed: number): void;
  /** {@link Urls} */
  leased(listener: (held: readonly string[], released: readonly string[]) => void): () => void;
  /** {@link Commit} */
  commit(change: WatchChange): Promise<number>;
}

/** {@link Call} {@link Drained} {@link Answered} */
export interface CallSurface {
  /** {@link Device} {@link Taken} */
  call(
    request: CallRequest,
    signal?: AbortSignal,
    told?: (answer: CoreAnswer, transition: Transition) => void,
    taken?: (transition: Transition) => void,
  ): Promise<CoreAnswer>;
  /** {@link Device} */
  handed: number | undefined;
  /** {@link Call} */
  stood(stand: Stand): Promise<Grant & { serves: boolean }>;
  /** {@link Moved} */
  entered(listener: (key: string) => void): () => void;
  /** {@link Trace} */
  faulted(listener: (span: string, failure: Failure) => void): () => void;
  /** {@link Emitted} */
  spanned(listener: (span: Span) => void): () => void;
  /** {@link Performed} */
  logged(listener: (provider: number | undefined, logged: Logged) => void): () => void;
  /** {@link Ended} */
  ended(listener: (error: Error) => void): () => void;
}

/** {@link Install} */
export interface Placed {
  root: string;
  files: PackFile[];
  icu?: string;
  key?: string;
}

/** {@link Install} */
export interface FunctionsSurface {
  /** {@link Install} */
  install(pack: Placed): Promise<void>;
  /** {@link Install} */
  migrated(listener: (phase: string, records: number) => void): () => void;
  /** {@link Install} */
  read(): Promise<unknown[]>;
}

/** {@link Call} */
export interface Grant {
  moves: number;
  identity: UserIdentity | null;
}

/** {@link Providers} */
export interface AuthSource {
  token(forceRefreshToken: boolean): Promise<string | null>;
  /** {@link Signed} */
  take(token: string | null): void;
  /** {@link Admitted} {@link Paused} */
  change(authenticated: boolean, account: boolean): void;
}

export interface RemoteTransportIngress {
  closed(socket: number, reason: string, code?: number): void;
  /** {@link Sockets} */
  frame(socket: number, message: string): Promise<string | undefined>;
}

/** {@link Ticks} */
export type RemoteTickEvent =
  | { kind: "result"; key: string }
  | { kind: "refusal"; refusal: RemoteQueryRefusal }
  | { kind: "revision"; reroot: RemoteReroot; cause: string }
  | { kind: "settlement"; settlement: RemoteMutationSettlement }
  | { kind: "diagnostic"; cause: RemoteMutationCause }
  | { kind: "pushError"; cause: string };

/** {@link Ticks} */
export interface RemoteTick {
  /** {@link Ticks} */
  tables: string[];
  /** {@link Ticks} */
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
  /** {@link Ticks} */
  pushHostedMsMax: number;
  /** {@link Ticks} */
  stale: number;
  /** {@link Ticks} */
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
  /** {@link Paused} */
  paused: "token" | "identity" | null;
}

export interface RemoteQueryRefusal {
  resultCacheKey: string;
  message?: string;
  /** {@link Thrown} {@link RefusalCodes} */
  code?: string;
  refusal?: string;
  /** {@link Thrown} {@link RefusalCodes} */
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
      /** {@link Ticks} */
      hostedMs?: number;
      /** {@link Ticks} */
      rows?: number;
    }
  | {
      mutationId: string;
      functionName: string;
      outcome: "rejected";
      code: "EMBEDDED_REJECTED" | "EMBEDDED_REPLAY_RECLAIMED";
      cause?: RemoteMutationCause;
      retainedRevisions: RemoteReroot[];
      /** {@link Ticks} */
      hostedMs?: number;
      /** {@link Ticks} */
      rows?: number;
    }
  | {
      mutationId: string;
      functionName: string;
      outcome: "rejected";
      /** {@link Ticks} */
      code: "EMBEDDED_INADMISSIBLE";
      refusal: AdmissionCode;
      cause?: RemoteMutationCause;
      retainedRevisions: RemoteReroot[];
      /** {@link Ticks} */
      hostedMs?: number;
      /** {@link Ticks} */
      rows?: number;
    };

export interface RemoteStartOptions {
  /** {@link Refetch} */
  authRefreshTokenLeewaySeconds?: number | undefined;
  convexClientHeader?: string;
  moduleGraphHash: string;
  contractId: string;
  schemaHash: string;
  transport?: RemoteTransportHost;
  url: string;
}

/** {@link Socket} */
export interface RemoteTransportHost {
  close(args: { socket: number }): Promise<void>;
  connect(args: { socket: number; url: string; convexClientHeader: string }): Promise<void>;
  send(args: { socket: number; message: string }): Promise<void>;
  /** {@link Upload} {@link Answer} */
  upload(args: {
    op: number;
    size: number;
    contentType?: string;
    uploadUrl: string;
  }): Promise<{ status: number; body: string }>;
  /** {@link Download} */
  download(args: { op: number; url: string; chunk: number }): Promise<number>;
  /** {@link Download} */
  cancel(args: { op: number }): void;
}
