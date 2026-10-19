import type { UserIdentity } from "convex/server";
import { Paths } from "./paths";
import type { Stand } from "../storage/call";
import { Objects } from "./objects";
import type { StoreBinding } from "../storage/binding";
import type { Ids } from "./doc";
import type { StoreSchema } from "../storage/types";
import { Entropy } from "../lib/entropy";
import { getWallTime } from "../lib/time";
import type { MergeFieldsByTable } from "./cache";
import {
  Registry,
  type LocalModuleMap,
  type ModuleMap,
  type RuntimeFunctionManifest,
  type RuntimeScope,
} from "./registry";
import { Trace } from "./trace";

export type InvalidationKey = string;
export type Stop = () => void;

export interface CoreOptions {
  localModules?: LocalModuleMap;
  moduleGraphHash?: string;
  manifest?: RuntimeFunctionManifest;
  remote?: boolean;
  trace?: Trace;
}

/**
 * Everything the executors share: the store, the schema, the function registry, diagnostics, and
 * the runner-wide entropy span. Built once
 * by the runner and handed to each executor whole.
 */
export class Core {
  readonly scope: RuntimeScope;
  readonly registry: Registry;
  readonly ids: Ids;
  readonly remoteEnabled: boolean;
  readonly moduleGraphHash: string;
  readonly tables: ReadonlySet<InvalidationKey>;
  readonly replicated: readonly string[];
  readonly mergeFields: MergeFieldsByTable;
  /**
   * The identity partition the store stands in, read in the store queue whenever it moves. Work
   * that began in one partition commits only while the store still stands in it.
   */
  partition: string | undefined;
  readonly objects: Objects;
  readonly trace: Trace;

  constructor(
    modules: ModuleMap,
    readonly store: StoreBinding,
    readonly schema: StoreSchema,
    options: CoreOptions,
  ) {
    this.registry = new Registry(modules, schema, options.localModules, options.manifest);
    this.ids = this.registry.ids;
    this.scope = this.registry.root;
    this.remoteEnabled = options.remote === true;
    this.moduleGraphHash = options.moduleGraphHash ?? schema.hash ?? "local";
    this.tables = new Set(this.scope.schema.keys());
    this.replicated = schema.tables
      .filter((table) => table.placement === "replicated")
      .map((table) => table.name);
    this.mergeFields = new Map(
      schema.tables.map((table) => [table.name, Paths.compile(table.mergeFields)]),
    );
    this.trace = options.trace ?? new Trace("runner");
    this.objects = new Objects(store.blob.url);
  }

  /**
   * The wall clock the core is handed with every exchange, which it compares a job's due time
   * with: an anchor advanced by the monotonic timer would drift from it across a sleep.
   */
  now(): number {
    return Math.trunc(getWallTime());
  }

  /** What a call run as `auth` needs of the store: its identity's partition. */
  stand(auth: UserIdentity | null | undefined): Stand {
    return { kind: "identity", ...(auth ? { token: auth.tokenIdentifier } : {}) };
  }

  entropy<T>(time: number, seed: string, run: () => T | Promise<T>): Promise<T> {
    return Entropy.process.run(time, seed, run);
  }

  settle(): Promise<void> {
    return Entropy.process.settle();
  }
}
