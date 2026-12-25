/** {@link Snapshot} */
import type { Doc, QueryCtx } from "../server";
import { Cells } from "../../lib/cells";
import type { Usage } from "../../lib/limit";
import { Rows } from "../../lib/rows";
import { first } from "../first";
import { Meter } from "../meter";
import { Replicas } from "../sequenced/replicas";
import type { Chunked, Reads } from "./store";
import type { Address } from "../../sequence/chunk/fold";
import type { Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

type Ranges<T> = Rows<Promise<Map<string, T[]>>>;

export interface Span {
  readonly rowId: string;
  first: string;
  last: string;
}

export class ConvexReads implements Reads {
  readonly snapshot: bigint;
  readonly #heads: Ranges<Doc<"chunkHeads">> = new Rows();
  readonly #names: Ranges<Doc<"chunkNames">> = new Rows();
  /** {@link Composed} */
  readonly #items = new Map<string, Promise<Map<string, Doc<"chunkBodies">[]>>>();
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

  protected wrote(table: Chunked, field: string | undefined, writer: string, id?: string): void {
    const key = ConvexReads.#keyed.has(table) ? writer : "";
    const written =
      field === undefined
        ? id === undefined
          ? undefined
          : this.#fields.get(id)
        : { table, field, key };
    if (written !== undefined) this.#written.add(written.table, written.field, written.key);
  }

  static readonly #keyed: ReadonlySet<Chunked> = new Set(["chunkNames"]);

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
  retiring(field: string, least: number | undefined): AsyncIterable<Doc<"chunkMaps">> {
    return this.ctx.db
      .query("chunkMaps")
      .withIndex("by_inc", (q) =>
        least === undefined
          ? q.eq("field", field).eq("address", undefined)
          : q.eq("field", field).eq("address", undefined).gte("inc", least),
      );
  }

  /** {@link Ranged} */
  async room(owed: Partial<Usage>): Promise<number> {
    return await new Meter(this.ctx, owed).room(Number.MAX_SAFE_INTEGER);
  }

  parts(
    field: string,
    incs: readonly number[],
    address?: Address,
  ): Promise<Doc<"chunkBodies">[][]> {
    const at = address === undefined ? undefined : [...address];
    if (
      at?.some((key) => key.startsWith("$")) === true &&
      !this.#written.has("chunkBodies", field, "")
    )
      return this.#itemised(field).then((held) =>
        incs.map((inc) => held.get(JSON.stringify([at, inc])) ?? []),
      );
    return Promise.all(
      incs.map((inc) =>
        this.ctx.db
          .query("chunkBodies")
          .withIndex("by_inc", (q) => q.eq("field", field).eq("address", at).eq("inc", inc))
          .collect(),
      ),
    );
  }

  /** {@link Composed} */
  #itemised(field: string): Promise<Map<string, Doc<"chunkBodies">[]>> {
    let held = this.#items.get(field);
    if (held === undefined) {
      held = this.ctx.db
        .query("chunkBodies")
        .withIndex("by_inc", (q) => q.eq("field", field).gte("address", []))
        .collect()
        .then((docs) => {
          const out = new Map<string, Doc<"chunkBodies">[]>();
          for (const doc of docs) {
            this.#fields.set(doc._id, { table: "chunkBodies", field, key: "" });
            const key = JSON.stringify([doc.address, doc.inc]);
            const each = out.get(key);
            if (each === undefined) out.set(key, [doc]);
            else each.push(doc);
          }
          return out;
        });
      this.#items.set(field, held);
    }
    return held;
  }

  map(field: string, inc: number, address?: Address): Promise<Doc<"chunkMaps"> | null> {
    const at = address === undefined ? undefined : [...address];
    return this.ctx.db
      .query("chunkMaps")
      .withIndex("by_inc", (q) => q.eq("field", field).eq("address", at).eq("inc", inc))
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

  async bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    return (
      await this.ctx.db
        .query("chunkBodies")
        .withIndex("by_inc", (q) => q.eq("field", field))
        .collect()
    ).filter((doc) => doc.inc > 0 || doc.address !== undefined);
  }

  maps(field: string, since: number): Promise<Doc<"chunkMaps">[]> {
    return this.ctx.db
      .query("chunkMaps")
      .withIndex("by_version", (q) => q.eq("field", field).gt("version", since))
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
