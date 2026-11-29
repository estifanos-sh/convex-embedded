/**
 * {@link Reads} over a Convex query's `ctx.db`, each read the one index range `store.ts` names.
 */
import type { Doc, Id, QueryCtx } from "../server";
import type { Reads } from "./store";
import type { Cursor } from "./version";

/** {@link Reads} over a Convex query's `ctx.db`. */
export class ConvexReads implements Reads {
  readonly snapshot: bigint;

  constructor(private readonly ctx: QueryCtx) {
    this.snapshot = ctx.meta.getSnapshotTs();
  }

  head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return this.ctx.db
      .query("chunkHeads")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }

  parts(field: string, incs: readonly number[]): Promise<Doc<"chunkBodies">[][]> {
    return Promise.all(
      incs.map((inc) =>
        this.ctx.db
          .query("chunkBodies")
          .withIndex("by_inc", (q) => q.eq("field", field).eq("inc", inc))
          .collect(),
      ),
    );
  }

  map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    return this.ctx.db
      .query("chunkMaps")
      .withIndex("by_inc", (q) => q.eq("field", field).eq("inc", inc))
      .first();
  }

  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    return this.ctx.db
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

  bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    return this.ctx.db
      .query("chunkBodies")
      .withIndex("by_inc", (q) => q.eq("field", field).gt("inc", 0))
      .collect();
  }

  maps(field: string): Promise<Doc<"chunkMaps">[]> {
    return this.ctx.db
      .query("chunkMaps")
      .withIndex("by_inc", (q) => q.eq("field", field))
      .collect();
  }

  names(field: string): Promise<Doc<"chunkNames">[]> {
    return this.ctx.db
      .query("chunkNames")
      .withIndex("by_writer", (q) => q.eq("field", field))
      .collect();
  }

  async rows(
    field: string,
    cursor: Cursor,
    upto: bigint,
    limit: number,
  ): Promise<Doc<"chunkRows">[]> {
    const out: Doc<"chunkRows">[] = [];
    const query = this.ctx.db
      .query("chunkRows")
      .withIndex("by_cursor", (q) => q.eq("field", field).gte("ts", cursor.ts).lte("ts", upto));
    for await (const row of query) {
      if (row.ts === cursor.ts && row.seq <= cursor.seq) continue;
      out.push(row);
      if (out.length >= limit) break;
    }
    return out;
  }

  async oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null> {
    const query = this.ctx.db
      .query("chunkRows")
      .withIndex("by_cursor", (q) => q.eq("field", field).gte("ts", cursor.ts));
    for await (const row of query) if (row.ts !== cursor.ts || row.seq > cursor.seq) return row;
    return null;
  }

  own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    return this.ctx.db
      .query("chunkRows")
      .withIndex("by_own", (q) => q.eq("field", field).eq("writer", writer))
      .collect();
  }

  status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.ctx.db
      .query("chunkRows")
      .withIndex("by_own", (q) => q.eq("field", field).eq("writer", writer))
      .first();
  }

  newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.ctx.db
      .query("chunkRows")
      .withIndex("by_own", (q) => q.eq("field", field).eq("writer", writer))
      .order("desc")
      .first();
  }

  applied(field: string, writer: string): Promise<Doc<"chunkApplied"> | null> {
    return this.ctx.db
      .query("chunkApplied")
      .withIndex("by_writer", (q) => q.eq("field", field).eq("writer", writer))
      .unique();
  }

  states(field: string): Promise<Doc<"chunkApplied">[]> {
    return this.ctx.db
      .query("chunkApplied")
      .withIndex("by_writer", (q) => q.eq("field", field))
      .collect();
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

  adoptions(field: string): Promise<Doc<"chunkAdoptions">[]> {
    return this.ctx.db
      .query("chunkAdoptions")
      .withIndex("by_index", (q) => q.eq("field", field))
      .collect();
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
}
