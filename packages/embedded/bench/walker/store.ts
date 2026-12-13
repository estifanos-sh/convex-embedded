/**
 * The component's tables in memory, each query a scan of its schema's index order, counting the
 * ranges and documents a call reads; a call's commit timestamp is stamped on what it wrote as it
 * ends, and each call runs at a snapshot past the last.
 */
import type { SystemTableNames, WithoutSystemFields } from "convex/server";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { DocumentSize } from "../../src/lib/size";
import schema from "../../src/component/schema";
import type { Doc as Row, Id, TableNames } from "../../src/component/_generated/dataModel";

type Doc = Record<string, unknown> & { _id: string; _creationTime: number };
type Bound = {
  readonly field: string;
  readonly op: "eq" | "gt" | "gte" | "lt" | "lte";
  readonly value: unknown;
};

const PENDING = Object.freeze({ commitTs: true });

const RANK = (value: unknown): number => {
  if (value === undefined) return 0;
  if (value === null) return 1;
  if (value === PENDING) return 9;
  if (typeof value === "bigint") return 2;
  if (typeof value === "number") return 3;
  if (typeof value === "boolean") return 4;
  if (typeof value === "string") return 5;
  if (value instanceof ArrayBuffer) return 6;
  if (Array.isArray(value)) return 7;
  return 8;
};

const compare = (a: unknown, b: unknown): number => {
  const [ra, rb] = [RANK(a), RANK(b)];
  if (ra !== rb) return ra - rb;
  if (typeof a === "bigint" && typeof b === "bigint") return a < b ? -1 : a > b ? 1 : 0;
  if (typeof a === "number" && typeof b === "number") return a - b;
  if (typeof a === "boolean" && typeof b === "boolean") return Number(a) - Number(b);
  if (typeof a === "string" && typeof b === "string") return a < b ? -1 : a > b ? 1 : 0;
  if (a instanceof ArrayBuffer && b instanceof ArrayBuffer) {
    const [x, y] = [new Uint8Array(a), new Uint8Array(b)];
    for (let at = 0; at < Math.min(x.length, y.length); at++)
      if (x[at] !== y[at]) return (x[at] ?? 0) - (y[at] ?? 0);
    return x.length - y.length;
  }
  return 0;
};

export class Counted {
  ranges = 0;
  documents = 0;
  bytes = 0;
  readonly tables = new Map<string, number>();
  /** The documents read by table. */
  readonly read = new Map<string, number>();

  add(table: string, doc: Doc): void {
    const bytes = DocumentSize.value(doc);
    this.documents += 1;
    this.bytes += bytes;
    this.tables.set(table, (this.tables.get(table) ?? 0) + bytes);
    this.read.set(table, (this.read.get(table) ?? 0) + 1);
  }
}

class Scan implements AsyncIterable<Doc> {
  #index = "by_creation_time";
  #bounds: Bound[] = [];
  #desc = false;

  constructor(
    private readonly store: Store,
    private readonly table: string,
  ) {}

  /** An index field's value, a dotted path reading a nested field as Convex's index does. */
  static field(this: void, doc: Doc, path: string): unknown {
    return path.split(".").reduce<unknown>((at, key) => Reflect.get(Object(at), key), doc);
  }

  withIndex(index: string, range?: (q: unknown) => unknown): this {
    this.#index = index;
    const bounds = this.#bounds;
    const builder = {
      eq: (field: string, value: unknown) => (bounds.push({ field, op: "eq", value }), builder),
      gt: (field: string, value: unknown) => (bounds.push({ field, op: "gt", value }), builder),
      gte: (field: string, value: unknown) => (bounds.push({ field, op: "gte", value }), builder),
      lt: (field: string, value: unknown) => (bounds.push({ field, op: "lt", value }), builder),
      lte: (field: string, value: unknown) => (bounds.push({ field, op: "lte", value }), builder),
    };
    range?.(builder);
    return this;
  }

  order(order: "asc" | "desc"): this {
    this.#desc = order === "desc";
    return this;
  }

  async *[Symbol.asyncIterator](): AsyncGenerator<Doc> {
    this.store.counted.ranges += 1;
    const fields = this.store.fields(this.table, this.#index);
    const held = [...this.store.table(this.table).values()].filter((doc) =>
      this.#bounds.every(({ field, op, value }) => {
        const order = compare(Scan.field(doc, field), value);
        return op === "eq"
          ? order === 0
          : op === "gt"
            ? order > 0
            : op === "gte"
              ? order >= 0
              : op === "lt"
                ? order < 0
                : order <= 0;
      }),
    );
    held.sort((a, b) => {
      for (const field of fields) {
        const order = compare(Scan.field(a, field), Scan.field(b, field));
        if (order !== 0) return this.#desc ? -order : order;
      }
      return 0;
    });
    for (const doc of held) {
      this.store.counted.add(this.table, doc);
      yield { ...doc };
    }
  }

  async first(): Promise<Doc | null> {
    for await (const doc of this) return doc;
    return null;
  }

  async unique(): Promise<Doc | null> {
    return await this.first();
  }

  async collect(): Promise<Doc[]> {
    const out: Doc[] = [];
    for await (const doc of this) out.push(doc);
    return out;
  }

  async take(n: number): Promise<Doc[]> {
    const out: Doc[] = [];
    for await (const doc of this) {
      if (out.length >= n) break;
      out.push(doc);
    }
    return out;
  }
}

export class Store {
  readonly #tables = new Map<string, Map<string, Doc>>();
  readonly #written = new Set<Doc>();
  #created = 0;
  #ts = 1_000_000n;
  counted = new Counted();

  readonly db = {
    query: (table: string) => new Scan(this, table),
    get: async (table: string, id?: string) => {
      this.counted.ranges += 1;
      const name = id === undefined ? table.split(":")[0] : table;
      const held = this.table(name ?? "").get(id ?? table);
      if (held === undefined) return null;
      this.counted.add(name ?? "", held);
      return { ...held };
    },
    normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
    insert: async <T extends TableNames>(
      table: T,
      value: WithoutSystemFields<Row<T>>,
    ): Promise<Id<T>> => {
      this.#created += 1;
      const _id = `${table}:${this.#created}`;
      if (!Store.#names(table, _id)) throw new EmbeddedInvariantError(`store: ${_id}`);
      const doc: Doc = { ...value, _id, _creationTime: this.#created };
      this.table(table).set(_id, doc);
      this.#written.add(doc);
      return _id;
    },
    patch: async <T extends TableNames>(
      table: T,
      id: Id<T>,
      value: Partial<WithoutSystemFields<Row<T>>>,
    ) => {
      const doc = this.table(table).get(id);
      if (doc === undefined) throw new EmbeddedInvariantError(`store: no ${id}`);
      for (const [key, held] of Object.entries(value))
        if (held === undefined) Reflect.deleteProperty(doc, key);
        else doc[key] = held;
      this.#written.add(doc);
    },
    replace: async <T extends TableNames>(
      table: T,
      id: Id<T>,
      value: WithoutSystemFields<Row<T>>,
    ) => {
      const doc = this.table(table).get(id);
      if (doc === undefined) throw new EmbeddedInvariantError(`store: no ${id}`);
      const next: Doc = { ...value, _id: doc._id, _creationTime: doc._creationTime };
      this.table(table).set(id, next);
      this.#written.add(next);
    },
    delete: async (table: string, id: string) => {
      this.table(table).delete(id);
    },
    vars: { commitTs: PENDING },
  };

  /** Whether `id` is an id this store minted in `table`, as Convex's `normalizeId` answers. */
  static #names<T extends TableNames | SystemTableNames>(table: T, id: string): id is Id<T> {
    return id.startsWith(`${table}:`);
  }

  table(name: string): Map<string, Doc> {
    const held = this.#tables.get(name) ?? new Map<string, Doc>();
    this.#tables.set(name, held);
    return held;
  }

  fields(table: string, index: string): string[] {
    if (index === "by_creation_time") return ["_creationTime"];
    const declared = Object.entries(schema.tables).find(([name]) => name === table)?.[1];
    const found = declared?.[" indexes"]().find(({ indexDescriptor }) => indexDescriptor === index);
    if (found === undefined) throw new EmbeddedInvariantError(`store: no index ${table}.${index}`);
    return [...found.fields, "_creationTime"];
  }

  async run<T>(
    body: (
      ctx: { db: Store["db"]; meta: unknown; scheduler: unknown },
      snapshot: bigint,
    ) => Promise<T>,
  ): Promise<T> {
    const snapshot = this.#ts;
    const meta = {
      getSnapshotTs: () => snapshot,
      getTransactionMetrics: async () => {
        const left = { used: 0, remaining: Number.MAX_SAFE_INTEGER };
        return {
          bytesRead: left,
          bytesWritten: left,
          databaseQueries: left,
          documentsRead: left,
          documentsWritten: left,
          functionsScheduled: left,
          scheduledFunctionArgsBytes: left,
          filesWritten: left,
          fileWriteBytes: left,
        };
      },
    };
    const scheduler = { runAfter: async () => `job:${snapshot}` };
    const out = await body({ db: this.db, meta, scheduler }, snapshot);
    this.#ts += 1_000n;
    for (const doc of this.#written)
      for (const [key, held] of Object.entries(doc)) if (held === PENDING) doc[key] = this.#ts;
    this.#written.clear();
    return out;
  }
}
