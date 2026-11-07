import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Id } from "../../sequence/id";
import type { Highest } from "../../../../../docs/spec/fields/log.yaml";

const REPLICA = 0x01;

/** {@link Highest} */
export class Ids {
  readonly #known: Map<string, string | undefined>;
  readonly #reading = new Map<string, Promise<string | undefined>>();

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly highest: ReadonlyMap<string, number>,
    known = new Map<string, string | undefined>(),
  ) {
    this.#known = known;
  }

  async key(id: Id): Promise<string | undefined> {
    if (id.writer.bytes[0] === REPLICA && id.clock > (this.highest.get(id.writer.hex) ?? -1))
      return undefined;
    if (this.#known.has(id.key)) return this.#known.get(id.key);
    const reading = this.#reading.get(id.key) ?? this.#read(id);
    this.#reading.set(id.key, reading);
    return await reading;
  }

  async #read(id: Id): Promise<string | undefined> {
    const run = await this.db
      .query("fieldIds")
      .withIndex("by_lo", (q) =>
        q.eq("field", this.field).eq("writer", id.writer.hex).lte("lo", id.clock),
      )
      .order("desc")
      .first();
    const key = run !== null && run.hi >= id.clock ? run.k : undefined;
    this.#known.set(id.key, key);
    return key;
  }

  static async add(
    this: void,
    db: MutationCtx["db"],
    field: string,
    writer: string,
    [lo, hi]: readonly [number, number],
    k: string,
  ): Promise<void> {
    await db.insert("fieldIds", { field, writer, lo, hi, k });
  }

  static async move(
    this: void,
    db: MutationCtx["db"],
    field: string,
    writer: string,
    [lo, hi]: readonly [number, number],
    k: string,
  ): Promise<void> {
    const rows: Doc<"fieldIds">[] = [];
    for await (const row of db
      .query("fieldIds")
      .withIndex("by_lo", (q) => q.eq("field", field).eq("writer", writer).lte("lo", hi))
      .order("desc")) {
      if (row.hi < lo) break;
      rows.push(row);
    }
    for (const row of rows) {
      const [a, b] = [Math.max(row.lo, lo), Math.min(row.hi, hi)];
      if (row.lo === a && row.hi === b) {
        await db.patch("fieldIds", row._id, { k });
        continue;
      }
      await db.patch("fieldIds", row._id, row.lo < a ? { hi: a - 1 } : { lo: b + 1 });
      if (row.lo < a && row.hi > b)
        await db.insert("fieldIds", { field, writer, lo: b + 1, hi: row.hi, k: row.k });
      await db.insert("fieldIds", { field, writer, lo: a, hi: b, k });
    }
  }
}
