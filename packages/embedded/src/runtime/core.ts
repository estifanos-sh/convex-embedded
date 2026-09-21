import type { CommitResult, RuntimeStorageWriter, StoreSchema, TableDef } from "../storage/types";
import type { RunnerMode } from "../storage/candidate";
import { withEntropy } from "../lib/entropy";
import { getTimerTime } from "../lib/time";
import type { MergeFieldsByTable } from "./cache";
import type { CommitSource } from "./change";
import { invalidationKey } from "./components";
import type { UploadUrl } from "./file";
import {
  Registry,
  rootScope,
  type LocalModuleMap,
  type ModuleMap,
  type RuntimeFunctionManifest,
  type RuntimeScope,
} from "./registry";
import { Trace } from "./trace";

export type InvalidationKey = string;
export type Stop = () => void;

export interface CoreOptions {
  deferNotify?(this: void, run: () => void): void;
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
export class Core {
  readonly scope: RuntimeScope;
  readonly registry: Registry;
  readonly mode: RunnerMode;
  readonly remoteEnabled: boolean;
  readonly moduleGraphHash: string;
  readonly manifest: RuntimeFunctionManifest | undefined;
  readonly tables: ReadonlySet<InvalidationKey>;
  readonly replicated: readonly string[];
  readonly mergeFields: MergeFieldsByTable;
  readonly uploads = new Map<string, UploadUrl>();
  readonly objects = new Map<string, string>();
  readonly cache: CacheCounters = { entries: new Set(), serves: 0, misses: 0, foreign: 0 };
  readonly trace: Trace;
  readonly defer: (run: () => void) => void;
  private readonly defs: Map<string, TableDef>;
  private queued: Promise<void> | null = null;
  private span: Promise<void> | null = null;
  // The store clock read once and advanced by the timer, so schedule times stay monotonic.
  private readonly anchor: { absolute: number; timer: number };

  constructor(
    modules: ModuleMap,
    readonly store: RuntimeStorageWriter,
    readonly schema: StoreSchema,
    options: CoreOptions,
  ) {
    this.scope = rootScope(modules, schema);
    this.registry = new Registry(options.localModules);
    this.mode = options.mode ?? "active";
    this.remoteEnabled = options.remote === true;
    this.moduleGraphHash = options.moduleGraphHash ?? schema.hash ?? "local";
    this.manifest = options.manifest;
    this.defs = new Map(schema.tables.map((table) => [table.name, table]));
    this.tables = new Set(
      [...this.scope.schema.keys()].map((table) => invalidationKey(this.scope.instancePath, table)),
    );
    this.replicated = schema.tables
      .filter((table) => table.placement === "replicated")
      .map((table) => table.name);
    this.mergeFields = new Map(
      schema.tables.map((table) => [
        table.name,
        new Set((table.mergeFields ?? []).map((field) => field.field)),
      ]),
    );
    this.trace = options.trace ?? new Trace("runner");
    this.defer = options.deferNotify ?? ((run) => run());
    this.anchor = { absolute: store.clock.read(), timer: getTimerTime() };
  }

  table(name: string): TableDef | undefined {
    return this.defs.get(name);
  }

  /** The store clock as the scheduler reads it: anchored once, advanced by the timer. */
  now(): number {
    return Math.trunc(this.anchor.absolute + (getTimerTime() - this.anchor.timer));
  }

  queue<T>(task: () => Promise<T>): Promise<T> {
    const previous = this.queued;
    const run = previous ? previous.then(task, task) : settled(task);
    const next = run.then(
      () => undefined,
      () => undefined,
    );
    this.queued = next;
    void next.then(() => {
      if (this.queued === next) this.queued = null;
    });
    return run;
  }

  async entropy<T>(time: number, seed: string, run: () => T | Promise<T>): Promise<T> {
    let release!: () => void;
    const span = new Promise<void>((resolve) => (release = resolve));
    this.span = span;
    try {
      return await withEntropy(time, seed, run);
    } finally {
      release();
      if (this.span === span) this.span = null;
    }
  }

  async settle(): Promise<void> {
    while (this.span) await this.span;
  }
}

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
