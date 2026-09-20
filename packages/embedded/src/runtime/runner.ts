import type { UserIdentity } from "convex/server";
import type {
  RemoteIdentity,
  RuntimeStorageWriter,
  ScheduledFunctionKind,
  StoreSchema,
} from "../storage/types";
import { callSafely } from "./call";
import { Change } from "./change";
import { checkObject } from "./codec";
import { namespaceStore, ROOT_INSTANCE } from "./components";
import type { ConnectionFrame } from "./connection";
import { changeSpan, createCore, type CommitSource, type CoreOptions } from "./core";
import { createDevtools, type RunnerDevtoolsRequest } from "./devtools";
import { authService, createQueryExecutor, type RunOptions } from "./execute";
import {
  openNativeFieldBackend,
  type FieldSettlementListener,
  type OpenMergeFieldBackend,
} from "./field";
import { createStorageService } from "./file";
import type { FunctionReference } from "./functions";
import { createLedgerReader } from "./ledger";
import { createMutationExecutor, type RunMutationOptions } from "./mutation";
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
} from "./registry";
import { createSchedulerPump, createSchedulerService, type SchedulerPump } from "./scheduler";
import type { RuntimeCalls } from "./service";
import type { Trace } from "./trace";
import {
  createWatch,
  type ChangeListener,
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
  RunnerDevtoolsMergeField,
  RunnerDevtoolsFunction,
  RunnerDevtoolsRequest,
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
  devtools(request: RunnerDevtoolsRequest): Promise<unknown>;
  close?(): void;
  readonly doc?: {
    read(table: string, id: string, field: string): Promise<ArrayBuffer | undefined>;
  };
  readonly field?: {
    open: OpenMergeFieldBackend;
    settled(rejected: boolean): void;
  };
  invalidate(changedTables: string[], source: CommitSource): void;
  rerun(keys: string[]): void;
  readonly trace: Trace;
  /** Every change that reached the store, with its source; local mechanics, never public. */
  readonly changes: { subscribe(listener: ChangeListener): StopOnUpdate };
  /** Connection frames a runtime produces elsewhere, such as a worker's replication loop. */
  readonly connection?: { subscribe(listener: (frame: ConnectionFrame) => void): StopOnUpdate };
  readonly remote?: {
    readonly identity: {
      read(): Promise<RemoteIdentity | undefined>;
    };
    readonly scope: {
      write(): Promise<void>;
    };
    readonly wake?: {
      subscribe(listener: () => void): StopOnUpdate;
    };
  };
  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate;
}

export function createRunner(
  modules: ModuleMap,
  store: RuntimeStorageWriter,
  storeSchema: StoreSchema,
  options: RunnerOptions = {},
): Runner {
  const core = createCore(modules, store, storeSchema, options);
  const query = createQueryExecutor(core);
  const watch = createWatch(core, query);
  const devtools = createDevtools(core, watch);
  const settlementListeners = new Set<FieldSettlementListener>();
  const remoteWakeListeners = new Set<() => void>();
  let pump: SchedulerPump = { stop: () => undefined, wake: () => undefined };

  const kind = async (ref: FunctionReference): Promise<ScheduledFunctionKind> => {
    const resolved = resolveFunctionAddress(ref, core.scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    if (fn.placement === "local") {
      throw new Error(`${describeRef(ref)} is a local function and cannot be scheduled.`);
    }
    if (fn.kind !== "mutation" && fn.kind !== "action") {
      throw new Error(`${describeRef(ref)} cannot be scheduled locally.`);
    }
    return fn.kind;
  };

  const mutation = createMutationExecutor(core, {
    query,
    watch,
    kind,
    wake: {
      scheduler: (delayMs) => pump.wake(delayMs),
      remote: () => {
        for (const listener of Array.from(remoteWakeListeners)) callSafely(listener);
      },
    },
  });

  const action = async (
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope = core.scope,
    options: RunOptions = {},
  ): Promise<unknown> => {
    const resolved = resolveFunctionAddress(ref, scope);
    const fn = await core.registry.resolve(resolved.scope, resolved.name);
    if (fn.kind !== "action") throw new Error(`${describeRef(ref)} is not an action`);
    ensureVisible(fn, ref, options);
    ensureSamePlacement(fn, ref, options.callerPlacement);
    const checked = validateArgs(fn, args);
    const nested = { ...options, allowInternal: true, callerPlacement: fn.placement };
    let ledgerOpen = true;
    const ledger = createLedgerReader(
      store,
      () => ledgerOpen && core.mode === "setup",
      (table, id) => devtools.deleteDocument(table, id),
      (table) => core.scope.schema.get(table)?.placement === "device",
    );
    try {
      const result = await fn.handler(
        {
          auth: authService(options.auth ?? null),
          ledger,
          meta: {},
          runAction: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            fn.placement === "local"
              ? Promise.reject(new Error("Local actions cannot call nested actions."))
              : action(childRef, childArgs, resolved.scope, nested),
          runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            core.queue(() =>
              mutation.run(childRef, childArgs, { ...nested, scope: resolved.scope }),
            ),
          runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            query.run(childRef, childArgs, { ...nested, scope: resolved.scope }),
          get scheduler() {
            if (fn.placement === "local") {
              throw new Error("Local actions cannot schedule functions.");
            }
            const inner = { ...options, allowInternal: true };
            return createSchedulerService(
              core,
              {
                kind,
                action: (childRef, childArgs = {}) =>
                  action(childRef, childArgs, resolved.scope, inner),
                mutation: (childRef, childArgs = {}) =>
                  core.queue(() =>
                    mutation.run(childRef, childArgs, { ...inner, scope: resolved.scope }),
                  ),
                query: (childRef, childArgs = {}) =>
                  query.run(childRef, childArgs, { ...inner, scope: resolved.scope }),
              },
              { wake: (delayMs) => pump.wake(delayMs) },
            );
          },
          get storage() {
            if (fn.placement === "local") {
              throw new Error("Local actions cannot access file storage.");
            }
            return createStorageService(core, "action", {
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
  };

  const system = { allowInternal: true, auth: null } as const;
  const calls: RuntimeCalls = {
    kind,
    action: (ref, args = {}) => action(ref, args, core.scope, system),
    mutation: (ref, args = {}) =>
      core.queue(() =>
        mutation.run(ref, checkObject(args), {
          ...system,
          argsChecked: true,
        }),
      ),
    query: (ref, args = {}) => query.run(ref, args, system),
  };
  if (!core.remoteEnabled && core.mode !== "setup") pump = createSchedulerPump(core, calls);
  pump.wake(0);

  const invalidate = (changedTables: string[], source: CommitSource): void => {
    if (!changedTables.length) return;
    changeSpan(core.trace, source, changedTables);
    watch.invalidate(Change.wholesale(changedTables), source);
  };

  const nativeField = store.nativeField;
  const field: Runner["field"] = nativeField
    ? {
        open: (address, apply) =>
          openNativeFieldBackend(
            {
              ...nativeField,
              mergeFieldAuthorExecute: (request, plan) =>
                core.trace.span("storage.author", {}, async () =>
                  nativeField.mergeFieldAuthorExecute(request, plan),
                ),
            },
            address,
            apply,
            watch.subscribe,
            (listener) => {
              settlementListeners.add(listener);
              return () => settlementListeners.delete(listener);
            },
          ),
        settled: (rejected) => {
          for (const listener of Array.from(settlementListeners)) {
            callSafely(() => listener(rejected));
          }
        },
      }
    : undefined;

  return {
    identity: {
      read: async () => {
        if (!store.identity) {
          throw new Error("This runtime storage does not support identity partitions.");
        }
        return await store.identity.read();
      },
      write: async (identityKey) => {
        const identity = store.identity;
        if (!identity) {
          throw new Error("This runtime storage does not support identity partitions.");
        }
        await core.queue(async () => {
          await identity.write(identityKey);
          invalidate(
            storeSchema.tables.map((table) => table.name),
            "local",
          );
        });
      },
    },
    local: core.registry.local,
    close: () => pump.stop(),
    async route(ref, args, kind) {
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
      return hosted === undefined
        ? { execution: "blocked" }
        : { execution: "hosted", args: hosted };
    },
    async query(ref, args = {}, options = {}) {
      return query.run(ref, checkObject(args), options);
    },
    async mutation(ref, args = {}, options = {}) {
      const detached = checkObject(args);
      return core.queue(() => mutation.run(ref, detached, { ...options, argsChecked: true }));
    },
    async action(ref, args = {}, options = {}) {
      return action(ref, checkObject(args), core.scope, options);
    },
    async upload(url, blob) {
      const stored = await createStorageService(core, "writer")._handleUpload(url, blob);
      watch.invalidate(Change.wholesale(STORAGE_TABLES));
      return stored;
    },
    async devtools(request) {
      const inspect = () =>
        core.trace.span("runtime.devtools", { request: request.kind }, () =>
          devtools.handle(request),
        );
      return request.kind === "patchDocument" ||
        request.kind === "deleteDocument" ||
        request.kind === "clearData"
        ? core.queue(inspect)
        : inspect();
    },
    doc: {
      read: async (table, id, field) => {
        const snapshot = (await store.merge.materialize.read(table, id)).find(
          (candidate) => candidate.field === field && candidate.kind === "doc",
        );
        return snapshot?.bytes;
      },
    },
    ...(field === undefined ? {} : { field }),
    invalidate,
    rerun: watch.rerun,
    remote: {
      identity: {
        read: async () => core.queue(async () => await store.remote?.identity()),
      },
      scope: {
        write: () => watch.publish(),
      },
      wake: {
        subscribe(listener) {
          remoteWakeListeners.add(listener);
          return () => {
            remoteWakeListeners.delete(listener);
          };
        },
      },
    },
    trace: core.trace,
    changes: { subscribe: watch.subscribe },
    watch: watch.open,
  };
}

const STORAGE_TABLES = ["_storage", "_pending_uploads", "_id_mappings"];
