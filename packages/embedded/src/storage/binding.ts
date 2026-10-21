import type { UserIdentity } from "convex/server";

import type {
  AuthSource,
  BlobSurface,
  CallSurface,
  DocSurface,
  FileSurface,
  FunctionsSurface,
  IdSurface,
  MutationSurface,
  RemoteSurface,
  FieldSurface,
  ScheduleSurface,
  TransferSurface,
  UploadSurface,
  WatchSurface,
} from "./types";

/**
 * The storage port: one receiver tree every artifact adapts to. Nouns are receivers, verbs are
 * the lexicon's storage verbs.
 */
export interface StoreBinding {
  /** Deletes the active partition's data. */
  clear(): Promise<void>;
  /** Answers once every commit before it is synced. */
  flush(): Promise<void>;
  close(): Promise<void>;
  readonly identity: IdentitySurface;
  readonly mutation: MutationSurface;
  readonly doc: DocSurface;
  readonly blob: BlobSurface;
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
   * A client of the store arrived: the number the core gives its provider, which its calls and
   * watches are made as. `hosted`: it replicates, so a deployment can accept an identity the
   * store does not hold.
   */
  arrive(hosted: boolean): Promise<number>;
  /**
   * Sets the token source of `provider` (Convex's `setAuth`, or `clearAuth` with none): the core
   * reads its token, admits the identity it names and reports it through `source.change`.
   * `fresh`: the application set it now, or the client held the replication session before its
   * leader or worker was replaced. Answered once the core took it.
   */
  set(provider: number, source: AuthSource | undefined, fresh: boolean): Promise<void>;
  /** Drops the provider of a client that left. */
  retire(provider: number): void;
  /** Calls `listener` with the provider the replication session takes its tokens from. */
  held(listener: (provider: number | undefined) => void): () => void;
}

export interface LeaderSurface {
  /** Writes the next leader fence, past `floor` when the stored one is not. */
  fence: { write(floor: string | undefined): Promise<string> };
}
