import type { UserIdentity } from "convex/server";
import type {
  FieldRef,
  MergeAuthorExecution,
  MergeField,
  MergeFieldKind,
  MergeFieldPort,
  MergeToken,
  RemoteIdentity,
  RuntimeStorageWriter,
  ScheduledFunctionKind,
  StoreSchema,
} from "../storage/types";
import { Signal, type Source } from "../lib/signal";
import { Change, type Commit, type CommitSource } from "./change";
import { checkObject } from "./codec";
import { namespaceStore, ROOT_INSTANCE } from "./components";
import type { ConnectionFrame } from "./connection";
import { changeSpan, Core, type CoreOptions } from "./core";
import { Devtools, type RunnerDevtools } from "./devtools";
import { authService, Queries, type RunOptions } from "./execute";
import { openNativeFieldBackend, type OpenMergeFieldBackend } from "./field";
import { FileActions, FileWriter } from "./file";
import type { FunctionReference } from "./functions";
import { Ledger } from "./ledger";
import { Mutations, type RunMutationOptions } from "./mutation";
import {
  LOCAL_FUNCTION_PREFIX as REGISTRY_LOCAL_FUNCTION_PREFIX,
  admitArgs,
  describeRef,
  ensureSamePlacement,
  ensureVisible,
  kindMismatch,
  manifestFunction,
  mapHostedArguments,
  resolveFunctionAddress,
  validateArgs,
  validateReturn,
  type ModuleMap,
  type RuntimeScope,
} from "./registry";
import { Pump, Scheduler } from "./scheduler";
import type { RuntimeCalls } from "./service";
import type { Trace } from "./trace";
import {
  Watch,
  type OnUpdateCallback,
  type OnUpdateErrorCallback,
  type StopOnUpdate,
} from "./watch";

export type { LocalModuleMap, ModuleMap, RuntimeFunctionManifest } from "./registry";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { ModuleEntry } from "./registry";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { ModuleExports } from "./registry";
export { LOCAL_UNCONFIGURED_ERROR } from "./registry";
export const LOCAL_FUNCTION_PREFIX = REGISTRY_LOCAL_FUNCTION_PREFIX;

// fallow-ignore-next-line unused-type -- public runtime source surface
export type { InvalidationKey } from "./core";
export type {
  OnUpdateCallback,
  OnUpdateErrorCallback,
  StopOnUpdate,
  WatchUpdateInfo,
} from "./watch";

export type { RunMutationOptions } from "./mutation";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunMutationPushCall } from "./mutation";

export type { RunOptions } from "./execute";

export type RunnerOptions = CoreOptions;

// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunnerDevtoolsMergeEffectRead } from "./devtools";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunnerDevtoolsFunctionArg } from "./devtools";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunnerDevtoolsRuntime } from "./devtools";
export type {
  RunnerDevtools,
  RunnerDevtoolsMergeField,
  RunnerDevtoolsFunction,
  RunnerDevtoolsRows,
  RunnerDevtoolsScheduler,
  RunnerDevtoolsSchemaTable,
  RunnerDevtoolsSnapshot,
  RunnerDevtoolsStorage,
  RunnerDevtoolsTable,
} from "./devtools";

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
  action(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunOptions,
  ): Promise<unknown>;
  upload(url: string, blob: Blob): Promise<{ storageId: string }>;
  readonly devtools: RunnerDevtools;
  close?(): void;
  readonly doc?: {
    read(table: string, id: string, field: string): Promise<ArrayBuffer | undefined>;
  };
  readonly field?: {
    open: OpenMergeFieldBackend;
    settled(rejected: boolean): void;
  };
  /** The store's merge port as this runtime traces it; `field.open` composes it with the store's changes. */
  readonly merge?: MergeFieldPort;
  invalidate(changedTables: string[], source: CommitSource): void;
  rerun(keys: string[]): void;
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
  };
  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate;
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

/** The port's method table: every path in its one spelling, as a transport decodes it. */
const PATHS: { [P in RunnerPath]: P } = {
  action: "action",
  "devtools.clear": "devtools.clear",
  "devtools.counts": "devtools.counts",
  "devtools.patch": "devtools.patch",
  "devtools.remove": "devtools.remove",
  "devtools.rows": "devtools.rows",
  "devtools.snapshot": "devtools.snapshot",
  "doc.read": "doc.read",
  "identity.read": "identity.read",
  "identity.write": "identity.write",
  "merge.change.cursor": "merge.change.cursor",
  "merge.change.list": "merge.change.list",
  "merge.field.author": "merge.field.author",
  "merge.field.has": "merge.field.has",
  "merge.field.read": "merge.field.read",
  "merge.field.visibility": "merge.field.visibility",
  "merge.manifest.read": "merge.manifest.read",
  mutation: "mutation",
  query: "query",
  "remote.identity.read": "remote.identity.read",
  "remote.scope.write": "remote.scope.write",
  route: "route",
  upload: "upload",
};

/** The value as a path of the port, or `undefined`. */
export function runnerPath(value: unknown): RunnerPath | undefined {
  return Object.values(PATHS).find((path) => path === value);
}

/**
 * The paths a new owner may run again after the old one may already have run them. A mutation
 * carries its own id and replays through the ledger; `route` replays only for a query, which its
 * caller decides; the rest have side effects the ledger does not fence.
 */
export const REPLAY_SAFE: ReadonlySet<RunnerPath> = new Set<RunnerPath>([
  "action",
  "doc.read",
  "identity.read",
  "identity.write",
  "merge.change.cursor",
  "merge.change.list",
  "merge.field.has",
  "merge.field.read",
  "merge.manifest.read",
  "mutation",
  "query",
  "remote.identity.read",
]);

const STORAGE_TABLES = ["_storage", "_pending_uploads", "_id_mappings"];

/** The runtime over one store: functions run here, watches rerun here, jobs pump here. */
export class LocalRunner implements Runner {
  readonly local: Runner["local"];
  readonly trace: Trace;
  readonly changes: Source<Commit>;
  readonly devtools: Devtools;
  readonly field: Runner["field"];
  readonly merge: MergeFieldPort | undefined;
  private readonly core: Core;
  private readonly queries: Queries;
  private readonly watches: Watch;
  private readonly mutations: Mutations;
  private readonly pump: Pump | undefined;
  private readonly settlements = new Signal(false);
  private readonly wakes = new Signal<void>(undefined);

  constructor(
    modules: ModuleMap,
    private readonly store: RuntimeStorageWriter,
    private readonly storeSchema: StoreSchema,
    options: RunnerOptions = {},
  ) {
    const core = new Core(modules, store, storeSchema, options);
    this.core = core;
    this.local = core.registry.local;
    this.trace = core.trace;
    this.queries = new Queries(core);
    this.watches = new Watch(core, this.queries);
    this.changes = this.watches.changes;
    this.devtools = new Devtools(core, this.watches);
    this.mutations = new Mutations(core, {
      query: this.queries,
      watch: this.watches,
      kind: (ref) => this.kind(ref),
      wake: {
        scheduler: (delayMs) => this.pump?.wake(delayMs),
        remote: () => this.wakes.write(),
      },
    });
    const system = { allowInternal: true, auth: null } as const;
    const calls: RuntimeCalls = {
      kind: (ref) => this.kind(ref),
      action: (ref, args = {}) => this.act(ref, args, core.scope, system),
      mutation: (ref, args = {}) =>
        core.queue(() =>
          this.mutations.run(ref, checkObject(args), { ...system, argsChecked: true }),
        ),
      query: (ref, args = {}) => this.queries.run(ref, args, system),
    };
    this.pump = !core.remoteEnabled && core.mode !== "setup" ? new Pump(core, calls) : undefined;
    this.pump?.wake(0);
    const { merge } = store;
    const port =
      merge.field && merge.change
        ? new TracedMergeFieldPort(
            { manifest: merge.manifest, field: merge.field, change: merge.change },
            core.trace,
          )
        : undefined;
    this.merge = port;
    this.field = port && {
      open: (address, apply) =>
        openNativeFieldBackend(
          port,
          address,
          apply,
          (listener) => this.changes.subscribe(listener),
          (listener) => this.settlements.subscribe(listener),
        ),
      settled: (rejected) => this.settlements.write(rejected),
    };
  }

  readonly identity: Runner["identity"] = {
    read: () => this.partition().read(),
    write: (identityKey) =>
      this.core.queue(async () => {
        await this.partition().write(identityKey);
        this.invalidate(
          this.storeSchema.tables.map((table) => table.name),
          "local",
        );
      }),
  };

  readonly doc: NonNullable<Runner["doc"]> = {
    read: async (table, id, field) =>
      (await this.store.merge.materialize.read(table, id)).find(
        (candidate) => candidate.field === field && candidate.kind === "doc",
      )?.bytes,
  };

  readonly remote: NonNullable<Runner["remote"]> = {
    identity: { read: () => this.core.queue(async () => this.store.remote?.identity()) },
    scope: { write: () => this.watches.publish() },
    wake: this.wakes,
  };

  close(): void {
    this.pump?.stop();
  }

  async route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ): Promise<RunnerRoute> {
    const { core, store } = this;
    const detached = checkObject(args);
    if (kind !== "action") {
      const resolved = resolveFunctionAddress(ref, core.scope);
      const local = resolved.name.startsWith(LOCAL_FUNCTION_PREFIX);
      const declared =
        !local && resolved.scope.instancePath === ROOT_INSTANCE
          ? manifestFunction(core.manifest, resolved.name)
          : undefined;
      if (!local && core.manifest && resolved.scope.instancePath === ROOT_INSTANCE && !declared) {
        throw new Error(`unknown embedded function: ${resolved.name}`);
      }
      if (declared) {
        if (declared.kind !== kind) throw new Error(`${describeRef(ref)} is not a ${kind}`);
        if (declared.visibility !== "public") {
          throw new Error(
            `${describeRef(ref)} is internal and cannot be called from the public client.`,
          );
        }
        if (declared.placement === "remote") {
          const hosted = await mapHostedArguments(store, detached);
          return hosted === undefined
            ? { execution: "blocked" }
            : { execution: "hosted", args: hosted };
        }
      }
      const fn = await core.registry.resolve(resolved.scope, resolved.name);
      if (fn.kind !== kind) throw kindMismatch(fn, ref, kind);
      ensureVisible(fn, ref, {});
      await admitArgs(store, fn, detached);
      if (fn.placement === "replicated" || fn.placement === "local") {
        return { execution: "local", placement: fn.placement };
      }
    }
    const hosted = await mapHostedArguments(store, detached);
    return hosted === undefined ? { execution: "blocked" } : { execution: "hosted", args: hosted };
  }

  async query(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    return this.queries.run(ref, checkObject(args), options);
  }

  async mutation(
    ref: FunctionReference,
    args = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const detached = checkObject(args);
    return this.core.queue(() =>
      this.mutations.run(ref, detached, { ...options, argsChecked: true }),
    );
  }

  async action(ref: FunctionReference, args = {}, options: RunOptions = {}): Promise<unknown> {
    return this.act(ref, checkObject(args), this.core.scope, options);
  }

  async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const stored = await new FileWriter(this.core)._handleUpload(url, blob);
    this.watches.invalidate(Change.wholesale(STORAGE_TABLES));
    return stored;
  }

  invalidate(changedTables: string[], source: CommitSource): void {
    if (!changedTables.length) return;
    changeSpan(this.core.trace, source, changedTables);
    this.watches.invalidate(Change.wholesale(changedTables), source);
  }

  rerun(keys: string[]): void {
    void this.watches.rerunResults(keys);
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

  private partition(): NonNullable<RuntimeStorageWriter["identity"]> {
    const identity = this.store.identity;
    if (!identity) throw new Error("This runtime storage does not support identity partitions.");
    return identity;
  }

  private async kind(ref: FunctionReference): Promise<ScheduledFunctionKind> {
    const resolved = resolveFunctionAddress(ref, this.core.scope);
    const fn = await this.core.registry.resolve(resolved.scope, resolved.name);
    if (fn.placement === "local") {
      throw new Error(`${describeRef(ref)} is a local function and cannot be scheduled.`);
    }
    if (fn.kind !== "mutation" && fn.kind !== "action") {
      throw new Error(`${describeRef(ref)} cannot be scheduled locally.`);
    }
    return fn.kind;
  }

  private async act(
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope: RuntimeScope,
    options: RunOptions,
  ): Promise<unknown> {
    const { core, store, queries, mutations } = this;
    const resolved = resolveFunctionAddress(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    if (fn.kind !== "action") throw new Error(`${describeRef(ref)} is not an action`);
    ensureVisible(fn, ref, options);
    ensureSamePlacement(fn, ref, options.callerPlacement);
    const checked = validateArgs(fn, args);
    const nested = { ...options, allowInternal: true, callerPlacement: fn.placement };
    let ledgerOpen = true;
    const ledger = new Ledger(
      store,
      () => ledgerOpen && core.mode === "setup",
      (table, id) => this.devtools.deleteDocument(table, id),
      (table) => core.scope.schema.get(table)?.placement === "device",
    );
    const scheduler = (): Scheduler => {
      const inner = { ...options, allowInternal: true };
      return new Scheduler(
        core,
        {
          kind: (childRef) => this.kind(childRef),
          action: (childRef, childArgs = {}) =>
            this.act(childRef, childArgs, resolved.scope, inner),
          mutation: (childRef, childArgs = {}) =>
            core.queue(() =>
              mutations.run(childRef, childArgs, { ...inner, scope: resolved.scope }),
            ),
          query: (childRef, childArgs = {}) =>
            queries.run(childRef, childArgs, { ...inner, scope: resolved.scope }),
        },
        { wake: (delayMs) => this.pump?.wake(delayMs) },
      );
    };
    try {
      const result = await fn.handler(
        {
          auth: authService(options.auth ?? null),
          ledger,
          meta: {},
          runAction: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            fn.placement === "local"
              ? Promise.reject(new Error("Local actions cannot call nested actions."))
              : this.act(childRef, childArgs, resolved.scope, nested),
          runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            core.queue(() =>
              mutations.run(childRef, childArgs, { ...nested, scope: resolved.scope }),
            ),
          runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            queries.run(childRef, childArgs, { ...nested, scope: resolved.scope }),
          get scheduler() {
            if (fn.placement === "local") {
              throw new Error("Local actions cannot schedule functions.");
            }
            return scheduler();
          },
          get storage() {
            if (fn.placement === "local") {
              throw new Error("Local actions cannot access file storage.");
            }
            return new FileActions(core, {
              store: namespaceStore(store, resolved.scope.instancePath),
            });
          },
        },
        checked,
      );
      return validateReturn(fn, result);
    } finally {
      ledgerOpen = false;
    }
  }
}

class TracedMergeFieldPort implements MergeFieldPort {
  readonly manifest: MergeFieldPort["manifest"];
  readonly change: MergeFieldPort["change"];

  constructor(
    private readonly merge: MergeFieldPort,
    private readonly trace: Trace,
  ) {
    this.manifest = merge.manifest;
    this.change = merge.change;
  }

  field(at: FieldRef): MergeField {
    return new TracedMergeField(this.merge.field(at), this.trace);
  }
}

class TracedMergeField implements MergeField {
  constructor(
    private readonly field: MergeField,
    private readonly trace: Trace,
  ) {}

  has(): Promise<boolean> {
    return this.field.has();
  }

  read(request: string): Promise<string | undefined> {
    return this.field.read(request);
  }

  author(kind: MergeFieldKind, plan: string): Promise<MergeAuthorExecution> {
    return this.trace.span("storage.author", {}, () => this.field.author(kind, plan));
  }

  visibility(kind: MergeFieldKind, targetGroupId: MergeToken, visible: boolean) {
    return this.field.visibility(kind, targetGroupId, visible);
  }
}
