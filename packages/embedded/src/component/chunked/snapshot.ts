/** {@link Hold} */
import { ConvexError, type Infer, v } from "convex/values";

import type { Born, Hold } from "../../../../../docs/spec/fields/log.yaml";
import type { Placed } from "../../../../../docs/spec/sync/peers.yaml";
import { compare } from "../../lib/compare";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, Id } from "../server";
import type { Address } from "../../sequence/chunk/fold";
import type { Further } from "./further";
import type { Reads } from "./store";
import type { Cursor } from "./version";

export const snapValidator = () =>
  v.object({
    snapshot: v.int64(),
    heads: v.array(v.any()),
    bodies: v.array(v.any()),
    maps: v.array(v.any()),
    names: v.array(v.any()),
    rows: v.array(v.any()),
    markers: v.array(v.any()),
    admissions: v.array(v.any()),
    counters: v.optional(v.array(v.any())),
    asked: v.array(v.string()),
    kept: v.optional(v.literal(true)),
    behind: v.optional(v.literal(true)),
    /** docs/spec/sync/reset.md, Ids */
    floor: v.optional(v.number()),
  });
export type Snap = Infer<ReturnType<typeof snapValidator>>;

export interface Held {
  heads: Doc<"chunkHeads">[];
  bodies: Doc<"chunkBodies">[];
  maps: Doc<"chunkMaps">[];
  names: Doc<"chunkNames">[];
  rows: Doc<"chunkRows">[];
  markers: Doc<"chunkMarkers">[];
  admissions: Doc<"admissions">[];
  counters: Doc<"chunkHosted">[];
}

export const asked = (read: string, ...args: readonly (string | number | bigint | Cursor)[]) =>
  [
    read,
    ...args.map((arg) =>
      typeof arg === "object" ? `${arg.ts}.${arg.seq}.${arg.through ?? ""}` : `${arg}`,
    ),
  ].join("\u0000");

/** docs/spec/fields/kinds.yaml, Composed */
export const spelled = (address: Address | undefined): string[] =>
  address === undefined ? [] : [JSON.stringify(address)];

const held = (field: string, inc: number, address: Address | undefined): string =>
  [inc, field, ...spelled(address)].join(" ");

/** {@link Hold} */
export class Snapshot implements Reads {
  readonly #held: Held;
  readonly #bodies = new Map<string, Doc<"chunkBodies">[]>();
  readonly #maps = new Map<string, Doc<"chunkMaps">>();
  readonly #asked: ReadonlySet<string>;
  readonly snapshot: bigint;
  readonly #behind: boolean;
  /** {@link Hold} */
  readonly kept: boolean;
  readonly #floor: number | undefined;

  constructor(
    snap: Snap,
    private readonly further?: Further,
  ) {
    this.snapshot = snap.snapshot;
    this.#behind = snap.behind === true;
    this.kept = snap.kept === true;
    this.#floor = snap.floor;
    this.#asked = new Set(snap.asked);
    this.#held = {
      ...snap,
      counters: snap.counters ?? [],
    };
    this.#hold(this.#held.bodies);
    for (const doc of this.#held.maps) this.#maps.set(held(doc.field, doc.inc, doc.address), doc);
  }

  static join(this: void, snap: Snap, writer: Snap): Snap {
    return {
      ...snap,
      markers: writer.markers,
      admissions: writer.admissions,
      asked: [...writer.asked, ...snap.asked],
      ...(writer.floor === undefined ? {} : { floor: writer.floor }),
    };
  }

  /** {@link Born} */
  static born(this: void, field: string, writer: string, snapshot: bigint): Snap {
    return {
      snapshot,
      heads: [],
      bodies: [],
      maps: [],
      names: [],
      rows: [],
      markers: [],
      admissions: [],
      asked: [asked("head", field), asked("newest", field, writer), asked("own", field, writer)],
    };
  }

  /** {@link Hold} */
  static again(this: void, stale: Snap, again: Snap): Snap {
    return {
      ...stale,
      snapshot: again.snapshot,
      asked: [...new Set([...stale.asked, ...again.asked])],
      ...(again.floor === undefined ? {} : { floor: again.floor }),
    };
  }

  /** docs/spec/sync/reset.md, Ids */
  floor(): Promise<number> {
    if (this.#floor !== undefined) return Promise.resolve(this.#floor);
    this.#read(asked("floor"));
    throw new EmbeddedInvariantError("chunked: the floor asked unread");
  }

  #hold(docs: readonly Doc<"chunkBodies">[]): void {
    const touched = new Set<Doc<"chunkBodies">[]>();
    for (const doc of docs) {
      const key = held(doc.field, doc.inc, doc.address);
      const parts = this.#bodies.get(key) ?? [];
      parts.push(doc);
      this.#bodies.set(key, parts);
      touched.add(parts);
    }
    for (const parts of touched) parts.sort((a, b) => compare(a.part ?? 0, b.part ?? 0));
  }

  #read(key: string, field?: string): void {
    if (this.#asked.has(key)) return;
    if (field !== undefined && this.#asked.has(asked("head", field))) return;
    if (this.further === undefined)
      throw new EmbeddedInvariantError(`chunked: ${key.split("\u0000").join(" ")} unread`);
    throw new ConvexError({ embeddedUnread: true });
  }

  #one<T>(found: T | undefined, key: string, field?: string): Promise<T | null> {
    if (found === undefined) this.#read(key, field);
    return Promise.resolve(found ?? null);
  }

  #range<T>(docs: T, key: string, field?: string): Promise<T> {
    this.#read(key, field);
    return Promise.resolve(docs);
  }

  head(field: string): Promise<Doc<"chunkHeads"> | null> {
    const found = this.#held.heads.find((doc) => doc.field === field);
    return this.#one(found, asked("head", field));
  }

  async parts(
    field: string,
    incs: readonly number[],
    address?: Address,
  ): Promise<Doc<"chunkBodies">[][]> {
    const unread: number[] = [];
    for (const inc of incs)
      if (
        !this.#bodies.has(held(field, inc, address)) &&
        !this.#asked.has(asked("body", field, inc, ...spelled(address)))
      )
        unread.push(inc);
    if (unread.length > 0 && this.#asked.has(asked("head", field))) unread.length = 0;
    if (unread.length > 0) {
      const control = await this.head(field);
      if (this.further === undefined || control === null)
        throw new EmbeddedInvariantError(`chunked: documents ${unread.join(", ")} unread`);
      const docs = await this.further.bodies(field, unread, control.version, address);
      const answered = new Set(docs?.map((doc) => doc.inc));
      if (docs === undefined || unread.some((inc) => !answered.has(inc)))
        throw new ConvexError({ embeddedUnread: true });
      this.#hold(docs);
    }
    return incs.map((inc) => this.#bodies.get(held(field, inc, address)) ?? []);
  }

  map(field: string, inc: number, address?: Address): Promise<Doc<"chunkMaps"> | null> {
    return this.#one(
      this.#maps.get(held(field, inc, address)),
      asked("map", field, inc, ...spelled(address)),
      field,
    );
  }

  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    const found = this.#held.names.find((doc) => doc.field === field && doc.writer === writer);
    return this.#one(found, asked("name", field, writer), field);
  }

  named(field: string, index: number): Promise<Doc<"chunkNames"> | null> {
    const found = this.#held.names.find((doc) => doc.field === field && doc.index === index);
    return this.#one(found, asked("named", field, index), field);
  }

  bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    const docs = this.#held.bodies.filter(
      (doc) => doc.field === field && (doc.inc > 0 || doc.address !== undefined),
    );
    return this.#range(docs, asked("bodies", field), field);
  }

  maps(field: string, since: number): Promise<Doc<"chunkMaps">[]> {
    return this.#range(
      this.#held.maps.filter((doc) => doc.field === field && doc.version > since),
      asked("maps", field, since),
      field,
    );
  }

  names(field: string): Promise<Doc<"chunkNames">[]> {
    return this.#range(
      this.#held.names.filter((doc) => doc.field === field),
      asked("names", field),
      field,
    );
  }

  /** {@link Placed} */
  fed(field: string, since: number): Promise<Doc<"chunkNames">[]> {
    return this.#range(
      this.#held.names.filter(
        (doc) => doc.field === field && doc.foldedAt !== undefined && doc.foldedAt > since,
      ),
      asked("fed", field, since),
      field,
    );
  }

  rows(field: string, cursor: Cursor, upto: bigint, limit: number): Promise<Doc<"chunkRows">[]> {
    const docs = this.#held.rows
      .filter(
        (doc) =>
          doc.field === field &&
          Snapshot.#past(doc, cursor) &&
          (typeof doc.ts !== "bigint" || doc.ts <= upto),
      )
      .sort((a, b) => compare(Snapshot.#ts(a), Snapshot.#ts(b)) || compare(a.seq, b.seq))
      .slice(0, limit);
    return this.#range(docs, asked("rows", field, cursor, upto, limit));
  }

  oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null> {
    const found = this.#held.rows.find((doc) => doc.field === field && Snapshot.#past(doc, cursor));
    return this.#range(found ?? null, asked("oldest", field, cursor));
  }

  static #past(this: void, doc: Doc<"chunkRows">, cursor: Cursor): boolean {
    return (
      (doc.ts !== cursor.ts || doc.seq > cursor.seq) &&
      (typeof doc.ts !== "bigint" || doc.ts >= cursor.ts)
    );
  }

  own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    const docs = this.#held.rows.filter((doc) => doc.field === field && doc.writer === writer);
    return this.#range(docs, asked("own", field, writer));
  }

  row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null> {
    return this.#one(
      this.#held.rows.find((doc) => doc._id === id),
      asked("row", id),
    );
  }

  status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.#range(this.#end(field, writer, -1), asked("status", field, writer));
  }

  newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.#range(this.#end(field, writer, 1), asked("newest", field, writer));
  }

  static #ts(this: void, doc: Doc<"chunkRows">): bigint {
    return typeof doc.ts === "bigint" ? doc.ts : 0n;
  }

  #end(field: string, writer: string, way: 1 | -1): Doc<"chunkRows"> | null {
    const ts = Snapshot.#ts;
    let end: Doc<"chunkRows"> | null = null;
    for (const doc of this.#held.rows) {
      if (doc.field !== field || doc.writer !== writer) continue;
      const order = end === null ? way : compare(ts(doc), ts(end)) || compare(doc.seq, end.seq);
      if (order === way) end = doc;
    }
    return end;
  }

  markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    return this.#range(
      this.#held.markers.filter((doc) => doc.writer === writer),
      asked("markers", writer),
    );
  }

  marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null> {
    return this.#one(
      this.#held.markers.find((doc) => doc._id === id),
      asked("marker", id),
    );
  }

  hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    return this.#one(
      this.#held.counters.find((doc) => doc.field === field),
      asked("hosted", field),
    );
  }

  hostedField(): Promise<string | undefined> {
    throw new EmbeddedInvariantError("chunked: a snapshot scans no hosted table");
  }

  admission(writer: string): Promise<Doc<"admissions"> | null> {
    return this.#one(
      this.#held.admissions.find((doc) => doc.writer === writer),
      asked("admission", writer),
    );
  }

  /** {@link Hold} */
  async behind(writer: string, logged?: number): Promise<boolean> {
    if (this.#behind) return true;
    return (await this.admission(writer))?.logged !== logged;
  }
}
