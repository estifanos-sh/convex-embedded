import type { UserIdentity } from "convex/server";
import type { AuthSource, RemoteIdentity, TableDef, RemoteQueryRefusal } from "../storage/types";
import type { Signal, Source } from "../lib/signal";
import type { Commit, CommitSource } from "./change";
import type { ConnectionFrame, EmbeddedReplicationConnectionState } from "./connection";
import type { FunctionReference } from "./functions";
import type { RowPage } from "./rows";
import type { Trace } from "./trace";
import type { Committed, OnUpdateCallback, OnUpdateErrorCallback, StopOnUpdate } from "./watch";

export interface RunOptions {
  /** The call may name an internal function: it is the runtime's own. */
  allowInternal?: boolean;
  /** The token provider the work was made as, whose identity the core must admit first. */
  provider?: number;
  remoteScope?: () => boolean;
  /** Ends the call before it begins: its caller is gone. */
  signal?: AbortSignal;
}

export interface RunMutationOptions extends RunOptions {
  mutationId?: string;
  /**
   * The worker that may replay this call under its id. Its answer is kept as that worker's
   * receipt, which a replay answers with instead of running the handler again.
   */
  receipt?: string;
  /** The client span this mutation runs under, when one is open. */
  parent?: string;
  pushCall?: { fn: string; rngSeed: string };
  /** The scheduled job this run is: its commit completes the job, so it runs at most once. */
  job?: string;
}

export type RunnerRoute =
  | { execution: "local"; placement: "replicated" | "local" }
  | { execution: "hosted"; args: Record<string, unknown> }
  | { execution: "blocked" }
  | { execution: "unmapped" };

/**
 * How a page's claim on a shared replication session ranks within one leader's term, lowest
 * first. `fresh` is a page's `set` or `clear`, or the page whose claim held the session before a
 * handoff: the latest claim always takes it. `held` is a page re-asserting, after its holder went
 * with the old leader, the identity the store holds, which moves no partition. `standby` is a page
 * whose identity the store left offering itself for a session no other page holds.
 */
export type Standing = "standby" | "held" | "fresh";

export type Handoff = "owned" | "orphaned";

export function decodeStanding(input: unknown): Standing | undefined {
  return input === "standby" || input === "held" || input === "fresh" ? input : undefined;
}

/** The port a client drives: the local runtime below, or a page's proxy to a worker's. */
export interface Runner {
  readonly identity: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string } | undefined>;
    /**
     * Installs the token provider numbered `provider`, which replaces `replaces`: the core admits
     * the identity it names, and every call and watch made as it waits until it does. A provider
     * with no source is Convex's `clearAuth`. `hosted`: a deployment can accept the identity.
     */
    install(
      provider: number,
      source: AuthSource | undefined,
      replaces: number | undefined,
      hosted: boolean,
    ): Promise<void>;
  };
  readonly local: { readonly configured: boolean; readonly ready?: Promise<void> };
  /** Routes as `options.provider`: the ids it maps are those of that identity's partition. */
  route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
    options?: RunOptions,
  ): Promise<RunnerRoute>;
  query(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunOptions,
  ): Promise<unknown>;
  mutation(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunMutationOptions,
  ): Promise<unknown>;
  /** Runs a local action on the device; an action is no transaction, so no new owner replays it. */
  action(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunOptions,
  ): Promise<unknown>;
  /** Stores a blob behind a local upload URL, as `options.provider`, in that identity's partition. */
  upload(url: string, blob: Blob, options?: RunOptions): Promise<{ storageId: string }>;
  /** Devtools' window into the store: the app tables it may page, edit, erase, and wipe. */
  readonly schema: { read(): Promise<TableDef[]> };
  /** Each runs as `options.provider`, in that identity's partition, as a call does. */
  readonly rows: {
    read(table: string, cursor: string | null, options?: RunOptions): Promise<RowPage>;
    write(
      table: string,
      id: string,
      fields: Record<string, unknown>,
      options?: RunOptions,
    ): Promise<void>;
    delete(table: string, id: string, options?: RunOptions): Promise<void>;
    clear(options?: RunOptions): Promise<void>;
  };
  close?(): void;
  /** Syncs the store's log: every write committed before it is durable once it resolves. */
  flush(): Promise<void>;
  invalidate(changedTables: string[], source: CommitSource): void;
  rerun(keys: string[], refusals?: readonly RemoteQueryRefusal[]): void;
  readonly trace: Trace;
  /** Every change that reached the store, with its source; local mechanics, never public. */
  readonly changes: Source<Commit>;
  /**
   * How many remote turns this runtime has consumed. A turn that settles a write or finishes an
   * upload may commit no row, so this, not `changes`, is what moves when one does.
   */
  readonly turns: Signal<number>;
  /** Connection frames a runtime produces elsewhere, such as a worker's replication loop. */
  readonly connection?: Source<ConnectionFrame>;
  readonly remote?: {
    readonly identity: {
      read(): Promise<RemoteIdentity | undefined>;
      /**
       * Negotiates as `read` does, in a session that takes its tokens from the caller: where
       * several pages share one store, the page that last installed or cleared a provider is the
       * one the session authenticates as, under `provider`. `standing` ranks the claim within a leader's term.
       */
      claim(standing: Standing, provider: number): Promise<RemoteIdentity | undefined>;
    };
    readonly scope: {
      write(): Promise<void>;
    };
    readonly wake?: Source<void>;
    /**
     * The identity partition the store moved to. Replication restarts there as it would on open:
     * every pull, push and subscription of the partition it left belongs to that partition.
     */
    readonly partition?: Source<string>;
    /**
     * Where a store several pages share passed to another leader, or this page's worker was
     * replaced: `owned` when this page's claim held the session it lost, `orphaned` when the
     * page that held it went with the old leader.
     */
    readonly handoff?: Source<Handoff | undefined>;
    /**
     * The replication state the host reports, every one it derives: while the device is starting
     * to replicate or online, a watch answers only from the deployment's copy of its page.
     */
    connected?(replication: EmbeddedReplicationConnectionState): void;
  };
  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate;
  /**
   * The commit sequence now, once every watch a commit up to it changed has answered at or after
   * it; a runtime that answers its watches in the caller's own process needs none.
   */
  fresh?(): Promise<Committed>;
}

type Leaf = Promise<unknown>;

type Paths<T, P extends string = ""> = {
  [K in keyof T & string]: T[K] extends (...args: never[]) => infer R
    ? R extends Leaf
      ? `${P}${K}`
      : Paths<R, `${P}${K}.`>
    : Paths<T[K], `${P}${K}.`>;
}[keyof T & string];

/**
 * What crosses a transport as `invoke(path, args)`: every promise-answering receiver of the port.
 * What stays behind is local mechanics — subscriptions, lifecycle, and the values a proxy holds
 * itself — which a transport carries as its own few frames.
 */
export type RunnerPath = Paths<
  Required<
    Omit<
      Runner,
      | "identity"
      | "local"
      | "trace"
      | "changes"
      | "turns"
      | "connection"
      | "close"
      | "invalidate"
      | "rerun"
      | "watch"
    > & { identity: Pick<Runner["identity"], "read"> }
  >
>;

type Call<T, P extends string> = P extends `${infer Head}.${infer Rest}`
  ? Head extends keyof T
    ? Call<NonNullable<T[Head]>, Rest>
    : never
  : P extends keyof T
    ? NonNullable<T[P]> extends (...args: infer A) => Promise<infer R>
      ? { args: A; result: R }
      : never
    : never;

/** The arguments a path carries and the value it answers, as the port declares them. */
export type RunnerCall<P extends RunnerPath> = Call<Runner, P>;

/**
 * The paths a new owner may run again after the old one may already have run them. A mutation
 * carries its own id and replays through its receipt; a query, a flush and the identity reads and
 * writes change nothing a second run would not. The rest have side effects nothing fences.
 */
export const REPLAY_SAFE: ReadonlySet<RunnerPath> = new Set<RunnerPath>([
  "identity.read",
  "flush",
  "mutation",
  "query",
  "remote.identity.claim",
  "remote.identity.read",
]);
