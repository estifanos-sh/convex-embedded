import type { CommitResult, RuntimeStorageWriter, StoreSchema } from "../storage/types";
import type { RunnerMode } from "../storage/candidate";
import { withEntropy } from "../lib/entropy";
import type { MergeFieldsByTable } from "./cache";
import { invalidationKey } from "./components";
import type { UploadUrl } from "./file";
import type { Trace } from "./trace";
import {
  createFunctionRegistry,
  createRootScope,
  type FunctionRegistry,
  type LocalModuleMap,
  type ModuleMap,
  type RuntimeFunctionManifest,
  type RuntimeScope,
} from "./registry";
import { createTrace, type Trace, type TraceOptions } from "./trace";

export type InvalidationKey = string;
export type Stop = () => void;

export interface CoreOptions {
  deferNotify?(this: void, run: () => void): void;
  trace?: TraceOptions;
  localModules?: LocalModuleMap;
  mode?: RunnerMode;
  moduleGraphHash?: string;
  manifest?: RuntimeFunctionManifest;
  remote?: boolean;
  trace?: Trace;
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
  readonly trace: Trace;
  table(this: void, name: string): StoreSchema["tables"][number] | undefined;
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
  const defer = options.deferNotify ?? ((run: () => void) => run());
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
    trace: createTrace("runner", options.trace),
    table: (name) => tables.get(name),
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

export type CommitSource = "local" | "remote" | "cache";

/** Traces one store commit; the span names the tables it changed once the commit returns. */
export function commitSpan<T extends Pick<CommitResult, "changedTables" | "commitSeq">>(
  trace: Trace,
  counts: { writes: number; deletes: number },
  run: () => Promise<T>,
): Promise<T> {
  return trace.span("store.commit", { source: "local", ...counts }, async (live) => {
    const commit = await run();
    live.set({ commit_seq: commit.commitSeq, tables: commit.changedTables });
    return commit;
  });
}

/** Records a change that reached the store outside `commitSpan`: a remote apply, a cache serve. */
export function changeSpan(
  trace: Trace,
  source: CommitSource,
  tables: readonly string[],
  counts: { writes?: number; deletes?: number } = {},
): void {
  trace.close(trace.open("store.commit", { source, tables: [...tables], ...counts }));
}

function settled<T>(task: () => Promise<T>): Promise<T> {
  try {
    return task();
  } catch (error) {
    return Promise.reject(error);
  }
}
