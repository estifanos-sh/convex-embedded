import type { StoreBinding } from "../storage/binding";
import type { Stand } from "../storage/call";
import type {
  RemoteIdentity,
  ScheduledFunctionKind,
  StoreSchema,
  RemoteQueryRefusal,
} from "../storage/types";
import { Signal, type Source } from "../lib/signal";
import { Change, type Commit, type CommitSource } from "./change";
import { Core, type CoreOptions } from "./core";
import { Queries, type RunOptions } from "./execute";
import { FileActions, FileWriter, STORAGE_TABLES } from "./file";
import { Metadata } from "./metadata";
import type { FunctionReference } from "./functions";
import { Mutations, type RunMutationOptions } from "./mutation";
import { LOCAL_FUNCTION_PREFIX } from "../local/internal";
import { Registry, ROOT_INSTANCE, type ModuleMap, type RuntimeScope } from "./registry";
import { RunRequest } from "./request";
import { Rows } from "./rows";
import { Pump, Scheduler } from "./scheduler";
import type { Runner, RunnerRoute } from "./runner";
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

const ANY: Stand = { kind: "any" };

/**
 * The handlers of one store, run in this realm until lane Q moves them into the core: functions
 * run here, watches rerun here, jobs pump here. When a call may begin, in what order, and where
 * the store must stand is the core's (`CallSurface`); this runs each handler it lets begin.
 */
export class Handlers implements Runner {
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
      read: (table, cursor, { auth, signal } = {}) =>
        core.store.calls.shared(core.stand(auth), () => rows.read(table, cursor), signal),
      write: (table, id, fields, { auth } = {}) => rows.write(table, id, fields, core.stand(auth)),
      delete: (table, id, { auth } = {}) => rows.delete(table, id, core.stand(auth)),
      clear: ({ auth } = {}) => rows.clear(core.stand(auth)),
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
    void core.store.calls.exclusive(ANY, () => this.enter());
  }

  /** Tells the core where the store stands and reruns every watch against it. */
  private async enter(): Promise<void> {
    const { identity, identityKey } = await this.partition().read();
    if (identityKey !== this.core.partition) this.leave(identityKey);
    // The schedule the pump's timer was set from is the partition left's.
    this.pump.rescope();
    await this.core.store.calls.enter(identityKey, identity?.tokenIdentifier);
    this.watches.admit();
    this.invalidate(
      this.storeSchema.tables.map((table) => table.name),
      "local",
    );
  }

  /**
   * Moves the runtime to partition `entered`: the upload URLs minted in any other partition are
   * spent, and the object URLs of its files revoked, so nothing the left partition handed out
   * reaches the one entered.
   */
  private leave(entered: string): void {
    const { core } = this;
    core.partition = entered;
    for (const [token, upload] of core.uploads)
      if (upload.partition !== entered) core.uploads.delete(token);
    core.objects.clear();
  }

  /**
   * Runs `work` alone, only while the store still stands in `partition`, the one the work began
   * in: an action, or a scheduled job, whose store has left it writes nothing there.
   */
  private fence<T>(partition: string | undefined, work: () => Promise<T>): Promise<T> {
    return this.core.store.calls.exclusive(
      partition === undefined ? ANY : { kind: "partition", key: partition },
      work,
    );
  }

  readonly identity: Runner["identity"] = {
    read: () => this.partition().read(),
    write: (identityKey) =>
      this.core.store.calls.exclusive(ANY, async () => {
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
    return this.core.store.flush();
  }

  close(): void {
    this.pump.stop();
    this.watches.close();
  }

  private negotiate(): Promise<RemoteIdentity> {
    return this.core.store.calls.exclusive(ANY, async () => {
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

  /** A route maps ids beside every other call: one whose mapping spanned a move routes again. */
  route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
    options: RunOptions = {},
  ): Promise<RunnerRoute> {
    return this.core.store.calls.shared(
      this.core.stand(options.auth),
      () => this.place(ref, args, kind),
      options.signal,
    );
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
          return Handlers.hosted(await core.registry.hosted(store, args));
        }
      }
      const fn = await core.registry.resolve(resolved.scope, resolved.name);
      fn.callable(ref, kind, {});
      if (fn.placement === "replicated" || fn.placement === "local") {
        return { execution: "local", placement: fn.placement };
      }
    }
    return Handlers.hosted(await core.registry.hosted(store, args));
  }

  private static hosted(
    hosted: Record<string, unknown> | "pending" | "unmapped",
  ): Exclude<RunnerRoute, { execution: "local" }> {
    if (hosted === "pending") return { execution: "blocked" };
    if (hosted === "unmapped") return { execution: "unmapped" };
    return { execution: "hosted", args: hosted };
  }

  /** A query runs beside every other call: one whose run spanned a move runs again. */
  query(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    return this.core.store.calls.shared(
      this.core.stand(options.auth),
      () => this.queries.run(ref, args, { ...options, argsChecked: true }),
      options.signal,
    );
  }

  async mutation(
    ref: FunctionReference,
    args = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const result = await this.core.store.calls.exclusive(this.core.stand(options.auth), () =>
      this.mutations.run(ref, args, { ...options, argsChecked: true }),
    );
    // A write resolves only once every watch it changed has answered at or after it.
    await this.watches.fresh();
    return result;
  }

  async action(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    const stand = this.core.stand(options.auth);
    do await this.core.store.calls.wait(stand, options.signal);
    while (!this.core.store.calls.serves(stand));
    return this.act(ref, args, this.core.scope, { ...options, partition: this.core.partition });
  }

  async upload(url: string, blob: Blob, options: RunOptions = {}): Promise<{ storageId: string }> {
    const stored = await this.core.store.calls.exclusive(this.core.stand(options.auth), () =>
      new FileWriter(this.core)._handleUpload(url, blob, blob.type),
    );
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    return stored;
  }

  invalidate(changedTables: string[], source: CommitSource): void {
    if (!changedTables.length) return;
    this.core.trace.change(source, changedTables);
    this.watches.invalidate(Change.wholesale(changedTables), source);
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
      query: (ref, args = {}) =>
        this.core.store.calls.held(options.partition, () =>
          this.queries.run(ref, args, { ...options, scope }),
        ),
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
