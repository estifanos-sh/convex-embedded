/** {@link Snapshot} */
import type { IndexRange } from "convex/server";

import type { Doc, QueryCtx } from "../server";
import { Cells } from "../../lib/cells";
import type { Usage } from "../../lib/limit";
import { Rows } from "../../lib/rows";
import { first } from "../first";
import { Meter } from "../meter";
import { Replicas } from "../sequenced/replicas";
import type { Chunked, Reads } from "./store";
import type { Address } from "../../sequence/chunk/fold";
import type { Reseeded, Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

type Ranges<T> = Rows<Promise<Map<string, T[]>>>;

export interface Span {
  readonly rowId: string;
  first: string;
  last: string;
}

interface Numbered<R> {
  eq(
    name: "field",
    value: string,
  ): {
    eq(
      name: "generation",
      value: string | undefined,
    ): {
      eq(name: "address", value: string[] | undefined): { eq(name: "inc", value: number): R };
    };
  };
}

/** {@link Reseeded} */
const numbered =
  (field: string, generation: string | undefined, address: string[] | undefined, inc: number) =>
  <R extends IndexRange>(q: Numbered<R>): R =>
    q.eq("field", field).eq("generation", generation).eq("address", address).eq("inc", inc);

export class ConvexReads implements Reads {
  readonly snapshot: bigint;
  readonly #heads: Ranges<Doc<"chunkHeads">> = new Rows();
  readonly #names: Ranges<Doc<"chunkNames">> = new Rows();
  /** {@link Composed} */
  readonly #items = new Map<string, Promise<Map<string, Doc<"chunkBodies">[]>>>();
  /** {@link Reseeded} */
  readonly #generations = new Map<string, Promise<string | undefined>>();
  readonly #fields = new Map<string, { table: Chunked; field: string; key: string }>();
  readonly #written = new Cells();

  readonly #rows = new Map<string, Span>();

  constructor(
    protected readonly ctx: QueryCtx,
    private readonly rowIds: ReadonlyMap<string, string> = new Map(),
  ) {
    this.snapshot = ctx.meta.getSnapshotTs();
    for (const [field, rowId] of rowIds) {
      const span = this.#rows.get(rowId);
      if (span === undefined) {
        this.#rows.set(rowId, { rowId, first: field, last: field });
        continue;
      }
      if (field < span.first) span.first = field;
      if (field > span.last) span.last = field;
    }
  }

  async #rowed<T extends { _id: string; field: string }>(
    ranges: Ranges<T>,
    table: Chunked,
    field: string,
    key: string,
    read: (span: Span) => Promise<T[]>,
    span = this.#span(field),
  ): Promise<T[] | undefined> {
    if (span === undefined || this.#written.has(table, field, key)) return undefined;
    let held = ranges.get(key, span.first);
    if (held === undefined) {
      held = read(span).then((docs) => {
        const out = new Map<string, T[]>();
        for (const doc of docs) {
          this.#fields.set(doc._id, { table, field: doc.field, key });
          const each = out.get(doc.field) ?? [];
          each.push(doc);
          out.set(doc.field, each);
        }
        return out;
      });
      ranges.set(key, span.first, held);
    }
    return (await held).get(field) ?? [];
  }

  #span(field: string): Span | undefined {
    const rowId = this.rowIds.get(field);
    return rowId === undefined ? undefined : this.#rows.get(rowId);
  }

  /** {@link Snapshot} */
  protected headed(span: Span, _field: string): Span {
    return span;
  }

  protected wrote(table: Chunked, field: string | undefined, part: string, id?: string): void {
    const key = ConvexReads.#keyed.has(table) ? part : "";
    const written =
      field === undefined
        ? id === undefined
          ? undefined
          : this.#fields.get(id)
        : { table, field, key };
    if (written !== undefined) {
      this.#written.add(written.table, written.field, written.key);
      this.#written.add(written.table, written.field, "");
    }
    if (table === "chunkHeads") this.#generations.clear();
  }

  /** {@link Reseeded} */
  #generation(field: string): Promise<string | undefined> {
    let held = this.#generations.get(field);
    if (held === undefined) {
      held = this.head(field).then((control) => control?.seeded?.nonce);
      this.#generations.set(field, held);
    }
    return held;
  }

  static readonly #keyed: ReadonlySet<Chunked> = new Set(["chunkNames", "chunkBodies"]);

  async head(field: string): Promise<Doc<"chunkHeads"> | null> {
    const span = this.#span(field);
    const rowed = await this.#rowed(
      this.#heads,
      "chunkHeads",
      field,
      "",
      async ({ rowId, first: from, last }) => {
        const rows = this.ctx.db
          .query("chunkHeads")
          .withIndex("by_row", (q) => q.eq("rowId", rowId).gte("field", from).lte("field", last));
        if (from !== last) return await rows.collect();
        const row = await first(rows);
        return row === null ? [] : [row];
      },
      span === undefined ? undefined : this.headed(span, field),
    );
    if (rowed !== undefined) return rowed[0] ?? null;
    return await first(
      this.ctx.db.query("chunkHeads").withIndex("by_field", (q) => q.eq("field", field)),
    );
  }

  /** {@link Floor} */
  async *retiring(field: string, least: number | undefined): AsyncIterable<Doc<"chunkMaps">> {
    const generation = await this.#generation(field);
    yield* this.ctx.db.query("chunkMaps").withIndex("by_inc", (q) => {
      const root = q.eq("field", field).eq("generation", generation).eq("address", undefined);
      return least === undefined ? root : root.gte("inc", least);
    });
  }

  /** {@link Ranged} */
  async room(owed: Partial<Usage>): Promise<number> {
    return await new Meter(this.ctx, owed).room(Number.MAX_SAFE_INTEGER);
  }

  async parts(
    field: string,
    incs: readonly number[],
    address?: Address,
  ): Promise<Doc<"chunkBodies">[][]> {
    const generation = await this.#generation(field);
    const at = address === undefined ? undefined : [...address];
    if (
      at?.some((key) => key.startsWith("$")) === true &&
      !this.#written.has("chunkBodies", field, JSON.stringify(at))
    ) {
      const held = await this.#itemised(field, generation, [at]);
      return incs.map((inc) => held.get(JSON.stringify([at, inc])) ?? []);
    }
    return await Promise.all(
      incs.map((inc) =>
        this.ctx.db
          .query("chunkBodies")
          .withIndex("by_inc", numbered(field, generation, at, inc))
          .collect(),
      ),
    );
  }

  /** {@link Composed} */
  async ahead(field: string, runs: readonly (readonly Address[])[]): Promise<void> {
    if (this.#written.has("chunkBodies", field, "")) return;
    const generation = await this.#generation(field);
    await Promise.all(runs.map((run) => this.#itemised(field, generation, run)));
  }

  /** {@link Composed} */
  async #itemised(
    field: string,
    generation: string | undefined,
    run: readonly (readonly string[])[],
  ): Promise<Map<string, Doc<"chunkBodies">[]>> {
    const keys = run.map((address) => JSON.stringify([field, generation, address]));
    const cached = keys.map((key) => this.#items.get(key));
    const [first] = cached;
    if (first !== undefined && cached.every((each) => each !== undefined)) return await first;
    const [from, to] = [run[0], run[run.length - 1]];
    const held = this.ctx.db
      .query("chunkBodies")
      .withIndex("by_inc", (q) =>
        q
          .eq("field", field)
          .eq("generation", generation)
          .gte("address", [...(from ?? [])])
          .lte("address", [...(to ?? [])]),
      )
      .collect()
      .then((docs) => {
        const out = new Map<string, Doc<"chunkBodies">[]>();
        for (const doc of docs) {
          this.#fields.set(doc._id, {
            table: "chunkBodies",
            field,
            key: JSON.stringify(doc.address),
          });
          const key = JSON.stringify([doc.address, doc.inc]);
          const each = out.get(key);
          if (each === undefined) out.set(key, [doc]);
          else each.push(doc);
        }
        return out;
      });
    for (const key of keys) this.#items.set(key, held);
    return await held;
  }

  async map(field: string, inc: number, address?: Address): Promise<Doc<"chunkMaps"> | null> {
    const generation = await this.#generation(field);
    const at = address === undefined ? undefined : [...address];
    return await this.ctx.db
      .query("chunkMaps")
      .withIndex("by_inc", numbered(field, generation, at, inc))
      .first();
  }

  async name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    const rowed = await this.#rowed(
      this.#names,
      "chunkNames",
      field,
      writer,
      ({ rowId, first, last }) =>
        this.ctx.db
          .query("chunkNames")
          .withIndex("by_row", (q) =>
            q.eq("writer", writer).eq("rowId", rowId).gte("field", first).lte("field", last),
          )
          .collect(),
    );
    if (rowed !== undefined) return rowed[0] ?? null;
    return await this.ctx.db
      .query("chunkNames")
      .withIndex("by_writer", (q) => q.eq("field", field).eq("writer", writer))
      .first();
  }

  named(field: string, index: number): Promise<Doc<"chunkNames"> | null> {
    return this.ctx.db
      .query("chunkNames")
      .withIndex("by_index", (q) => q.eq("field", field).eq("index", index))
      .first();
  }

  async maps(field: string, since: number): Promise<Doc<"chunkMaps">[]> {
    const generation = await this.#generation(field);
    return await this.ctx.db
      .query("chunkMaps")
      .withIndex("by_version", (q) =>
        q.eq("field", field).eq("generation", generation).gt("version", since),
      )
      .collect();
  }

  hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    return this.ctx.db
      .query("chunkHosted")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }

  admission(writer: string): Promise<Doc<"admissions"> | null> {
    return Replicas.row(this.ctx.db, writer);
  }

  async floor(): Promise<number> {
    const minted = await first(this.ctx.db.query("minted"));
    return minted === null ? 0 : minted.index + 1;
  }
}
