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
  AuthSource,
  BlobSurface,
  CallSurface,
  ClockSurface,
  DeploymentSurface,
  DocSurface,
  FileSurface,
  FunctionsSurface,
  IdSurface,
  MutationSurface,
  RemoteSurface,
  ResultSurface,
  FieldSurface,
  ScheduleSurface,
  StoreSchema,
  TransferSurface,
  UploadSurface,
  WatchSurface,
} from "./types";

/**
 * The storage port: one receiver tree every artifact adapts to. Nouns are receivers, verbs are
 * the lexicon's storage verbs.
 */
export interface StoreBinding {
  setup(schema: StoreSchema): Promise<void>;
  /** Deletes the active partition's data. */
  clear(): Promise<void>;
  /** Answers once every commit before it is synced. */
  flush(): Promise<void>;
  close(): Promise<void>;
  readonly clock: ClockSurface;
  readonly deployment: DeploymentSurface;
  readonly identity: IdentitySurface;
  readonly migration: MigrationSurface;
  readonly origin: OriginSurface;
  readonly mutation: MutationSurface;
  readonly doc: DocSurface;
  readonly blob: BlobSurface;
  readonly result: ResultSurface;
  readonly field: FieldSurface;
  readonly id: IdSurface;
  readonly file: FileSurface;
  readonly upload: UploadSurface;
  readonly transfer: TransferSurface;
  readonly schedule: ScheduleSurface;
  readonly remote: RemoteSurface;
  readonly watch: WatchSurface;
  readonly calls: CallSurface;
  readonly functions: FunctionsSurface;
  readonly leader: LeaderSurface;
}

export interface IdentitySurface {
  read(): Promise<{ identity: UserIdentity | null; identityKey: string }>;
  /**
   * Installs the token provider numbered `provider`, which replaces `replaces`: the core reads its
   * token, admits the identity it names and reports it through `source.change`. A provider with
   * no source is Convex's `clearAuth`: the application runs signed out. `hosted`: a deployment
   * can accept an identity the store does not hold.
   */
  install(
    provider: number,
    source: AuthSource | undefined,
    replaces: number | undefined,
    hosted: boolean,
  ): void;
  /** Drops the provider numbered `provider`, whose page is gone. */
  retire(provider: number): void;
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
