import type { UserIdentity } from "convex/server";

import type { Carried, Fate } from "./call";
import type {
  AuthSource,
  BlobSurface,
  CallSurface,
  DocSurface,
  FileSurface,
  FunctionsSurface,
  IdSurface,
  RemoteSurface,
  FieldSurface,
  ScheduleSurface,
  TransferSurface,
  UploadSurface,
  WatchSurface,
} from "./types";
import type { Judge } from "../../../../docs/spec/runtime/tabs.yaml";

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
  readonly scope: ScopeSurface;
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

/**
 * The workers of the store's scope, as its leader's core judges them ({@link Judge}): the
 * host carries each worker's frames and tells the core what it observes; the core decides.
 */
export interface ScopeSurface {
  /** Writes the next fence of the store's leader `leader`, past `floor`, which opens its term. */
  fence: { write(floor: string | undefined, leader: string): Promise<string> };
  /**
   * `worker` attaches to the term carrying `carried`, every request it has not settled: answers
   * its provider and each request's fate, in order.
   */
  attach(worker: string, attach: Attach): Promise<{ provider: number; fates: Fate[] }>;
  /** `worker` handed its page these mutations' answers. */
  ack(worker: string, mutationIds: readonly string[]): void;
  /** `worker` ended, after every request it made. */
  gone(worker: string, provider: number | undefined): void;
  /** The leader heard the term `fence` of `leader`. */
  heard(fence: string, leader: string): void;
  /** Calls `listener` with each worker whose end the core asks to be told. */
  attended(listener: (worker: string) => void): () => void;
  /** Calls `listener` once a newer term or a second leader superseded this one. */
  deposed(listener: (error: Error) => void): () => void;
}

/** What a worker carries to the term it attaches to. */
export interface Attach {
  hosted: boolean;
  /** The leader's own worker. */
  local: boolean;
  /** Its provider held the replication session before. */
  held: boolean;
  /** Its last term ended by a reset. */
  reset: boolean;
  carried: Carried[];
}
