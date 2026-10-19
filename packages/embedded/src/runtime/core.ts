import { Paths } from "./paths";
import type { Stand } from "../storage/call";
import { Objects } from "./objects";
import type { StoreBinding } from "../storage/binding";
import type { StoreSchema } from "../storage/types";
import { getWallTime } from "../lib/time";
import type { MergeFieldsByTable } from "./cache";
import type { Functions } from "./described";
import { tables, type Schema } from "./tables";
import { Trace } from "./trace";

export type InvalidationKey = string;
export type Stop = () => void;

export interface CoreOptions {
  functions: Functions;
  moduleGraphHash?: string;
  remote?: boolean;
  trace?: Trace;
}

/**
 * What the host's runner shares: the store, the schema, the application's functions as the
 * core's engine holds them, and diagnostics. Built once by the runner and handed to each part.
 */
export class Core {
  readonly functions: Functions;
  readonly schemas: Schema;
  readonly remoteEnabled: boolean;
  readonly moduleGraphHash: string;
  readonly tables: ReadonlySet<InvalidationKey>;
  readonly replicated: readonly string[];
  readonly mergeFields: MergeFieldsByTable;
  readonly objects: Objects;
  readonly trace: Trace;

  constructor(
    readonly store: StoreBinding,
    readonly schema: StoreSchema,
    options: CoreOptions,
  ) {
    this.functions = options.functions;
    this.schemas = tables({
      ...schema,
      tables: schema.tables.filter((table) => !table.name.startsWith("__e_")),
    });
    this.remoteEnabled = options.remote === true;
    this.moduleGraphHash = options.moduleGraphHash ?? schema.hash ?? "local";
    this.tables = new Set(this.schemas.keys());
    this.replicated = schema.tables
      .filter((table) => table.placement === "replicated")
      .map((table) => table.name);
    this.mergeFields = new Map(
      schema.tables.map((table) => [table.name, Paths.compile(table.mergeFields)]),
    );
    this.trace = options.trace ?? new Trace("runner");
    this.objects = new Objects(store.blob.url);
  }

  /** The wall clock the core is handed with every exchange. */
  now(): number {
    return Math.trunc(getWallTime());
  }

  /** What a call made as the token provider `provider` needs of the store: its identity admitted. */
  stand(provider: number | undefined): Stand {
    return provider === undefined ? { kind: "any" } : { kind: "provider", provider };
  }
}
