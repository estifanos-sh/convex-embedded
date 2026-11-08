import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Id } from "../../sequence/id";
import type { Highest, Split } from "../../../../../docs/spec/fields/log.yaml";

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

  /** {@link Split}: `moved` holds each writer's moved spans, ascending, with their new page's key. */
  static async move(
    this: void,
    db: MutationCtx["db"],
    field: string,
    from: string,
    moved: ReadonlyMap<string, readonly (readonly [number, number, string])[]>,
  ): Promise<void> {
    if (moved.size === 0) return;
    const writers = new Map<string, Doc<"fieldIds">[]>();
    for (const row of await db
      .query("fieldIds")
      .withIndex("by_k", (q) => q.eq("field", field).eq("k", from))
      .collect()) {
      const held = writers.get(row.writer) ?? [];
      held.push(row);
      writers.set(row.writer, held);
    }
    for (const [writer, rows] of writers) {
      rows.sort((a, b) => a.lo - b.lo);
      const pieces = Ids.#pieces(rows, moved.get(writer) ?? []);
      for (const [at, [lo, hi, k]] of pieces.entries()) {
        const row = rows[at];
        if (row === undefined) await db.insert("fieldIds", { field, writer, lo, hi, k });
        else if (row.lo !== lo || row.hi !== hi || row.k !== k)
          await db.patch("fieldIds", row._id, { lo, hi, k });
      }
      for (const row of rows.slice(pieces.length)) await db.delete("fieldIds", row._id);
    }
  }

  static #pieces(
    this: void,
    rows: readonly Doc<"fieldIds">[],
    spans: readonly (readonly [number, number, string])[],
  ): [number, number, string][] {
    const out: [number, number, string][] = [];
    const put = (a: number, b: number, key: string): void => {
      const last = out.at(-1);
      if (last !== undefined && last[2] === key && last[1] + 1 === a) last[1] = b;
      else out.push([a, b, key]);
    };
    let next = 0;
    for (const { lo, hi, k } of rows) {
      while ((spans[next]?.[1] ?? Infinity) < lo) next++;
      let at = lo;
      for (let span = spans[next], held = next; span !== undefined && span[0] <= hi;) {
        const [a, b] = [Math.max(span[0], at), Math.min(span[1], hi)];
        if (a > at) put(at, a - 1, k);
        put(a, b, span[2]);
        at = b + 1;
        if (span[1] > hi) break;
        held++;
        span = spans[held];
      }
      if (at <= hi) put(at, hi, k);
    }
    return out;
  }
}
