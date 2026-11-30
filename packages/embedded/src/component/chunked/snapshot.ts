/**
 * A reader's documents carried across the component boundary: the check query reads a field on
 * its stale snapshot through `Recorded`, which keeps every document it read and every read no kept
 * document answers, and the push reads the same documents again through {@link Snapshot}, so the
 * field's state the handler runs at is built by one implementation (`field.ts`) on both sides, and
 * no document crosses twice. A read the recording never made is never answered as absent: past it,
 * the push reads its chunks at `S`'s control version, or reads `S` again whole.
 */
import { ConvexError, type Infer, v } from "convex/values";

import type { Applied, Behind, Born } from "../../../../../docs/spec/fields/log.yaml";
import { compare } from "../../lib/compare";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc, Id } from "../server";
import type { Check } from "./check";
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
    applied: v.optional(v.array(v.any())),
    adoptions: v.optional(v.array(v.any())),
    /** Each read no kept document answers by its key alone ({@link asked}). */
    asked: v.array(v.string()),
    /** The check took its writer's kept state in place of its rows. */
    kept: v.optional(v.literal(true)),
    /** The call's ops name a state past this snapshot's, so the push reads `S` in its transaction. */
    behind: v.optional(v.literal(true)),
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
  applied: Doc<"chunkApplied">[];
  adoptions: Doc<"chunkAdoptions">[];
}

/** A read's key: its name and arguments. A read whose answer is one document by that key (a
 * control, a document's parts, a map, a dictionary entry, a kept state, a counter, an admission, a
 * document by id) is implied by the document; one that found none, and every range or first of
 * one, is kept by its key. */
export const asked = (read: string, ...args: readonly (string | number | bigint | Cursor)[]) =>
  [
    read,
    ...args.map((arg) =>
      typeof arg === "object" ? `${arg.ts}.${arg.seq}.${arg.through ?? ""}` : `${arg}`,
    ),
  ].join("\u0000");

/** {@link Reads} over a `Recorded` reader's documents: a read the recording did not make reads,
 * given `further`, a field's documents at its control's version, and otherwise refuses: an
 * invariant with no `further`, and with it, for a read `further` cannot answer, the push's
 * {@link Behind} unread, which reads `S` again whole. */
export class Snapshot implements Reads {
  readonly #held: Held;
  /** Each document's parts, in order. */
  readonly #bodies = new Map<string, Doc<"chunkBodies">[]>();
  readonly #maps = new Map<string, Doc<"chunkMaps">>();
  readonly #asked: ReadonlySet<string>;
  readonly snapshot: bigint;
  readonly #behind: boolean;
  /** Whether the check took its writer's kept state in place of its rows ({@link Applied}). */
  readonly kept: boolean;

  constructor(
    snap: Snap,
    private readonly further?: Further,
  ) {
    this.snapshot = snap.snapshot;
    this.#behind = snap.behind === true;
    this.kept = snap.kept === true;
    this.#asked = new Set(snap.asked);
    this.#held = {
      ...snap,
      counters: snap.counters ?? [],
      applied: snap.applied ?? [],
      adoptions: snap.adoptions ?? [],
    };
    this.#hold(this.#held.bodies);
    for (const doc of this.#held.maps) this.#maps.set(`${doc.inc} ${doc.field}`, doc);
  }

  /** A field's documents and its writer's, read once a call ({@link Check.writer}), as one snap. */
  static join(this: void, snap: Snap, writer: Snap): Snap {
    return {
      ...snap,
      markers: writer.markers,
      admissions: writer.admissions,
      asked: [...writer.asked, ...snap.asked],
    };
  }

  /** The snap of `field` on a row a record of the call inserts, as a check would read it at
   * `snapshot`: no control and no row or kept state of `writer`, for no transaction before the
   * call holds the row's id ({@link Born}). */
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
      asked: [asked("head", field), asked("applied", field, writer), asked("own", field, writer)],
    };
  }

  /** {@link Behind}: an unstarted field's snap read again in the transaction, `again`, which
   * found no control there either, over `stale`, whose writer's rows and kept state it stands
   * on. */
  static again(this: void, stale: Snap, again: Snap): Snap {
    return {
      ...stale,
      snapshot: again.snapshot,
      asked: [...new Set([...stale.asked, ...again.asked])],
    };
  }

  #hold(docs: readonly Doc<"chunkBodies">[]): void {
    const touched = new Set<Doc<"chunkBodies">[]>();
    for (const doc of docs) {
      const key = `${doc.inc} ${doc.field}`;
      const parts = this.#bodies.get(key) ?? [];
      parts.push(doc);
      this.#bodies.set(key, parts);
      touched.add(parts);
    }
    for (const parts of touched) parts.sort((a, b) => compare(a.part ?? 0, b.part ?? 0));
  }

  /** `key`'s read as the recording made it; a read of a field's documents on a field whose control
   * it found none of finds none, for an unstarted field holds no document. */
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

  /** Each document's parts: the ones the recording read, and past them `further`'s at the field's
   * control version, the call's `S` read again whole when that control moved. */
  async parts(field: string, incs: readonly number[]): Promise<Doc<"chunkBodies">[][]> {
    const unread: number[] = [];
    for (const inc of incs)
      if (!this.#bodies.has(`${inc} ${field}`) && !this.#asked.has(asked("body", field, inc)))
        unread.push(inc);
    if (unread.length > 0 && this.#asked.has(asked("head", field))) unread.length = 0;
    if (unread.length > 0) {
      const control = await this.head(field);
      if (this.further === undefined || control === null)
        throw new EmbeddedInvariantError(`chunked: documents ${unread.join(", ")} unread`);
      const docs = await this.further.bodies(field, unread, control.version);
      const answered = new Set(docs?.map((doc) => doc.inc));
      if (docs === undefined || unread.some((inc) => !answered.has(inc)))
        throw new ConvexError({ embeddedUnread: true });
      this.#hold(docs);
    }
    return incs.map((inc) => this.#bodies.get(`${inc} ${field}`) ?? []);
  }

  map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    return this.#one(this.#maps.get(`${inc} ${field}`), asked("map", field, inc), field);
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
    const docs = this.#held.bodies.filter((doc) => doc.field === field && doc.inc > 0);
    return this.#range(docs, asked("bodies", field), field);
  }

  maps(field: string): Promise<Doc<"chunkMaps">[]> {
    return this.#range(
      this.#held.maps.filter((doc) => doc.field === field),
      asked("maps", field),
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

  /** The writer's held row of the field furthest in cursor order `way`. */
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

  applied(field: string, writer: string): Promise<Doc<"chunkApplied"> | null> {
    const found = this.#held.applied.find((doc) => doc.field === field && doc.writer === writer);
    return this.#one(found, asked("applied", field, writer));
  }

  states(field: string): Promise<Doc<"chunkApplied">[]> {
    return this.#range(
      this.#held.applied.filter((doc) => doc.field === field),
      asked("states", field),
    );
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

  adoptions(field: string): Promise<Doc<"chunkAdoptions">[]> {
    return this.#range(
      this.#held.adoptions.filter((doc) => doc.field === field),
      asked("adoptions", field),
      field,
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

  /** {@link Behind}: whether the push reads `S` again in its transaction, given the newest counter
   * its writer's admission row names there. */
  async behind(writer: string, logged?: number): Promise<boolean> {
    if (this.#behind) return true;
    return (await this.admission(writer))?.logged !== logged;
  }
}
