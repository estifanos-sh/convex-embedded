import type { UserIdentity } from "convex/server";
import type {
  MergeFieldPort,
  RemoteIdentity,
  RuntimeStorageWriter,
  ScheduledFunctionKind,
  StoreSchema,
  TableDef,
  RemoteQueryRefusal,
  ChangedRow,
  DocAnswer,
  DocRead,
} from "../storage/types";
import { Signal, type Source } from "../lib/signal";
import { Change, type Commit, type CommitSource } from "./change";
import type { ConnectionFrame } from "./connection";
import { Core, type CoreOptions } from "./core";
import { Queries, type RunOptions } from "./execute";
import { FileActions, FileWriter, STORAGE_TABLES } from "./file";
import type { FunctionReference } from "./functions";
import { Mutations, type RunMutationOptions } from "./mutation";
import {
  LOCAL_FUNCTION_PREFIX,
  Registry,
  ROOT_INSTANCE,
  type ModuleMap,
  type RuntimeScope,
} from "./registry";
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
import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import { randomId } from "../lib/random";

export type RunnerRoute =
  | { execution: "local"; placement: "replicated" | "local" }
  | { execution: "hosted"; args: Record<string, unknown> }
  | { execution: "blocked" };

/** The port a client drives: the local runtime below, or a page's proxy to a worker's. */
export interface Runner {
  readonly identity: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string } | undefined>;
    write(identityKey: string): Promise<void>;
  };
  readonly local: { readonly configured: boolean; readonly ready?: Promise<void> };
  route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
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
  upload(url: string, blob: Blob): Promise<{ storageId: string }>;
  /** Devtools' window into the store: the app tables it may page, edit, erase, and wipe. */
  readonly schema: { read(): Promise<TableDef[]> };
  readonly rows: {
    read(table: string, cursor: string | null): Promise<RowPage>;
    write(table: string, id: string, fields: Record<string, unknown>): Promise<void>;
    delete(table: string, id: string): Promise<void>;
    clear(): Promise<void>;
  };
  close?(): void;
  /** The store's merge port. */
  readonly merge?: MergeFieldPort;
  /** `rows`: the rows a remote turn changed, which reach only the watches that read them. */
  invalidate(changedTables: string[], source: CommitSource, rows?: readonly ChangedRow[]): void;
  rerun(keys: string[], refusals?: readonly RemoteQueryRefusal[]): void;
  readonly trace: Trace;
  /** Every change that reached the store, with its source; local mechanics, never public. */
  readonly changes: Source<Commit>;
  /** Connection frames a runtime produces elsewhere, such as a worker's replication loop. */
  readonly connection?: Source<ConnectionFrame>;
  readonly remote?: {
    readonly identity: {
      read(): Promise<RemoteIdentity | undefined>;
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
     * Whether the device is connected to its deployment: while it is, a paginated watch answers
     * only from the deployment's copy of its page.
     */
    connected?(connected: boolean): void;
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

// The storage port derives `StorePath` the same way; the mobile bridge identity hashes that
// file's declarations, so the derivation is spelled here rather than shared with it.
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
      | "connection"
      | "field"
      | "close"
      | "invalidate"
      | "rerun"
      | "watch"
    >
  >
>;

type Call<
  T,
  P extends string,
  Address extends unknown[] = [],
> = P extends `${infer Head}.${infer Rest}`
  ? Head extends keyof T
    ? NonNullable<T[Head]> extends (at: infer At) => infer R
      ? Call<R, Rest, [...Address, At]>
      : Call<NonNullable<T[Head]>, Rest, Address>
    : never
  : P extends keyof T
    ? NonNullable<T[P]> extends (...args: infer A) => Promise<infer R>
      ? { args: [...Address, ...A]; result: R }
      : never
    : never;

/** The arguments a path carries and the value it answers, as the port declares them. */
export type RunnerCall<P extends RunnerPath> = Call<Runner, P>;

/**
 * The paths a new owner may run again after the old one may already have run them. A mutation
 * carries its own id and replays through the ledger; `route` replays only for a query, which its
 * caller decides; the rest have side effects the ledger does not fence. Authoring reserves a
 * group counter and hands the encoded group back; nothing lands in the field until the runner
 * applies it through its own replay-safe mutation, and a reservation the dead owner made and
 * never answered is a permanent counter gap, which the protocol allows.
 */
export const REPLAY_SAFE: ReadonlySet<RunnerPath> = new Set<RunnerPath>([
  "identity.read",
  "identity.write",
  "merge.field.has",
  "merge.field.read",
  "merge.manifest.read",
  "merge.wal.fence.write",
  "mutation",
  "query",
  "remote.identity.read",
]);

/** The runtime over one store: functions run here, watches rerun here, jobs pump here. */
export class LocalRunner implements Runner {
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Source<Commit>;
  readonly rows: Rows;
  readonly schema: Runner["schema"];
  readonly merge: MergeFieldPort | undefined;
  private readonly core: Core;
  private readonly queries: Queries;
  private readonly watches: Watch;
  private readonly mutations: Mutations;
  private readonly pump: Pump;
  private readonly wakes = new Signal<void>(undefined);
  private readonly partitions = new Signal<string>("");

  constructor(
    modules: ModuleMap,
    private readonly store: RuntimeStorageWriter,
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
    this.rows = new Rows(core, this.watches);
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
    this.pump.wake(0);
    const { manifest, field, wal } = store.merge;
    const port = field && wal ? { manifest, field, wal } : undefined;
    this.merge = port;
  }

  readonly identity: Runner["identity"] = {
    read: () => this.partition().read(),
    write: (identityKey) =>
      this.core.queue(async () => {
        const left = (await this.partition().read())?.identityKey;
        await this.partition().write(identityKey);
        this.invalidate(
          this.storeSchema.tables.map((table) => table.name),
          "local",
        );
        if (left !== identityKey) this.partitions.write(identityKey);
      }),
  };

  readonly remote: NonNullable<Runner["remote"]> = {
    identity: {
      read: () =>
        this.core.queue(async () => {
          const left = (await this.store.identity?.read())?.identityKey;
          const accepted = await this.store.remote?.identity();
          const entered = (await this.store.identity?.read())?.identityKey;
          if (entered !== undefined && entered !== left) {
            this.invalidate(
              this.storeSchema.tables.map((table) => table.name),
              "local",
            );
            this.partitions.write(entered);
          }
          return accepted;
        }),
    },
    scope: { write: () => this.watches.publish(true) },
    wake: this.wakes,
    partition: this.partitions,
    connected: (connected) => this.watches.connect(connected),
  };

  close(): void {
    this.pump.stop();
  }

  async route(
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
          const hosted = await core.registry.hosted(store, args);
          return hosted === undefined
            ? { execution: "blocked" }
            : { execution: "hosted", args: hosted };
        }
      }
      const fn = await core.registry.resolve(resolved.scope, resolved.name);
      fn.callable(ref, kind, {});
      if (fn.placement === "replicated" || fn.placement === "local") {
        return { execution: "local", placement: fn.placement };
      }
    }
    const hosted = await core.registry.hosted(store, args);
    return hosted === undefined ? { execution: "blocked" } : { execution: "hosted", args: hosted };
  }

  async query(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    return this.queries.run(ref, args, { ...options, argsChecked: true });
  }

  async mutation(
    ref: FunctionReference,
    args = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const result = await this.core.queue(() =>
      this.mutations.run(ref, args, { ...options, argsChecked: true }),
    );
    // A write resolves only once every watch it changed has answered at or after it.
    await this.watches.fresh();
    return result;
  }

  async action(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    return this.act(ref, args, this.core.scope, options);
  }

  async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const stored = await new FileWriter(this.core)._handleUpload(url, blob);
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
    const reads: DocRead[] = whole.map((row) => ({
      kind: "doc",
      table: row.table,
      id: row.id,
      merge: [],
    }));
    const { doc } = this.store;
    const answers =
      doc.batch === undefined
        ? await Promise.all(
            whole.map(async (row): Promise<DocAnswer> => ({
              kind: "doc",
              doc: await doc.read(row.table, row.id, []),
            })),
          )
        : await doc.batch.read(reads);
    const change = new Change();
    if (files) change.add(Change.wholesale(["_storage"]));
    for (const [index, row] of whole.entries()) {
      const answer = answers[index];
      if (answer?.kind === "doc") change.row(row.table, row.id, answer.doc);
      else change.add(Change.wholesale([row.table]));
    }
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

  private partition(): NonNullable<RuntimeStorageWriter["identity"]> {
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
      mutation: (ref, args = {}, job) =>
        this.core.queue(() =>
          this.mutations.run(ref, args, {
            ...options,
            scope,
            ...(job === undefined ? {} : { job }),
          }),
        ),
      query: (ref, args = {}) => this.queries.run(ref, args, { ...options, scope }),
      action: (ref, args = {}) => this.act(ref, args, scope, options),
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
    const checked = await fn.resolve(store, args);
    const { auth = null } = options;
    const child: RunOptions = { auth, allowInternal: true };
    const nested = this.calls(resolved.scope, child);
    let scheduler: Scheduler | undefined;
    let storage: FileActions | undefined;
    const result = await fn.handler(
      {
        auth: { getUserIdentity: async () => auth },
        meta: {},
        runAction: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          this.act(childRef, childArgs, resolved.scope, child),
        runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          this.write(childRef, childArgs, resolved.scope, child),
        runQuery: nested.query,
        get scheduler(): Scheduler {
          return (scheduler ??= new Scheduler(
            core,
            { kind: (target) => runner.kind(target, "local") },
            { local: true, wake: (delayMs) => runner.pump.wake(delayMs) },
          ));
        },
        get storage(): FileActions {
          return (storage ??= new FileActions(core, () => runner.stored()));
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
      run.mutationIsFresh = true;
      run.mutationId = randomId("action");
      run.pushCall = { fn: resolved.name, rngSeed: randomId("rng") };
    }
    const result = await this.core.queue(() => this.mutations.run(ref, args, { ...run, scope }));
    await this.watches.fresh();
    return result;
  }

  /** A file an action stored or deleted: every read of a file sees it, and its upload is due. */
  private stored(): void {
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    this.wakes.write();
  }
}
