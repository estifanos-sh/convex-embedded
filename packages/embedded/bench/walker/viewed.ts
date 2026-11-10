/**
 * {@link Stated}: the index ranges and documents one `fields.view` of a record reads, at `n` and
 * `10n` records of history on its field, the component's own handlers (`fields.view`, `fields.fold`)
 * run over an in-memory store of its schema's indexes. Three devices take turns, each having seen
 * every row but the last `behind` records before it writes, a writer's counters `stride` apart as
 * its records' other fields take the rest, and a settle folds the log after every `every` records.
 */
import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { hashValue } from "../../src/lib/hash";
import { Row, Frontier, type Op } from "../../src/sequence/fold/row";
import { Id, Writer } from "../../src/sequence/id";
import type { Kind } from "../../src/sequence/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { fold, view } from "../../src/component/fields";
import schema from "../../src/component/schema";
import { Tail, type Tailed } from "../../src/component/sequenced/tail";
import { View } from "../../src/component/sequenced/view";
import { stamp, Writing } from "../../src/component/sequenced/writing";
import type { Stated } from "../../../../docs/spec/fields/log.yaml";

type Doc = Record<string, unknown> & { _id: string; _creationTime: number };
type Bound = {
  readonly field: string;
  readonly op: "eq" | "gt" | "gte" | "lt" | "lte";
  readonly value: unknown;
};

const PENDING = Object.freeze({ commitTs: true });

const NOTHING = hashValue(Domain.PLAIN, null);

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

class Counted {
  ranges = 0;
  documents = 0;
}

class Scan implements AsyncIterable<Doc> {
  #index = "by_creation_time";
  #bounds: Bound[] = [];
  #desc = false;

  constructor(
    private readonly store: Store,
    private readonly table: string,
  ) {}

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
        const order = compare(doc[field], value);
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
        const order = compare(a[field], b[field]);
        if (order !== 0) return this.#desc ? -order : order;
      }
      return 0;
    });
    for (const doc of held) {
      this.store.counted.documents += 1;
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

class Store {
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
      this.counted.documents += 1;
      return { ...held };
    },
    normalizeId: (table: string, id: string) => (id.startsWith(`${table}:`) ? id : null),
    insert: async (table: string, value: Record<string, unknown>) => {
      this.#created += 1;
      const _id = `${table}:${this.#created}`;
      const doc: Doc = { ...value, _id, _creationTime: this.#created };
      this.table(table).set(_id, doc);
      this.#written.add(doc);
      return _id;
    },
    patch: async (table: string, id: string, value: Record<string, unknown>) => {
      const doc = this.table(table).get(id);
      if (doc === undefined) throw new EmbeddedInvariantError(`viewed: no ${id}`);
      for (const [key, held] of Object.entries(value))
        if (held === undefined) Reflect.deleteProperty(doc, key);
        else doc[key] = held;
      this.#written.add(doc);
    },
    replace: async (table: string, id: string, value: Record<string, unknown>) => {
      const doc = this.table(table).get(id);
      if (doc === undefined) throw new EmbeddedInvariantError(`viewed: no ${id}`);
      const next: Doc = { ...value, _id: doc._id, _creationTime: doc._creationTime };
      this.table(table).set(id, next);
      this.#written.add(next);
    },
    delete: async (table: string, id: string) => {
      this.table(table).delete(id);
    },
    vars: { commitTs: PENDING },
  };

  table(name: string): Map<string, Doc> {
    const held = this.#tables.get(name) ?? new Map<string, Doc>();
    this.#tables.set(name, held);
    return held;
  }

  fields(table: string, index: string): string[] {
    if (index === "by_creation_time") return ["_creationTime"];
    const declared = Object.entries(schema.tables).find(([name]) => name === table)?.[1];
    const found = declared?.[" indexes"]().find(({ indexDescriptor }) => indexDescriptor === index);
    if (found === undefined) throw new EmbeddedInvariantError(`viewed: no index ${table}.${index}`);
    return [...found.fields, "_creationTime"];
  }

  async run<T>(
    body: (ctx: { db: Store["db"]; meta: unknown }, snapshot: bigint) => Promise<T>,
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
        };
      },
    };
    const out = await body({ db: this.db, meta }, snapshot);
    this.#ts += 1_000n;
    for (const doc of this.#written)
      for (const [key, held] of Object.entries(doc)) if (held === PENDING) doc[key] = this.#ts;
    this.#written.clear();
    return out;
  }
}

interface Shape {
  readonly name: string;
  readonly kind: Kind;
  readonly ops: (writer: Writer, counter: number, at: number, held: Id[]) => Op[];
}

const SHAPES: readonly Shape[] = [
  {
    name: "count",
    kind: { kind: "count" },
    ops: () => [{ path: [], form: { kind: "count", diff: 1 } }],
  },
  {
    name: "set",
    kind: { kind: "set" },
    ops: (_writer, _counter, at) => [
      {
        path: [],
        form: at % 3 === 2 ? { kind: "remove", value: at - 2 } : { kind: "add", value: at },
      },
    ],
  },
  {
    name: "map",
    kind: {
      kind: "map",
      fields: [
        ["a", { kind: "cell" }],
        ["b", { kind: "cell" }],
      ],
    },
    ops: (_writer, _counter, at) => [
      { path: [], form: { kind: "assign", key: at % 2 === 0 ? "a" : "b", value: at } },
    ],
  },
  {
    name: "list",
    kind: { kind: "list", item: { kind: "value" } },
    ops: (writer, counter, at, held) => {
      if (at % 3 === 2 && held.length > 0) {
        const gone = held.splice(0, 1);
        return [{ path: [], form: { kind: "retract", items: gone } }];
      }
      const first = new Id(writer, counter);
      const left = held.at(-1);
      held.push(first);
      return [
        {
          path: [],
          form: {
            kind: "place",
            parent: undefined,
            left,
            right: undefined,
            side: "right",
            first,
            values: [at],
          },
        },
      ];
    },
  },
];

const NESTED: Shape = {
  name: "nested",
  kind: {
    kind: "map",
    fields: [
      ["list", { kind: "list", item: { kind: "value" } }],
      ["cell", { kind: "cell" }],
    ],
  },
  ops: (writer, counter, at, held) => {
    if (at % 2 === 1) return [{ path: [{ key: "cell" }], form: { kind: "cell", value: at } }];
    const first = new Id(writer, counter);
    const left = held.at(-1);
    held.push(first);
    return [
      {
        path: [{ key: "list" }],
        form: {
          kind: "place",
          parent: undefined,
          left,
          right: undefined,
          side: "right",
          first,
          values: [at],
        },
      },
    ];
  },
};

const WRITERS = [0, 1, 2].map((at) => Writer.replica(`viewed writer ${at}`));
const OWNER = { table: "rows", rowId: "rows:1", name: "f" };

export class ViewCost {
  static readonly shapes = [...SHAPES, NESTED];

  static async run(
    shape: Shape,
    n: number,
    behind = 0,
    every = 1,
    stride = 1,
    last = 20,
  ): Promise<{ ranges: number; documents: number }> {
    const store = new Store();
    await store.run(async ({ db }) => {
      await db.insert("contracts", { wire: CURRENT_WIRE_CONTRACT_ID });
    });
    const field = `viewed ${shape.name}`;
    const counters = new Map<string, number>();
    const logged: (readonly [string, number])[] = [];
    const items: Id[] = [];
    const spent = { ranges: 0, documents: 0 };
    for (let at = 0; at < n; at++) {
      const writer = WRITERS[at % WRITERS.length];
      if (writer === undefined) throw new EmbeddedInvariantError("viewed: no writer");
      const counter = (counters.get(writer.hex) ?? 0) + stride;
      const frontier = new Frontier(
        WRITERS.flatMap((held) => {
          const seen =
            held.hex === writer.hex
              ? counter - stride
              : logged
                  .slice(0, Math.max(0, at - behind))
                  .reduce((high, [hex, at]) => (hex === held.hex ? Math.max(high, at) : high), 0);
          return seen === 0 ? [] : [[held, seen] as const];
        }),
      );
      counters.set(writer.hex, counter);
      logged.push([writer.hex, counter]);
      const ops = shape.ops(writer, counter, at, items);
      const authored = new Row(writer, counter, Number.MAX_SAFE_INTEGER, frontier, ops);
      store.counted = new Counted();
      const viewed: { readonly tail: Tailed } = await store.run(async (ctx) =>
        Reflect.apply(Reflect.get(view, "_handler"), view, [
          ctx,
          {
            field,
            kind: shape.kind,
            after: View.of(frontier).bytes,
            entered: false,
            row: authored.encode().slice().buffer,
          },
        ]),
      );
      if (at >= n - last) {
        spent.ranges += store.counted.ranges;
        spent.documents += store.counted.documents;
      }
      await store.run(async ({ db }, snapshot) => {
        const row = new Row(writer, counter, stamp(snapshot), frontier, ops);
        const tail = Tail.decode(viewed.tail);
        const writing: Writing = Reflect.construct(Writing, [db, snapshot]);
        await writing.render(
          { field, kind: shape.kind, started: false, owner: OWNER },
          row,
          at + 1,
          tail,
        );
      });
      for (let more = (at + 1) % every === 0; more;) {
        const folded: { readonly more: boolean } = await store.run(async (ctx) =>
          Reflect.apply(Reflect.get(fold, "_handler"), fold, [
            ctx,
            { field, kind: shape.kind, seen: NOTHING },
          ]),
        );
        more = folded.more;
      }
    }
    return { ranges: spent.ranges / last, documents: spent.documents / last };
  }
}
