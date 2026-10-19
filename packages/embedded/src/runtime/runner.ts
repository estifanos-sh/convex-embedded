import { DocumentSize } from "../lib/size";
import type { StoreBinding } from "../storage/binding";
import type { UserIdentity } from "convex/server";
import type {
  RemoteIdentity,
  ScheduledFunctionKind,
  StoreSchema,
  TableDef,
  RemoteQueryRefusal,
  ChangedRow,
  DocRead,
} from "../storage/types";
import { Signal, type Source } from "../lib/signal";
import { Change, type Commit, type CommitSource } from "./change";
import type { ConnectionFrame, EmbeddedReplicationConnectionState } from "./connection";
import { Core, type CoreOptions } from "./core";
import { Queries, type RunOptions } from "./execute";
import { FileActions, FileWriter, STORAGE_TABLES } from "./file";
import { Metadata } from "./metadata";
import type { FunctionReference } from "./functions";
import { Mutations, type RunMutationOptions } from "./mutation";
import { LOCAL_FUNCTION_PREFIX } from "../local/internal";
import { Registry, ROOT_INSTANCE, type ModuleMap, type RuntimeScope } from "./registry";
import { RunRequest } from "./request";
import { Rows, type RowPage } from "./rows";
import { Pump, Scheduler } from "./scheduler";
import type { RuntimeCalls } from "./service";
import type { Trace } from "./trace";
import {
  Watch,
  type Committed,
  type OnUpdateCallback,
  type OnUpdateErrorCallback,
  type StopOnUpdate,
} from "./watch";
import {
  EmbeddedError,
  EmbeddedInvalidArgumentError,
  EmbeddedUnsupportedError,
} from "../lib/error";
import { randomId } from "../lib/random";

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
    write(identityKey: string): Promise<void>;
  };
  readonly local: { readonly configured: boolean; readonly ready?: Promise<void> };
  /** Routes as `options.auth`: the ids it maps are those of that identity's partition. */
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
  /** Stores a blob behind a local upload URL, as `options.auth`, in that identity's partition. */
  upload(url: string, blob: Blob, options?: RunOptions): Promise<{ storageId: string }>;
  /** Devtools' window into the store: the app tables it may page, edit, erase, and wipe. */
  readonly schema: { read(): Promise<TableDef[]> };
  /** Each runs as `options.auth`, in that identity's partition, as a call does. */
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
  /** `rows`: the rows a remote turn changed, which reach only the watches that read them. */
  invalidate(changedTables: string[], source: CommitSource, rows?: readonly ChangedRow[]): void;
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
      | "local"
      | "trace"
      | "changes"
      | "turns"
      | "connection"
      | "close"
      | "invalidate"
      | "rerun"
      | "watch"
    >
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
  "identity.write",
  "flush",
  "mutation",
  "query",
  "remote.identity.claim",
  "remote.identity.read",
]);

/** The runtime over one store: functions run here, watches rerun here, jobs pump here. */
export class LocalRunner implements Runner {
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Source<Commit>;
  readonly turns = new Signal<number>(0);
  readonly rows: Runner["rows"];
  readonly schema: Runner["schema"];
  private readonly core: Core;
  private readonly queries: Queries;
  private readonly watches: Watch;
  private readonly mutations: Mutations;
  private readonly pump: Pump;
  private readonly wakes = new Signal<void>(undefined);
  private readonly partitions = new Signal<string>("");
  /**
   * The identity the active partition holds, once read. A call or watch made as another identity
   * waits for the store to stand in its partition, so one runtime shared by several pages never
   * serves one page's identity the partition another page moved it to.
   */
  private active: { identity: UserIdentity | null } | undefined;
  /** Counts the store's moves between partitions; a read that spans one is read again. */
  private moves = 0;
  private readonly entered = new Signal<void>(undefined);

  constructor(
    modules: ModuleMap,
    private readonly store: StoreBinding,
    private readonly storeSchema: StoreSchema,
    options: CoreOptions = {},
  ) {
    const core = new Core(modules, store, storeSchema, options);
    this.core = core;
    this.local = core.registry.local;
    this.trace = core.trace;
    this.queries = new Queries(core);
    this.watches = new Watch(core, this.queries);
    this.changes = this.watches.changes;
    const rows = new Rows(core, this.watches);
    this.rows = {
      read: async (table, cursor, { auth } = {}) => {
        for (;;) {
          await this.served(auth);
          const moves = this.moves;
          const page = await rows.read(table, cursor);
          if (moves === this.moves) return page;
        }
      },
      write: async (table, id, fields, { auth } = {}) => {
        await this.served(auth);
        await rows.write(table, id, fields, () => this.guard(auth));
      },
      delete: async (table, id, { auth } = {}) => {
        await this.served(auth);
        await rows.delete(table, id, () => this.guard(auth));
      },
      clear: async ({ auth } = {}) => {
        await this.served(auth);
        await rows.clear(() => this.guard(auth));
      },
    };
    this.schema = { read: async () => [...core.scope.schema.values()] };
    this.mutations = new Mutations(core, {
      query: this.queries,
      watch: this.watches,
      kind: (ref, caller) => this.kind(ref, caller),
      wake: {
        scheduler: (delayMs) => this.pump.wake(delayMs),
        remote: () => this.wakes.write(),
      },
    });
    const calls = this.calls(core.scope, { allowInternal: true, auth: null });
    this.pump = new Pump(core, calls);
    this.partitions.subscribe(() => core.ids.renew());
    void this.core.queue(() => this.enter());
  }

  /** Records the active partition's identity and reruns every watch against it. */
  private async enter(): Promise<void> {
    const { identity, identityKey } = await this.partition().read();
    if (identityKey !== this.core.partition) this.leave(identityKey);
    // The schedule the pump's timer was set from is the partition left's.
    this.pump.rescope();
    this.active = { identity };
    this.watches.admit((auth) => this.serves(auth));
    this.invalidate(
      this.storeSchema.tables.map((table) => table.name),
      "local",
    );
    this.entered.write(undefined);
  }

  /**
   * Moves the runtime to partition `entered`: the upload URLs minted in any other partition are
   * spent, and the object URLs of its files revoked, so nothing the left partition handed out
   * reaches the one entered.
   */
  private leave(entered: string): void {
    const { core } = this;
    core.partition = entered;
    this.moves += 1;
    for (const [token, upload] of core.uploads)
      if (upload.partition !== entered) core.uploads.delete(token);
    core.objects.clear();
  }

  /**
   * Runs `work` in the store queue once the store stands in the partition of `auth`, waiting for
   * it as long as that takes: the check and the work see one partition.
   */
  private async within<T>(
    auth: UserIdentity | null | undefined,
    work: () => Promise<T>,
  ): Promise<T> {
    for (;;) {
      await this.served(auth);
      const done = await this.core.queue(async () =>
        this.serves(auth) ? { value: await work() } : undefined,
      );
      if (done !== undefined) return done.value;
    }
  }

  /**
   * Runs `work` in the store queue only while the store still stands in `partition`, the one the
   * work began in: an action, or a scheduled job, whose store has left it writes nothing there.
   */
  private fence<T>(partition: string | undefined, work: () => Promise<T>): Promise<T> {
    return this.core.queue(async () => {
      if (partition !== this.core.partition) throw LocalRunner.left();
      return work();
    });
  }

  private guard(auth: UserIdentity | null | undefined): void {
    if (!this.serves(auth)) throw LocalRunner.left();
  }

  private static left(): EmbeddedError {
    return new EmbeddedError(
      "EMBEDDED_RUNTIME",
      "The store moved to another identity partition while this work ran; it was not applied.",
    );
  }

  private serves(auth: UserIdentity | null | undefined): boolean {
    if (this.active === undefined) return false;
    const { identity } = this.active;
    if (identity === null) return auth === null || auth === undefined;
    return auth?.tokenIdentifier === identity.tokenIdentifier;
  }

  /** Waits until the store stands in the partition of the identity a call runs as. */
  private async served(auth: UserIdentity | null | undefined): Promise<void> {
    if (this.serves(auth)) return;
    await new Promise<void>((resolve) => {
      const stop = this.entered.subscribe(() => {
        if (!this.serves(auth)) return;
        stop();
        resolve();
      });
    });
  }

  readonly identity: Runner["identity"] = {
    read: () => this.partition().read(),
    write: (identityKey) =>
      this.core.queue(async () => {
        const left = (await this.partition().read())?.identityKey;
        await this.partition().write(identityKey);
        await this.enter();
        if (left !== identityKey) this.partitions.write(identityKey);
      }),
  };

  readonly remote: NonNullable<Runner["remote"]> = {
    identity: {
      read: () => this.negotiate(),
      claim: async () => this.negotiate(),
    },
    scope: { write: () => this.watches.publish(true) },
    wake: this.wakes,
    partition: this.partitions,
    connected: (replication) => this.watches.connect(replication),
  };

  flush(): Promise<void> {
    return this.core.store.wal.fence.write();
  }

  close(): void {
    this.pump.stop();
  }

  private negotiate(): Promise<RemoteIdentity> {
    return this.core.queue(async () => {
      const left = (await this.store.identity.read()).identityKey;
      const accepted = await this.store.remote.identity();
      const entered = (await this.store.identity.read()).identityKey;
      if (entered !== undefined && entered !== left) {
        await this.enter();
        this.partitions.write(entered);
      }
      return accepted;
    });
  }

  /** A route maps ids outside the store queue: one whose mapping spanned a move routes again. */
  async route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
    options: RunOptions = {},
  ): Promise<RunnerRoute> {
    for (;;) {
      await this.served(options.auth);
      const moves = this.moves;
      const route = await this.place(ref, args, kind);
      if (moves === this.moves) return route;
    }
  }

  private async place(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ): Promise<RunnerRoute> {
    const { core, store } = this;
    if (kind !== "action") {
      const resolved = core.registry.address(ref, core.scope);
      const local = resolved.name.startsWith(LOCAL_FUNCTION_PREFIX);
      const declared =
        !local && resolved.scope.instancePath === ROOT_INSTANCE
          ? core.registry.declared(resolved.name)
          : undefined;
      if (
        !local &&
        core.registry.manifest &&
        resolved.scope.instancePath === ROOT_INSTANCE &&
        !declared
      ) {
        throw new EmbeddedInvalidArgumentError(`unknown embedded function: ${resolved.name}`);
      }
      if (declared) {
        if (declared.kind !== kind)
          throw new EmbeddedInvalidArgumentError(`${Registry.describe(ref)} is not a ${kind}`);
        if (declared.visibility !== "public") {
          throw new EmbeddedInvalidArgumentError(
            `${Registry.describe(ref)} is internal and cannot be called from the public client.`,
          );
        }
        if (declared.placement === "remote") {
          return LocalRunner.hosted(await core.registry.hosted(store, args));
        }
      }
      const fn = await core.registry.resolve(resolved.scope, resolved.name);
      fn.callable(ref, kind, {});
      if (fn.placement === "replicated" || fn.placement === "local") {
        return { execution: "local", placement: fn.placement };
      }
    }
    return LocalRunner.hosted(await core.registry.hosted(store, args));
  }

  private static hosted(
    hosted: Record<string, unknown> | "pending" | "unmapped",
  ): Exclude<RunnerRoute, { execution: "local" }> {
    if (hosted === "pending") return { execution: "blocked" };
    if (hosted === "unmapped") return { execution: "unmapped" };
    return { execution: "hosted", args: hosted };
  }

  /** A query reads outside the store queue: one whose run spanned a move runs again. */
  async query(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    for (;;) {
      await this.served(options.auth);
      const moves = this.moves;
      try {
        const result = await this.queries.run(ref, args, { ...options, argsChecked: true });
        if (moves === this.moves) return result;
      } catch (error) {
        if (moves === this.moves) throw error;
      }
    }
  }

  async mutation(
    ref: FunctionReference,
    args = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const result = await this.within(options.auth, () =>
      this.mutations.run(ref, args, { ...options, argsChecked: true }),
    );
    // A write resolves only once every watch it changed has answered at or after it.
    await this.watches.fresh();
    return result;
  }

  async action(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    do await this.served(options.auth);
    while (!this.serves(options.auth));
    return this.act(ref, args, this.core.scope, { ...options, partition: this.core.partition });
  }

  async upload(url: string, blob: Blob, options: RunOptions = {}): Promise<{ storageId: string }> {
    const stored = await this.within(options.auth, () =>
      new FileWriter(this.core)._handleUpload(url, blob, blob.type),
    );
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    return stored;
  }

  invalidate(
    changedTables: string[],
    source: CommitSource,
    rows: readonly ChangedRow[] = [],
  ): void {
    if (changedTables.length) {
      this.core.trace.change(source, changedTables);
      this.watches.invalidate(Change.wholesale(changedTables), source);
    }
    if (rows.length) void this.landed(rows, source);
  }

  /**
   * Invalidates by the rows a remote turn changed: a whole row with its after image as the store
   * now holds it, so a write that moves it into a window a watch read reaches that watch, and a
   * change to some collaborative fields without one, since it moves none of the row's keys.
   */
  private async landed(rows: readonly ChangedRow[], source: CommitSource): Promise<void> {
    // A file the remote installed or let go is no document: every read of a file sees it change.
    const files = rows.some((row) => row.table === "_storage");
    const whole = rows.filter((row) => row.fields.length === 0 && row.table !== "_storage");
    // Only a table some watch scanned or paged needs its rows' after images: a row read by id
    // or a table read whole is reached by the id alone.
    const imaged = whole.filter((row) => this.watches.stabs(row.table));
    const bare = whole.filter((row) => !this.watches.stabs(row.table));
    const { doc } = this.store;
    // The after images are read a page at a time, each page about one store step of bytes (sized
    // from the rows read so far), and handed to the watches before the next is read, so a tick
    // holds a step of rows, never every row it changed.
    const step = doc.step();
    let bytes = 0;
    let read = 0;
    for (let at = 0; at < imaged.length;) {
      const take =
        read === 0 ? 1 : bytes === 0 ? step : Math.max(1, Math.floor((step * read) / bytes));
      const page = imaged.slice(at, at + take);
      const reads: DocRead[] = page.map((row) => ({
        kind: "doc",
        table: row.table,
        id: row.id,
        merge: [],
      }));
      const answers = await doc.batch.read(reads);
      const imagedChange = new Change();
      for (const [index, row] of page.entries()) {
        const answer = answers[index];
        if (answer?.kind === "doc") {
          imagedChange.row(row.table, row.id, answer.doc);
          if (answer.doc !== undefined) bytes += DocumentSize.measure(answer.doc, row.id.length);
        } else imagedChange.add(Change.wholesale([row.table]));
      }
      read += page.length;
      at += page.length;
      this.watches.invalidate(imagedChange, source);
    }
    const change = new Change();
    if (files) change.add(Change.wholesale(["_storage"]));
    for (const row of bare) change.row(row.table, row.id, undefined);
    for (const row of rows)
      if (row.fields.length > 0) change.row(row.table, row.id, undefined, new Set(row.fields));
    this.core.trace.change(source, [...new Set(rows.map((row) => row.table))]);
    this.watches.invalidate(change, source);
  }

  rerun(keys: string[], refusals: readonly RemoteQueryRefusal[] = []): void {
    void this.watches.rerunResults(keys, refusals);
  }

  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate {
    return this.watches.open(ref, args, callback, onError, options);
  }

  fresh(): Promise<Committed> {
    return this.watches.fresh();
  }

  private partition(): NonNullable<StoreBinding["identity"]> {
    const identity = this.store.identity;
    if (!identity)
      throw new EmbeddedUnsupportedError(
        "This runtime storage does not support identity partitions.",
      );
    return identity;
  }

  /**
   * What `ref` is as a job a `caller` function schedules. A replicated mutation's jobs replay on
   * the deployment, which runs no device-only function; a local action's run on the device, whose
   * scheduler runs only device-only functions once it replicates.
   */
  private async kind(
    ref: FunctionReference,
    caller: "replicated" | "local",
  ): Promise<ScheduledFunctionKind> {
    const resolved = this.core.registry.address(ref, this.core.scope);
    const fn = await this.core.registry.resolve(resolved.scope, resolved.name);
    if (caller === "replicated" && fn.placement === "local") {
      throw new EmbeddedInvalidArgumentError(
        `${Registry.describe(ref)} is a local function and cannot be scheduled.`,
      );
    }
    if (fn.kind !== "mutation" && fn.kind !== "action") {
      throw new EmbeddedInvalidArgumentError(
        `${Registry.describe(ref)} cannot be scheduled locally.`,
      );
    }
    if (caller === "local" && fn.placement !== "local") {
      throw new EmbeddedInvalidArgumentError(
        `${Registry.describe(ref)} is not a local function: a local function schedules local functions.`,
      );
    }
    if (fn.kind === "action" && fn.placement !== "local" && !this.core.remoteEnabled) {
      throw new EmbeddedUnsupportedError(
        "Scheduled actions are unsupported without a remote action runtime.",
      );
    }
    return fn.kind;
  }

  /** The runtime's own calls into functions of `scope`, as a scheduled job or an action makes them. */
  private calls(scope: RuntimeScope, options: RunOptions): RuntimeCalls {
    return {
      kind: (ref) => this.kind(ref, "replicated"),
      mutation: (ref, args = {}, job, partition = options.partition) =>
        this.fence(partition, () =>
          this.mutations.run(ref, args, {
            ...options,
            scope,
            ...(job === undefined ? {} : { job }),
          }),
        ),
      query: async (ref, args = {}) => {
        const { partition } = options;
        const moves = this.moves;
        if (partition !== this.core.partition) throw LocalRunner.left();
        const result = await this.queries.run(ref, args, { ...options, scope });
        if (moves !== this.moves) throw LocalRunner.left();
        return result;
      },
      action: (ref, args = {}, partition = options.partition, job) =>
        this.act(ref, args, scope, {
          ...options,
          partition,
          ...(job === undefined ? {} : { request: new RunRequest(job, null) }),
        }),
    };
  }

  /**
   * Runs a local action with Convex's action context. An action is no transaction: each
   * `runQuery` and `runMutation` is its own (docs.convex.dev/functions/actions), so it calls
   * replicated and local functions alike, and a replicated mutation it runs replicates as a
   * client's does.
   */
  private async act(
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope: RuntimeScope,
    options: RunOptions,
  ): Promise<unknown> {
    const { core, store } = this;
    const runner = this;
    const resolved = core.registry.address(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    fn.callable(ref, "action", options);
    if (fn.placement !== "local") {
      throw new EmbeddedInvalidArgumentError(
        `${Registry.describe(ref)} runs on the deployment; the device runs local actions.`,
      );
    }
    // The arguments' ids resolve against the partition the action began in, as its writes do.
    const checked = await this.fence(options.partition, () => fn.resolve(store, args));
    const { auth = null } = options;
    const request =
      options.request ?? new RunRequest(null, auth === null ? null : store.remote.token.read());
    const metadata = new Metadata(
      store.deployment,
      resolved.name,
      resolved.scope.instancePath,
      "action",
      fn.visibility,
    );
    const child: RunOptions = { auth, allowInternal: true, partition: options.partition, request };
    const nested = this.calls(resolved.scope, child);
    let scheduler: Scheduler | undefined;
    let storage: FileActions | undefined;
    const result = await fn.handler(
      {
        auth: { getUserIdentity: async () => auth },
        meta: {
          getFunctionMetadata: async () => metadata.function(),
          getDeploymentMetadata: () => metadata.deployment(),
          getRequestMetadata: async () => request.metadata,
        },
        runAction: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          this.act(childRef, childArgs, resolved.scope, child),
        runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          this.write(childRef, childArgs, resolved.scope, child),
        runQuery: nested.query,
        get scheduler(): Scheduler {
          return (scheduler ??= new Scheduler(
            core,
            { kind: (target) => runner.kind(target, "local") },
            {
              local: true,
              wake: (delayMs) => runner.pump.wake(delayMs),
              fenced: (work) => runner.fence(child.partition, work),
            },
          ));
        },
        get storage(): FileActions {
          return (storage ??= new FileActions(
            core,
            () => runner.stored(),
            (work) => runner.fence(child.partition, work),
          ));
        },
      },
      checked,
    );
    return fn.result(result);
  }

  /** An action's `runMutation`: a mutation of its own, committed, and pushed when replicated. */
  private async write(
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope: RuntimeScope,
    options: RunOptions,
  ): Promise<unknown> {
    const resolved = this.core.registry.address(ref, scope);
    const fn = await this.core.registry.resolve(resolved.scope, resolved.name);
    const run: RunMutationOptions = { ...options };
    if (fn.placement === "replicated" && resolved.scope.instancePath === ROOT_INSTANCE) {
      run.mutationId = randomId("action");
      run.pushCall = { fn: resolved.name, rngSeed: randomId("rng") };
    }
    const result = await this.fence(options.partition, () =>
      this.mutations.run(ref, args, { ...run, scope }),
    );
    await this.watches.fresh();
    return result;
  }

  /** A file an action stored or deleted: every read of a file sees it, and its upload is due. */
  private stored(): void {
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    this.wakes.write();
  }
}
