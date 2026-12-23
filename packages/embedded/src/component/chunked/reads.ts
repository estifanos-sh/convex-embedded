/** docs/spec/fields/log.yaml, Hold */
import type { Doc, Id, QueryCtx } from "../server";
import { Cells } from "../../lib/cells";
import type { Usage } from "../../lib/limit";
import { Rows } from "../../lib/rows";
import { Controls } from "../sequenced/controls";
import { Meter } from "../meter";
import type { Chunked, Reads } from "./store";
import type { Address } from "../../sequence/chunk/fold";
import { type Cursor, UNFOLDED } from "./version";
import type { Hold, Slice } from "../../../../../docs/spec/fields/log.yaml";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";

type Ranges<T> = Rows<Promise<Map<string, T[]>>>;

interface Span {
  readonly rowId: string;
  first: string;
  last: string;
  readonly fields: string[];
}

export class ConvexReads implements Reads {
  readonly snapshot: bigint;
  readonly #heads: Ranges<Doc<"chunkHeads">> = new Rows();
  readonly #names: Ranges<Doc<"chunkNames">> = new Rows();
  readonly #own: Ranges<Doc<"chunkRows">> = new Rows();
  readonly #fields = new Map<string, { table: Chunked; field: string; key: string }>();
  readonly #written = new Cells();
  readonly #narrowed = new Rows<boolean>();

  readonly #rows = new Map<string, Span>();

  constructor(
    protected readonly ctx: QueryCtx,
    private readonly rowIds: ReadonlyMap<string, string> = new Map(),
    private readonly spent: Partial<Usage> = {},
  ) {
    this.snapshot = ctx.meta.getSnapshotTs();
    for (const [field, rowId] of rowIds) {
      const span = this.#rows.get(rowId);
      if (span === undefined) {
        this.#rows.set(rowId, { rowId, first: field, last: field, fields: [field] });
        continue;
      }
      if (field < span.first) span.first = field;
      if (field > span.last) span.last = field;
      span.fields.push(field);
    }
  }

  async #rowed<T extends { _id: string; field: string }>(
    ranges: Ranges<T>,
    table: Chunked,
    field: string,
    key: string,
    read: (span: Span) => Promise<T[]>,
  ): Promise<T[] | undefined> {
    const rowId = this.rowIds.get(field);
    const span = rowId === undefined ? undefined : this.#rows.get(rowId);
    if (span === undefined || this.#written.has(table, field, key)) return undefined;
    let held = ranges.get(key, span.rowId);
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
      ranges.set(key, span.rowId, held);
    }
    return (await held).get(field) ?? [];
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

  static readonly #keyed: ReadonlySet<Chunked> = new Set(["chunkNames", "chunkRows"]);

  async head(field: string): Promise<Doc<"chunkHeads"> | null> {
    const rowed = await this.#rowed(
      this.#heads,
      "chunkHeads",
      field,
      "",
      ({ rowId, first, last }) =>
        this.ctx.db
          .query("chunkHeads")
          .withIndex("by_row", (q) => q.eq("rowId", rowId).gte("field", first).lte("field", last))
          .collect(),
    );
    if (rowed !== undefined) return rowed[0] ?? null;
    return await this.ctx.db
      .query("chunkHeads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }

  folds(field: string, after: number): Promise<Doc<"chunkFolds">[]> {
    return this.ctx.db
      .query("chunkFolds")
      .withIndex("by_counter", (q) => q.eq("field", field).gt("counter", after))
      .collect();
  }

  /** {@link Floor} */
  kept(field: string, from: number): AsyncIterable<Doc<"chunkFolds">> {
    return this.ctx.db
      .query("chunkFolds")
      .withIndex("by_counter", (q) => q.eq("field", field).gte("counter", from));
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
  get held(): Partial<Usage> {
    return this.spent;
  }

  /** {@link Ranged} */
  async room(owed: Partial<Usage>): Promise<number> {
    return await new Meter(this.ctx, Meter.plus(this.held, owed)).room(Number.MAX_SAFE_INTEGER);
  }

  parts(
    field: string,
    incs: readonly number[],
    address?: Address,
  ): Promise<Doc<"chunkBodies">[][]> {
    const at = address === undefined ? undefined : [...address];
    return Promise.all(
      incs.map((inc) =>
        this.ctx.db
          .query("chunkBodies")
          .withIndex("by_inc", (q) => q.eq("field", field).eq("address", at).eq("inc", inc))
          .collect(),
      ),
    );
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

  names(field: string): Promise<Doc<"chunkNames">[]> {
    return this.ctx.db
      .query("chunkNames")
      .withIndex("by_writer", (q) => q.eq("field", field))
      .collect();
  }

  /** {@link Hold} */
  async rows(
    field: string,
    cursor: Cursor,
    upto: bigint,
    limit: number,
  ): Promise<Doc<"chunkRows">[]> {
    if (cursor.ts > upto || limit <= 0) return [];
    const same = await this.ctx.db
      .query("chunkRows")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", cursor.ts).gt("seq", cursor.seq))
      .take(limit);
    if (same.length >= limit) return same;
    const later = await this.ctx.db
      .query("chunkRows")
      .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", cursor.ts).lte("ts", upto))
      .take(limit - same.length);
    return [...same, ...later];
  }

  /** {@link Hold} */
  async oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null> {
    const same = await this.ctx.db
      .query("chunkRows")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("ts", cursor.ts).gt("seq", cursor.seq))
      .first();
    if (same !== null) return same;
    return await this.ctx.db
      .query("chunkRows")
      .withIndex("by_cursor", (q) => q.eq("field", field).gt("ts", cursor.ts))
      .first();
  }

  /** {@link Slice} */
  #owned(field: string, writer: string): Promise<Doc<"chunkRows">[] | undefined> {
    return this.#rowed(this.#own, "chunkRows", field, writer, async ({ rowId, fields }) => {
      const docs: Doc<"chunkRows">[] = [];
      for (const each of fields) {
        const { ts } = (await this.head(each))?.cursor ?? UNFOLDED;
        docs.push(
          ...(await this.ctx.db
            .query("chunkRows")
            .withIndex("by_writer_row", (q) =>
              q.eq("writer", writer).eq("rowId", rowId).eq("field", each).gte("ts", ts),
            )
            .collect()),
        );
      }
      return docs;
    });
  }

  /** {@link Slice} */
  async #owner(field: string, writer: string) {
    const { ts } = (await this.head(field))?.cursor ?? UNFOLDED;
    return this.ctx.db
      .query("chunkRows")
      .withIndex("by_own", (q) => q.eq("field", field).eq("writer", writer).gte("ts", ts));
  }

  async own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    const rowed = await this.#owned(field, writer);
    if (rowed !== undefined) return rowed;
    return await (await this.#owner(field, writer)).collect();
  }

  /** {@link Hold} */
  status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.#end(field, writer, "asc");
  }

  /** {@link Hold} */
  newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.#end(field, writer, "desc");
  }

  async #end(field: string, writer: string, order: "asc" | "desc") {
    const held = await this.#held(field, writer);
    if (held !== undefined) return (order === "asc" ? held[0] : held.at(-1)) ?? null;
    return await (await this.#owner(field, writer)).order(order).first();
  }

  /** {@link Hold} */
  async #held(field: string, writer: string): Promise<Doc<"chunkRows">[] | undefined> {
    const rowId = this.rowIds.get(field);
    const span = rowId === undefined ? undefined : this.#rows.get(rowId);
    if (span === undefined || this.#written.has("chunkRows", field, writer)) return undefined;
    const held = this.#own.get(writer, span.rowId);
    return held === undefined ? undefined : ((await held).get(field) ?? []);
  }

  row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null> {
    return this.ctx.db.get("chunkRows", id);
  }

  markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    return this.ctx.db
      .query("chunkMarkers")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .collect();
  }

  marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null> {
    return this.ctx.db.get("chunkMarkers", id);
  }

  hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    return this.ctx.db
      .query("chunkHosted")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }

  admission(writer: string): Promise<Doc<"admissions"> | null> {
    return this.ctx.db
      .query("admissions")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .first();
  }

  async floor(): Promise<number> {
    const minted = await this.ctx.db.query("minted").first();
    return minted === null ? 0 : minted.index + 1;
  }

  /** {@link Hold} */
  async narrowed(table: string, rowId: string): Promise<boolean> {
    const known = this.#narrowed.get(table, rowId);
    if (known !== undefined) return known;
    const control = await this.ctx.db
      .query("rowControls")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
      .first();
    const narrowed = Controls.narrowed(control);
    this.#narrowed.set(table, rowId, narrowed);
    return narrowed;
  }
}
