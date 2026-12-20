/** docs/spec/fields/log.yaml, Hold */
import type { Doc, Id, QueryCtx } from "../server";
import { Controls } from "../sequenced/controls";
import type { Chunked, Reads } from "./store";
import type { Address } from "../../sequence/chunk/fold";
import type { Cursor } from "./version";
import type { Placed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

type Ranges<T> = Map<string, Promise<Map<string, T[]>>>;

interface Span {
  readonly rowId: string;
  readonly first: string;
  readonly last: string;
}

export class ConvexReads implements Reads {
  readonly snapshot: bigint;
  readonly #heads: Ranges<Doc<"chunkHeads">> = new Map();
  readonly #names: Ranges<Doc<"chunkNames">> = new Map();
  readonly #own: Ranges<Doc<"chunkRows">> = new Map();
  readonly #fields = new Map<string, string>();
  readonly #written = new Set<string>();
  readonly #narrowed = new Map<string, boolean>();

  readonly #rows = new Map<string, Span>();

  constructor(
    protected readonly ctx: QueryCtx,
    private readonly rowIds: ReadonlyMap<string, string> = new Map(),
  ) {
    this.snapshot = ctx.meta.getSnapshotTs();
    for (const [field, rowId] of rowIds) {
      const span = this.#rows.get(rowId) ?? { rowId, first: field, last: field };
      this.#rows.set(rowId, {
        rowId,
        first: field < span.first ? field : span.first,
        last: field > span.last ? field : span.last,
      });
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
    if (span === undefined || this.#written.has(`${table}\u0000${field}\u0000${key}`))
      return undefined;
    const at = `${key}\u0000${span.rowId}`;
    let held = ranges.get(at);
    if (held === undefined) {
      held = read(span).then((docs) => {
        const out = new Map<string, T[]>();
        for (const doc of docs) {
          this.#fields.set(doc._id, `${table}\u0000${doc.field}\u0000${key}`);
          const each = out.get(doc.field) ?? [];
          each.push(doc);
          out.set(doc.field, each);
        }
        return out;
      });
      ranges.set(at, held);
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
        : `${table}\u0000${field}\u0000${key}`;
    if (written !== undefined) this.#written.add(written);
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

  kept(field: string): AsyncIterable<Doc<"chunkFolds">> {
    return this.ctx.db.query("chunkFolds").withIndex("by_counter", (q) => q.eq("field", field));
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

  /** {@link Placed} */
  fed(field: string, since: number): Promise<Doc<"chunkNames">[]> {
    return this.ctx.db
      .query("chunkNames")
      .withIndex("by_folded", (q) => q.eq("field", field).gt("foldedAt", since))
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

  #owned(field: string, writer: string): Promise<Doc<"chunkRows">[] | undefined> {
    return this.#rowed(this.#own, "chunkRows", field, writer, ({ rowId, first, last }) =>
      this.ctx.db
        .query("chunkRows")
        .withIndex("by_writer_row", (q) =>
          q.eq("writer", writer).eq("rowId", rowId).gte("field", first).lte("field", last),
        )
        .collect(),
    );
  }

  async own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    const rowed = await this.#owned(field, writer);
    if (rowed !== undefined) return rowed;
    return await this.ctx.db
      .query("chunkRows")
      .withIndex("by_own", (q) => q.eq("field", field).eq("writer", writer))
      .collect();
  }

  /** {@link Hold} */
  async status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    const held = await this.#held(field, writer);
    if (held !== undefined) return held[0] ?? null;
    return await this.ctx.db
      .query("chunkRows")
      .withIndex("by_own", (q) => q.eq("field", field).eq("writer", writer))
      .first();
  }

  /** {@link Hold} */
  async newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    const held = await this.#held(field, writer);
    if (held !== undefined) return held[held.length - 1] ?? null;
    return await this.ctx.db
      .query("chunkRows")
      .withIndex("by_own", (q) => q.eq("field", field).eq("writer", writer))
      .order("desc")
      .first();
  }

  /** {@link Hold} */
  async #held(field: string, writer: string): Promise<Doc<"chunkRows">[] | undefined> {
    const rowId = this.rowIds.get(field);
    const span = rowId === undefined ? undefined : this.#rows.get(rowId);
    if (span === undefined || this.#written.has(`chunkRows\u0000${field}\u0000${writer}`))
      return undefined;
    const held = this.#own.get(`${writer}\u0000${span.rowId}`);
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

  async hostedField(table: string, after: string | undefined): Promise<string | undefined> {
    const row = await this.ctx.db
      .query("chunkRows")
      .withIndex("by_hosted", (q) =>
        after === undefined ? q.eq("hosted", table) : q.eq("hosted", table).gt("field", after),
      )
      .first();
    return row?.field;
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
    const key = `${table}\u0000${rowId}`;
    const known = this.#narrowed.get(key);
    if (known !== undefined) return known;
    const control = await this.ctx.db
      .query("rowControls")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
      .first();
    const narrowed = Controls.narrowed(control);
    this.#narrowed.set(key, narrowed);
    return narrowed;
  }
}
