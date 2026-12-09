/**
 * {@link Slices}: a reset (`Reset.step`) clearing `d` and `10d` rows over a counted model of
 * Convex's index, whose deletes leave tombstones a later read walks past (convex-backend
 * `INDEX_RETENTION_DELAY`) and whose transaction metrics count each delete as Convex does (a read of
 * the row and a write). Counts the tombstones each slice's read walks before the first row it
 * deletes: the index position it starts from, past what the slices before it deleted.
 */
import { Limit } from "../../src/lib/limit";
import { Reset } from "../../src/component/reset";
import { CLEARED } from "../../src/component/stamp";
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { SystemTableNames, WithoutSystemFields } from "convex/server";
import type { Doc as Row, Id, TableNames } from "../../src/component/_generated/dataModel";
import type { Slices } from "../../../../docs/spec/sync/reset.md";

interface Doc {
  readonly _id: string;
  readonly _creationTime: number;
  [field: string]: unknown;
}

interface Entry {
  doc: Doc;
  gone: boolean;
}

/** One table's `by_creation_time` index: tombstones stay where their rows were. */
class Index {
  readonly entries: Entry[] = [];

  /** The first entry at or past `time`, as Convex's index seeks it. */
  seek(time: number): number {
    let low = 0;
    let high = this.entries.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if ((this.entries[mid]?.doc._creationTime ?? 0) < time) low = mid + 1;
      else high = mid;
    }
    return low;
  }
}

class Model {
  readonly tables = new Map<string, Index>();
  readonly #where = new Map<string, Entry>();
  #clock = 0;
  read = 0;
  written = 0;
  walked = 0;

  index(table: string): Index {
    const held = this.tables.get(table) ?? new Index();
    this.tables.set(table, held);
    return held;
  }

  insert<T extends TableNames>(table: T, fields: WithoutSystemFields<Row<T>>): Id<T> {
    const _id = this.#mint(table);
    const doc: Doc = { ...fields, _id, _creationTime: this.#clock };
    const entry = { doc, gone: false };
    this.index(table).entries.push(entry);
    this.#where.set(doc._id, entry);
    return _id;
  }

  /** A scheduled job's id, as `scheduler.runAfter` answers it. */
  job(): Id<"_scheduled_functions"> {
    return this.#mint("_scheduled_functions");
  }

  #mint<T extends TableNames | SystemTableNames>(table: T): Id<T> {
    this.#clock += 1;
    const id = `${table}:${this.#clock}`;
    if (!Model.#names(table, id)) throw new EmbeddedInvariantError(`sliced: ${id}`);
    return id;
  }

  /** Whether `id` is an id this model minted in `table`, as Convex's `normalizeId` answers. */
  static #names<T extends TableNames | SystemTableNames>(table: T, id: string): id is Id<T> {
    return id.startsWith(`${table}:`);
  }

  first(table: string): Doc | null {
    return this.index(table).entries.find(({ gone }) => !gone)?.doc ?? null;
  }

  async *scan(table: string, time: number): AsyncGenerator<Doc> {
    const { entries } = this.index(table);
    for (let at = this.index(table).seek(time); at < entries.length; at += 1) {
      const entry = entries[at];
      if (entry === undefined) continue;
      if (entry.gone) {
        this.walked += 1;
        continue;
      }
      this.read += 1;
      yield entry.doc;
    }
  }

  get ctx(): object {
    const query = (table: string) => ({
      first: async () => this.first(table),
      [Symbol.asyncIterator]: () => this.scan(table, Number.NEGATIVE_INFINITY),
      withIndex: (index: string, range: (q: object) => object) => {
        if (index !== "by_creation_time")
          throw new EmbeddedInvariantError(`sliced: an index ${index}`);
        let time = Number.NEGATIVE_INFINITY;
        const q = {
          gte: (_: string, value: number) => {
            time = value;
            return q;
          },
        };
        range(q);
        return this.scan(table, time);
      },
    });
    const replace = (id: string, fields: Record<string, unknown>): void => {
      const entry = this.#where.get(id);
      if (entry === undefined) throw new EmbeddedInvariantError(`sliced: no row ${id}`);
      entry.doc = { ...fields, _id: entry.doc._id, _creationTime: entry.doc._creationTime };
    };
    return {
      db: {
        query,
        insert: async <T extends TableNames>(table: T, fields: WithoutSystemFields<Row<T>>) =>
          this.insert(table, fields),
        replace: async (_: string, id: string, fields: Record<string, unknown>) =>
          replace(id, fields),
        patch: async (_: string, id: string, fields: Record<string, unknown>) => {
          const entry = this.#where.get(id);
          if (entry !== undefined) replace(id, { ...entry.doc, ...fields });
        },
        delete: async (id: string) => {
          const entry = this.#where.get(id);
          if (entry === undefined || entry.gone) throw new EmbeddedInvariantError(`sliced: ${id}`);
          entry.gone = true;
          this.read += 1;
          this.written += 1;
        },
      },
      scheduler: {
        runAfter: async () => this.job(),
      },
      meta: {
        getTransactionMetrics: async () =>
          Object.fromEntries(
            Limit.METRICS.map((metric) => {
              const used =
                metric === "documentsRead"
                  ? this.read
                  : metric === "documentsWritten"
                    ? this.written
                    : 0;
              return [metric, { used, remaining: Limit.OF[metric] - used }];
            }),
          ),
      },
    };
  }
}

export class SliceCost {
  static async run(rows: number): Promise<{ slices: number; most: number; walked: number }> {
    const model = new Model();
    const stamp = model.insert("contracts", { wire: "old", status: { kind: "reset" } });
    model.insert("slices", { stamp, job: model.job(), slice: 1, status: { kind: "begun" } });
    const [first, second] = CLEARED;
    for (let at = 0; at < rows; at += 1)
      if (at % 4 === 0)
        model.insert(first, { field: "sliced", table: "notes", rowId: `${at}`, name: "body" });
      else
        model.insert(second, { table: "notes", rowId: `${at}`, term: 0, link: { kind: "idle" } });
    let slices = 0;
    let most = 0;
    let walked = 0;
    for (;;) {
      const progress = model.first("slices");
      const slice = typeof progress?.slice === "number" ? progress.slice : 0;
      model.read = 0;
      model.written = 0;
      model.walked = 0;
      await new Reset(model.ctx as never).step(stamp, slice);
      slices += 1;
      most = Math.max(most, model.walked);
      walked += model.walked;
      const status = model.first("slices")?.status;
      // The clearing ends where the reset's remint begins, which the application's handle runs.
      if (typeof status === "object" && status !== null && Reflect.get(status, "kind") === "remint")
        break;
      if (slices > rows) throw new EmbeddedInvariantError("sliced: the reset never ends");
    }
    for (const table of CLEARED)
      if (model.first(table) !== null)
        throw new EmbeddedInvariantError(`sliced: ${table} holds a row`);
    return { slices, most, walked };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const d = 40_000;
    const [small, large] = [await SliceCost.run(d), await SliceCost.run(10 * d)];
    const pass = large.most <= 2 * Math.max(small.most, 1);
    return {
      lines: [
        `gate ${JSON.stringify({ item: "S12", gate: "reset slice start (TS)", unit: "tombstones a reset slice's read walks before its first delete, the most of any slice", n: d, m: 10 * d, at: small.most, atM: large.most, ratio: large.most / Math.max(small.most, 1), slices: [small.slices, large.slices], walked: [small.walked, large.walked], bound: "<= 2x", pass })}`,
      ],
      flat: pass,
    };
  }
}
