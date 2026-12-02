import type { UserIdentity } from "convex/server";
import type { AuthSource, TableDef } from "../storage/types";
import type { Source } from "../lib/signal";
import type { Commit } from "./change";
import type { ConnectionFrame } from "./connection";
import type { FunctionReference } from "./functions";
import type { RowPage } from "./rows";
import type { Trace } from "./trace";
import type { OnUpdateCallback, OnUpdateErrorCallback, StopOnUpdate } from "./watch";
import type { Stranded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Taken } from "../../../../docs/spec/queries/watches.yaml";
import type { Recorded } from "../../../../docs/spec/fields/sealed.yaml";
import type { Transition } from "../lib/transition";

/** What a call ended with: the value it returned, its file URLs swapped, or its error. */
export type Outcome = { value: unknown } | { error: unknown };

export interface RunOptions {
  /** The call may name an internal function: it is the runtime's own. */
  allowInternal?: boolean;
  /** The core's token provider the work was made as, whose identity it must admit first. */
  provider?: number;
  /** Whether the watch reads the deployment's copy while the store replicates. */
  hosted?: boolean;
  /** Ends the call before it begins: its caller is gone. */
  signal?: AbortSignal;
  /**
   * Told the transition a query's answer was released in, for the page that asked it, as the
   * answer is told: before any later turn's publication.
   */
  landing?: (transition: Transition) => void;
  /**
   * Told the call's outcome once: in the transition of the turn that told its answer when its
   * value names no file, so a worker posts it with that turn's answers, else once its file URLs
   * are swapped, or as the call fails before any turn tells it.
   */
  settled?: (outcome: Outcome, transition?: Transition) => void;
  /**
   * The watch's subscriber reads an answer handed with its patch as the patch alone and keeps no
   * part of the value, as the worker's leader does, which posts the patch on: the host lands the
   * next patch over its own copy of the answer in place.
   */
  patched?: boolean;
}

export interface RunMutationOptions extends RunOptions {
  /** The id a page's request crosses to its worker under, which a replay of it carries again. */
  mutationId?: string;
  /**
   * The client that may replay this call under its id. Its answer is kept as that client's
   * receipt, which a replay answers with instead of running the handler again.
   */
  receipt?: string;
  /** The client span this mutation runs under, when one is open. */
  parent?: string;
  /** The scheduled job this run is: its commit completes the job, so it runs at most once. */
  job?: string;
  /**
   * The landing of the last answers the page that made the call was handed, which a write of an
   * argument is diffed from; a call made as no page's provider names this host's own.
   */
  landed?: number;
  /**
   * Told the transition of a turn of the core that took the call, after that turn's publications
   * ({@link Taken}).
   */
  taken?: (transition: Transition) => void;
}

/** The port a client drives: the local runtime below, or a page's proxy to a worker's. */
export interface Runner {
  readonly identity: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string } | undefined>;
    /**
     * Sets the source this client's token provider reads from, none for Convex's `clearAuth`: the
     * core admits the identity it names, and every call and watch made after it waits until it
     * does. The core numbers the provider and decides which one the replication session takes.
     */
    set(source: AuthSource | undefined): Promise<void>;
  };
  readonly local: { readonly configured: boolean; readonly ready?: Promise<void> };
  /**
   * Whether the function `name` is the deployment's alone, which the core runs on the replication
   * session: a mutation of it lays its optimistic update over the queries until it returns
   * ({@link Stranded}). `undefined` while the runner has yet to load the application it serves.
   */
  hosted(name: string): boolean | undefined;
  /**
   * The arguments the function `name` calls declares `e.sealed`, as the core's pack describes
   * them: the values a client's trace shows only as `sealed` ({@link Recorded}).
   */
  sealed(name: string): Promise<readonly string[]>;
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
  /**
   * Runs a local action on the device, or the deployment's on the core's session; an action is no
   * transaction, so no new owner replays it.
   */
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
  /** Ends the runtime; a runner that ends asynchronously resolves once it has. */
  close?(): Promise<void> | void;
  /** Syncs the store's log: every write committed before it is durable once it resolves. */
  flush(): Promise<void>;
  /**
   * Opens one handle of the store's session, or closes one: answered once the core took it;
   * where the session stands, the connection's `shared` frames report.
   */
  share(open: boolean): Promise<void>;
  /**
   * One reader of the `peers` or `keys` report begins, or ends, observing it: the core walks a
   * report only while one does ({@link Observed}); the connection's `peers` and `keys` frames
   * carry it.
   */
  report(report: Report, on: boolean): Promise<void>;
  readonly trace: Trace;
  /** Every change that reached the store, with its source; local mechanics, never public. */
  readonly changes: Source<Commit>;
  /** Where the runtime's replication stands, as the core reports it, in connection frames. */
  readonly connection?: Source<ConnectionFrame>;
  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate;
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
/** A report a reader observes ({@link Observed}). */
export type Report = "peers" | "keys";

export type RunnerPath = Paths<
  Required<
    Omit<
      Runner,
      "identity" | "local" | "hosted" | "trace" | "changes" | "connection" | "close" | "watch"
    > & {
      identity: Pick<Runner["identity"], "read">;
    }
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
  "sealed",
]);
