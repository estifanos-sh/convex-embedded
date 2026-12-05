import { hostedError } from "../../lib/error";
import type { Doc, Id as DocId, MutationCtx, QueryCtx } from "../server";
import { type Id, REPLICA } from "../../sequence/id";
import type { Filed, Highest, Split } from "../../../../../docs/spec/fields/log.yaml";

const unfiled = (writer: string, from: string) =>
  hostedError("EMBEDDED_INVARIANT", `a split moves ids of ${writer} not filed at page ${from}`);

interface End {
  readonly id: DocId<"fieldIds">;
  readonly k: string;
}

/** {@link Highest} */
export class Ids {
  readonly #known: Map<string, string | undefined>;
  readonly #reading = new Map<string, Promise<string | undefined>>();
  readonly #ends = new Map<string, End>();
  readonly #moves = new Map<string, Promise<Doc<"fieldMoves">[]>>();
  readonly #split: string[] = [];

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    private readonly highest: ReadonlyMap<string, number>,
    private readonly moving: ReadonlySet<string>,
    known = new Map<string, string | undefined>(),
  ) {
    this.#known = known;
  }

  get split(): readonly string[] {
    return this.#split;
  }

  /** {@link Highest}: `id`, which the page keyed `k` that this read holds, lies in that page. */
  hold(id: Id, k: string): string {
    this.#known.set(id.key, k);
    return k;
  }

  /** {@link Highest}: the root's clocks hold no clock 0, so a writer they do not name may have
   * folded its clock 0. */
  async key(id: Id): Promise<string | undefined> {
    if (id.writer.bytes[0] === REPLICA && id.clock > (this.highest.get(id.writer.hex) ?? 0))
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
    const found = run !== null && run.hi >= id.clock;
    if (found) this.#ends.set(`${run.writer}:${run.hi}`, { id: run._id, k: run.k });
    const key = found ? await this.#moved(run.k, id) : undefined;
    this.#known.set(id.key, key);
    return key;
  }

  async #before(writer: string, clock: number): Promise<End | undefined> {
    const run = await this.db
      .query("fieldIds")
      .withIndex("by_lo", (q) => q.eq("field", this.field).eq("writer", writer).lte("lo", clock))
      .order("desc")
      .first();
    return run !== null && run.hi === clock ? { id: run._id, k: run.k } : undefined;
  }

  /** {@link Split} */
  async #moved(k: string, id: Id): Promise<string> {
    if (!this.moving.has(k)) return k;
    const moves = this.#moves.get(k) ?? this.#pending(k);
    this.#moves.set(k, moves);
    for (const { moved } of await moves) {
      const span = moved.find(
        ({ writer, lo, hi }) => writer === id.writer.hex && lo <= id.clock && id.clock <= hi,
      );
      if (span !== undefined) return span.k;
    }
    return k;
  }

  async #pending(k: string): Promise<Doc<"fieldMoves">[]> {
    return await this.db
      .query("fieldMoves")
      .withIndex("by_k", (q) => q.eq("field", this.field).eq("k", k))
      .collect();
  }

  /** {@link Filed} */
  async add(
    db: MutationCtx["db"],
    writer: string,
    [lo, hi]: readonly [number, number],
    k: string,
  ): Promise<void> {
    const prior = this.#ends.get(`${writer}:${lo - 1}`) ?? (await this.#before(writer, lo - 1));
    if (prior?.k !== k) {
      await db.insert("fieldIds", { field: this.field, writer, lo, hi, k });
      return;
    }
    await db.patch("fieldIds", prior.id, { hi });
    this.#ends.delete(`${writer}:${lo - 1}`);
    this.#ends.set(`${writer}:${hi}`, prior);
  }

  /** {@link Split}: `moved` holds each writer's moved spans, ascending, with their new page's key. */
  async move(
    db: MutationCtx["db"],
    from: string,
    moved: ReadonlyMap<string, readonly (readonly [number, number, string])[]>,
  ): Promise<void> {
    if (moved.size === 0) return;
    await db.insert("fieldMoves", {
      field: this.field,
      k: from,
      moved: [...moved].flatMap(([writer, spans]) =>
        spans.map(([lo, hi, k]) => ({ writer, lo, hi, k })),
      ),
    });
    if (!this.#split.includes(from)) this.#split.push(from);
  }

  /** {@link Split} */
  async file(db: MutationCtx["db"], from: string): Promise<void> {
    const { field } = this;
    const moves = await this.#pending(from);
    const moved = new Map<string, (readonly [number, number, string])[]>();
    for (const { writer, lo, hi, k } of moves.flatMap((doc) => doc.moved)) {
      const spans = moved.get(writer) ?? [];
      spans.push([lo, hi, k]);
      moved.set(writer, spans);
    }
    for (const spans of moved.values()) spans.sort(([a], [b]) => a - b);
    const writers = new Map<string, Doc<"fieldIds">[]>();
    for (const row of await db
      .query("fieldIds")
      .withIndex("by_k", (q) => q.eq("field", field).eq("k", from))
      .collect()) {
      const held = writers.get(row.writer) ?? [];
      held.push(row);
      writers.set(row.writer, held);
    }
    for (const writer of moved.keys()) if (!writers.has(writer)) throw unfiled(writer, from);
    for (const [writer, rows] of writers) {
      rows.sort((a, b) => a.lo - b.lo);
      const spans = moved.get(writer) ?? [];
      const pieces = Ids.#pieces(rows, spans);
      const placed = pieces.reduce((sum, [lo, hi, k]) => sum + (k === from ? 0 : hi - lo + 1), 0);
      if (placed !== spans.reduce((sum, [lo, hi]) => sum + hi - lo + 1, 0))
        throw unfiled(writer, from);
      for (const [at, [lo, hi, k]] of pieces.entries()) {
        const row = rows[at];
        if (row === undefined) await db.insert("fieldIds", { field, writer, lo, hi, k });
        else if (row.lo !== lo || row.hi !== hi || row.k !== k)
          await db.patch("fieldIds", row._id, { lo, hi, k });
      }
      for (const row of rows.slice(pieces.length)) await db.delete("fieldIds", row._id);
    }
    await Promise.all(moves.map(async ({ _id }) => await db.delete("fieldMoves", _id)));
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
