import type { UserIdentity } from "convex/server";

import type { CandidateStep, StoreSetupCandidate } from "./setup";
import type {
  DispositionWrite,
  OriginCursor,
  OriginPage,
  QueuePolicy,
  QueuePolicyState,
} from "./call";
import type {
  BlobSurface,
  ClockSurface,
  CommitOptions,
  CommitResult,
  DocSurface,
  FileSurface,
  IdSurface,
  MergeSurface,
  MutationSurface,
  RemoteSurface,
  ResultSurface,
  ScheduleSurface,
  StoreSchema,
  UploadSurface,
  WalSurface,
  GateSurface,
  MaintenanceSurface,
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
  readonly doc: DocSurface;
  readonly merge: MergeSurface;
  readonly wal: WalSurface;
  readonly gate: GateSurface;
  readonly maintenance: MaintenanceSurface;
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
  finalize(schema: StoreSchema, generation: number): Promise<void>;
  cutover(schema: StoreSchema, generation: number): Promise<void>;
  delete(generation: number): Promise<CandidateStep>;
  policy: {
    read(generation: number): Promise<QueuePolicyState>;
    write(generation: number, policy: QueuePolicy): Promise<boolean>;
  };
  disposition: { write(write: DispositionWrite): Promise<void> };
}

export interface OriginSurface {
  page: {
    read(
      generation: number,
      cursor: OriginCursor | undefined,
      pageSize: number,
    ): Promise<OriginPage>;
  };
}

export interface LeaderSurface {
  /** Writes the next leader fence, past `floor` when the stored one is not. */
  fence: { write(floor: string | undefined): Promise<string> };
}
