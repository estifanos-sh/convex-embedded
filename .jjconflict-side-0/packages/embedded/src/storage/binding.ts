import type { UserIdentity } from "convex/server";

import type { CandidateStep, StoreSetupCandidate } from "./setup";
import type { BindingDispositionWrite, NativeBinding } from "./native";
import type {
  BlobSurface,
  ClockSurface,
  CommitOptions,
  CommitResult,
  DocSurface,
  FileSurface,
  IdSurface,
  LedgerSurface,
  LocalSurface,
  MergeSurface,
  MutationSurface,
  RemoteSurface,
  ResultSurface,
  RuntimeStorageCapabilities,
  ScheduleSurface,
  StoreSchema,
  UploadSurface,
  WalSurface,
  WriteBatch,
} from "./types";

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
  disposition: { write(write: BindingDispositionWrite): Promise<void> };
}

export interface OriginSurface {
  page: {
    read(generation: number, cursorJson: string | undefined, pageSize: number): Promise<string>;
  };
}

export interface LeaderSurface {
  fence: { write(): Promise<string> };
}

type Leaf = Promise<unknown> | number | boolean | string | void;

type Paths<T, P extends string = ""> = {
  [K in keyof T & string]: NonNullable<T[K]> extends (...args: never[]) => infer R
    ? R extends Leaf
      ? `${P}${K}`
      : Paths<R, `${P}${K}.`>
    : Paths<T[K], `${P}${K}.`>;
}[keyof T & string];

/**
 * Every operation of the artifact table as its dotted receiver path: what a transport boundary
 * carries as `invoke(path, args)`. The nested port above is composed over this table once.
 */
export type StorePath = Paths<NativeBinding>;

/** The port the runtime consumes: the store plus what only a local process holds. */
export interface StorageBackend extends StoreBinding {
  readonly capabilities: RuntimeStorageCapabilities;
}
