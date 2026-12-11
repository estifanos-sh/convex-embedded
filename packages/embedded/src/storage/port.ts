import type { Invite } from "./invite";
import type { UserIdentity } from "convex/server";

import type { Carried, Fate, KeysReport } from "./call";
import type {
  AuthSource,
  BlobSurface,
  CallSurface,
  DocSurface,
  FileSurface,
  FunctionsSurface,
  IdSurface,
  RemoteSurface,
  ScheduleSurface,
  TransferSurface,
  UploadSurface,
  WatchSurface,
} from "./types";
import type { Judge, Superseded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";
import type { Signal } from "../lib/signal";
import type { Peers, Shared } from "./peer";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";
import type { Decoder } from "./decoder";

/**
 * The storage port: one receiver tree every artifact adapts to. Nouns are receivers, verbs are
 * the lexicon's storage verbs.
 */
export interface StorePort {
  /** Deletes the active partition's data. */
  clear(): Promise<void>;
  /** Answers once every commit before it is synced. */
  flush(): Promise<void>;
  close(): Promise<void>;
  readonly identity: IdentitySurface;
  readonly doc: DocSurface;
  readonly blob: BlobSurface;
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
  readonly session: SessionSurface;
  /** How the host turns what the store answers into JavaScript, the way its engine runs fastest. */
  readonly decoder: Decoder;
}

/**
 * The store's session (docs/spec/sync/peers.yaml, Members): open while any of its handles is.
 */
export interface SessionSurface {
  /** Opens one handle, or closes one: answered once the core took it. */
  share(open: boolean): Promise<void>;
  readonly shared: Pick<Signal<Shared>, "get" | "subscribe">;
  /** Asks the core for the `peers` and `keys` reports and its spans, each only while it is asked ({@link Observed}). */
  observe(peers: boolean, keys: boolean, spans: boolean): void;
  readonly peers: Pick<Signal<Peers | undefined>, "get" | "subscribe">;
  readonly keys: Pick<Signal<KeysReport | undefined>, "get" | "subscribe">;
  /** Each invite link the core hands the host's share ({@link Invited}). */
  readonly invites: Pick<Signal<Invite | undefined>, "get" | "subscribe">;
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
  /** The page of `provider` was shown or hidden ({@link Shown}). */
  show(provider: number, visible: boolean): void;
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
  ack(client: string, mutationIds: readonly string[]): void;
  keep(client: string, mutationIds: readonly string[]): void;
  /** `worker` ended, after every request it made. */
  gone(worker: string, provider: number | undefined): void;
  ended(client: string): void;
  /** The leader heard the term `fence` of `leader`. */
  heard(fence: string, leader: string): void;
  attended(listener: (client: string) => void): () => void;
  /** Calls `listener` once a newer term or a second leader superseded this one. */
  deposed(listener: (error: Error) => void): () => void;
}

/** What a worker carries to the term it attaches to. */
export interface Attach {
  client: string;
  /** {@link Superseded} */
  generation: number;
  hosted: boolean;
  carries: boolean;
  /** Its provider held the replication session before. */
  held: boolean;
  /** Its last term ended by a reset. */
  reset: boolean;
  carried: Carried[];
}
