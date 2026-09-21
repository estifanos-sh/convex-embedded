import type { UserIdentity } from "convex/server";

import type { ReadCacheStats } from "./cache";
import type { CandidateStep, CandidateSurface } from "./candidate";
import type { StoreSetupCandidate } from "./migrations";
import type {
  BlobSurface,
  ClockSurface,
  CommitOptions,
  CommitResult,
  DirtyHeadDebug,
  DocSurface,
  FileSurface,
  IdSurface,
  KeySurface,
  LedgerSurface,
  LocalSurface,
  MergeSurface,
  MutationSurface,
  RemoteDocDebug,
  RemoteSurface,
  ResultSurface,
  RuntimeStorageCapabilities,
  ScheduleSurface,
  StoreSchema,
  UploadSurface,
  WalSurface,
  WriteBatch,
} from "./types";

export type { ReadCacheStats } from "./cache";

/**
 * The storage port: one receiver tree every artifact adapts to. Nouns are receivers, verbs are
 * the lexicon's storage verbs, and a field travels as one `FieldRef`.
 */
export interface StoreBinding {
  setup(schema: StoreSchema): Promise<void>;
  commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult>;
  clear(): Promise<void>;
  close(): Promise<void>;
  readonly clock: ClockSurface;
  readonly identity: IdentitySurface;
  readonly migration: MigrationSurface;
  readonly origin: OriginSurface;
  readonly mutation: MutationSurface;
  readonly doc: Required<DocSurface>;
  readonly local: LocalSurface;
  readonly key: KeySurface;
  readonly merge: MergeSurface;
  readonly ledger: LedgerSurface;
  readonly wal: WalSurface;
  readonly blob: BlobSurface;
  readonly result: ResultSurface;
  readonly id: IdSurface;
  readonly file: FileSurface;
  readonly upload: UploadSurface;
  readonly schedule: ScheduleSurface;
  readonly remote: RemoteSurface;
  readonly leader: LeaderSurface;
  readonly debug: DebugSurface;
}

export interface IdentitySurface {
  read(): Promise<{ identity: UserIdentity | null; identityKey: string }>;
  write(identityKey: string): Promise<void>;
}

export interface MigrationSurface {
  prepare(schema: StoreSchema): Promise<StoreSetupCandidate>;
  copy(generation: number): Promise<CandidateStep>;
  bind(schema: StoreSchema, generation: number): Promise<void>;
  materialize(generation: number): Promise<CandidateStep>;
  unbind(): Promise<void>;
  complete(generation: number): Promise<void>;
  finalize(schema: StoreSchema, generation: number): Promise<void>;
  cutover(schema: StoreSchema, generation: number): Promise<void>;
  delete(generation: number): Promise<CandidateStep>;
  policy: {
    read(generation: number): Promise<string>;
    write(generation: number, policyJson: string): Promise<boolean>;
  };
  disposition: {
    write(
      generation: number,
      identityKey: string,
      kind: number,
      recordKey: Uint8Array,
      migrationId: string,
      reason: string,
      discard: boolean,
    ): Promise<void>;
  };
}

export interface OriginSurface {
  page: {
    read(generation: number, cursorJson: string | undefined, pageSize: number): Promise<string>;
  };
}

export interface LeaderSurface {
  fence: { write(): Promise<string> };
}

export interface DebugSurface {
  heads: { read(): Promise<DirtyHeadDebug[]> };
  doc: { read(table: string, localId: string): Promise<RemoteDocDebug | undefined> };
  cursor: { read(subscription: string): Promise<string | undefined> };
  member: {
    read(subscription: string): Promise<Array<{ serverDocumentId: string; table: string }>>;
  };
}

type Leaf = Promise<unknown> | number | boolean | string | void;

type Paths<T, P extends string = ""> = {
  [K in keyof T & string]: T[K] extends (...args: never[]) => infer R
    ? R extends Leaf
      ? `${P}${K}`
      : Paths<R, `${P}${K}.`>
    : Paths<T[K], `${P}${K}.`>;
}[keyof T & string];

/** Every operation of the port as its dotted receiver path: what a transport boundary carries. */
export type StorePath = Paths<StoreBinding>;

/** The port the runtime consumes: the store plus what only a local process holds. */
export interface StorageBackend extends StoreBinding {
  readonly capabilities: RuntimeStorageCapabilities;
  readonly candidate?: CandidateSurface;
  readCacheStats(): ReadCacheStats;
}
