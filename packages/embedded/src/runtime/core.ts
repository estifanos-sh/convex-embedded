import type { RuntimeStorageWriter, StoreSchema } from "../storage/types";
import type { RunnerMode } from "../storage/candidate";
import { errorMessage } from "../lib/error";
import { withEntropy } from "../lib/entropy";
import { getElapsedTime, getTimerTime } from "../lib/time";
import type { MergeFieldsByTable } from "./cache";
import { callSafely } from "./call";
import { invalidationKey } from "./components";
import type { DiagnosticEvent, DiagnosticEventListener, EmbeddedSpanEvent } from "./events";
import type { UploadUrl } from "./file";
import {
  createFunctionRegistry,
  createRootScope,
  type FunctionRegistry,
  type LocalModuleMap,
  type ModuleMap,
  type RuntimeFunctionManifest,
  type RuntimeScope,
} from "./registry";

export type InvalidationKey = string;
export type Stop = () => void;

export interface CoreOptions {
  deferNotify?(this: void, run: () => void): void;
  emit?: DiagnosticEventListener;
  hasEventListeners?(): boolean;
  localModules?: LocalModuleMap;
  mode?: RunnerMode;
  moduleGraphHash?: string;
  manifest?: RuntimeFunctionManifest;
  remote?: boolean;
}

export interface CacheCounters {
  entries: Set<string>;
  serves: number;
  misses: number;
  foreign: number;
}

/**
 * Everything the executors share: the store, the schema, the function registry, diagnostics, and
 * the two runner-wide serialization points (the mutation queue and the entropy span). Built once
 * by the runner and handed to each executor whole.
 */
export interface Core {
  readonly store: RuntimeStorageWriter;
  readonly schema: StoreSchema;
  readonly scope: RuntimeScope;
  readonly registry: FunctionRegistry;
  readonly mode: RunnerMode;
  readonly remoteEnabled: boolean;
  readonly moduleGraphHash: string;
  readonly manifest: RuntimeFunctionManifest | undefined;
  readonly tables: ReadonlySet<InvalidationKey>;
  readonly replicated: readonly string[];
  readonly mergeFields: MergeFieldsByTable;
  readonly uploads: Map<string, UploadUrl>;
  readonly objects: Map<string, string>;
  readonly cache: CacheCounters;
  readonly listening: boolean;
  readonly events: { subscribe(this: void, listener: DiagnosticEventListener): Stop };
  table(this: void, name: string): StoreSchema["tables"][number] | undefined;
  emit(this: void, event: DiagnosticEvent): void;
  span<T>(this: void, name: string, run: () => Promise<T>): Promise<T>;
  defer(this: void, run: () => void): void;
  queue<T>(this: void, task: () => Promise<T>): Promise<T>;
  entropy<T>(this: void, time: number, seed: string, run: () => T | Promise<T>): Promise<T>;
  settle(this: void): Promise<void>;
}

export function createCore(
  modules: ModuleMap,
  store: RuntimeStorageWriter,
  schema: StoreSchema,
  options: CoreOptions,
): Core {
  const scope = createRootScope(modules, schema);
  const tables = new Map(schema.tables.map((table) => [table.name, table]));
  const listeners = new Set<DiagnosticEventListener>();
  const defer = options.deferNotify ?? ((run: () => void) => run());
  let nextSpanId = 1;
  let queued: Promise<void> | null = null;
  let entropySpan: Promise<void> | null = null;

  const core: Core = {
    store,
    schema,
    scope,
    registry: createFunctionRegistry({ localModules: options.localModules }),
    mode: options.mode ?? "active",
    remoteEnabled: options.remote === true,
    moduleGraphHash: options.moduleGraphHash ?? schema.hash ?? "local",
    manifest: options.manifest,
    tables: new Set(
      [...scope.schema.keys()].map((table) => invalidationKey(scope.instancePath, table)),
    ),
    replicated: schema.tables
      .filter((table) => table.placement === "replicated")
      .map((table) => table.name),
    mergeFields: new Map(
      schema.tables.map((table) => [
        table.name,
        new Set((table.mergeFields ?? []).map((field) => field.field)),
      ]),
    ),
    uploads: new Map(),
    objects: new Map(),
    cache: { entries: new Set(), serves: 0, misses: 0, foreign: 0 },
    get listening() {
      return (
        listeners.size > 0 ||
        options.hasEventListeners?.() === true ||
        (options.hasEventListeners === undefined && options.emit !== undefined)
      );
    },
    events: {
      subscribe(listener) {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
    },
    table: (name) => tables.get(name),
    emit(event) {
      if (!core.listening) return;
      callSafely(() => options.emit?.(event));
      for (const listener of Array.from(listeners)) callSafely(() => listener(event));
    },
    async span(name, run) {
      if (!core.listening) return run();
      const id = `runner:${nextSpanId}`;
      nextSpanId += 1;
      const startedAt = getTimerTime();
      core.emit({ at: startedAt, id, name, phase: "start", type: "span" });
      const finish = (error?: unknown): void =>
        core.emit({
          at: getTimerTime(),
          durationMs: getElapsedTime(startedAt),
          ...(error === undefined ? {} : { error: errorMessage(error) }),
          id,
          name,
          phase: "finish",
          type: "span",
        } satisfies EmbeddedSpanEvent);
      try {
        const result = await run();
        finish();
        return result;
      } catch (error) {
        finish(error);
        throw error;
      }
    },
    defer,
    queue(task) {
      const previous = queued;
      const run = previous ? previous.then(task, task) : settled(task);
      const next = run.then(
        () => undefined,
        () => undefined,
      );
      queued = next;
      void next.then(() => {
        if (queued === next) queued = null;
      });
      return run;
    },
    async entropy(time, seed, run) {
      let release!: () => void;
      const span = new Promise<void>((resolve) => (release = resolve));
      entropySpan = span;
      try {
        return await withEntropy(time, seed, run);
      } finally {
        release();
        if (entropySpan === span) entropySpan = null;
      }
    },
    async settle() {
      while (entropySpan) await entropySpan;
    },
  };
  return core;
}

function settled<T>(task: () => Promise<T>): Promise<T> {
  try {
    return task();
  } catch (error) {
    return Promise.reject(error);
  }
}
