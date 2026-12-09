import type { Stand } from "../storage/call";
import { Objects } from "./objects";
import type { StorePort } from "../storage/port";
import type { StoreSchema } from "../storage/types";
import { getWallTime } from "../lib/time";
import type { Functions } from "./described";
import { tables, type Schema } from "./tables";
import { Trace } from "./trace";

export type InvalidationKey = string;
export type Stop = () => void;

export interface Layout {
  readonly schema: StoreSchema;
  readonly schemas: Schema;
  readonly tables: ReadonlySet<InvalidationKey>;
  readonly replicated: readonly string[];
}

export interface CoreOptions {
  functions: Functions;
  remote?: boolean;
  trace?: Trace;
}

/**
 * What the host's runner shares: the store, the schema, the application's functions as the
 * core's engine holds them, and diagnostics. Built once by the runner and handed to each part.
 */
export class Core {
  readonly functions: Functions;
  readonly remoteEnabled: boolean;
  readonly objects: Objects;
  readonly trace: Trace;
  #layout: Promise<Layout> | undefined;

  constructor(
    readonly store: StorePort,
    private readonly schema: () => Promise<StoreSchema>,
    options: CoreOptions,
  ) {
    this.functions = options.functions;
    this.remoteEnabled = options.remote === true;
    this.trace = options.trace ?? new Trace("runner");
    this.objects = new Objects(store.blob.url);
    store.watch.leased((held, released) => {
      this.objects.hold(held);
      this.objects.release(released);
    });
  }

  get layout(): Promise<Layout> {
    this.#layout ??= this.schema().then((schema) => {
      const schemas = tables({
        ...schema,
        tables: schema.tables.filter((table) => !table.name.startsWith("__e_")),
      });
      return {
        schema,
        schemas,
        tables: new Set(schemas.keys()),
        replicated: schema.tables
          .filter((table) => table.placement === "replicated")
          .map((table) => table.name),
      };
    });
    return this.#layout;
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
