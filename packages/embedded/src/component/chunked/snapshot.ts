/**
 * A reader's documents carried across the component boundary: the check query reads a field on
 * its stale snapshot through {@link Recorded}, which keeps every document it read, and the push
 * reads the same documents again through {@link Snapshot}, so the field's state the handler runs
 * at is built by one implementation (`field.ts`) on both sides, and no document crosses twice.
 */
import { type Infer, v } from "convex/values";

import type { Doc, Id } from "../server";
import type { Reads } from "./store";
import type { Cursor } from "./version";

export const snapValidator = v.object({
  snapshot: v.int64(),
  heads: v.array(v.any()),
  bodies: v.array(v.any()),
  maps: v.array(v.any()),
  names: v.array(v.any()),
  rows: v.array(v.any()),
  markers: v.array(v.any()),
  admissions: v.array(v.any()),
  counters: v.optional(v.array(v.any())),
  /** The call's ops name a state past this snapshot's, so the push reads `S` in its transaction. */
  behind: v.optional(v.literal(true)),
});
export type Snap = Infer<typeof snapValidator>;

interface Held {
  heads: Doc<"chunkHeads">[];
  bodies: Doc<"chunkBodies">[];
  maps: Doc<"chunkMaps">[];
  names: Doc<"chunkNames">[];
  rows: Doc<"chunkRows">[];
  markers: Doc<"chunkMarkers">[];
  admissions: Doc<"admissions">[];
  counters: Doc<"chunkHosted">[];
}

const empty = (): Held => ({
  heads: [],
  bodies: [],
  maps: [],
  names: [],
  rows: [],
  markers: [],
  admissions: [],
  counters: [],
});

/** {@link Reads} that keeps what it read. */
export class Recorded implements Reads {
  readonly held: Held = empty();
  readonly #kept = new Set<string>();

  constructor(private readonly reads: Reads) {}

  get snapshot(): bigint {
    return this.reads.snapshot;
  }

  get snap(): Snap {
    return { snapshot: this.snapshot, ...this.held };
  }

  #keep<T extends { _id: string }>(into: T[], doc: T | null): T | null {
    if (doc !== null && !this.#kept.has(doc._id)) {
      this.#kept.add(doc._id);
      into.push(doc);
    }
    return doc;
  }

  async head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return this.#keep(this.held.heads, await this.reads.head(field));
  }

  async body(field: string, inc: number): Promise<Doc<"chunkBodies"> | null> {
    return this.#keep(this.held.bodies, await this.reads.body(field, inc));
  }

  async map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    return this.#keep(this.held.maps, await this.reads.map(field, inc));
  }

  async name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    return this.#keep(this.held.names, await this.reads.name(field, writer));
  }

  async bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    const docs = await this.reads.bodies(field);
    for (const doc of docs) this.#keep(this.held.bodies, doc);
    return docs;
  }

  async maps(field: string): Promise<Doc<"chunkMaps">[]> {
    const docs = await this.reads.maps(field);
    for (const doc of docs) this.#keep(this.held.maps, doc);
    return docs;
  }

  async names(field: string): Promise<Doc<"chunkNames">[]> {
    const docs = await this.reads.names(field);
    for (const doc of docs) this.#keep(this.held.names, doc);
    return docs;
  }

  async rows(
    field: string,
    cursor: Cursor,
    upto: bigint,
    limit: number,
  ): Promise<Doc<"chunkRows">[]> {
    const docs = await this.reads.rows(field, cursor, upto, limit);
    for (const doc of docs) this.#keep(this.held.rows, doc);
    return docs;
  }

  async oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null> {
    return this.#keep(this.held.rows, await this.reads.oldest(field, cursor));
  }

  async own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    const docs = await this.reads.own(field, writer);
    for (const doc of docs) this.#keep(this.held.rows, doc);
    return docs;
  }

  async row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null> {
    return this.#keep(this.held.rows, await this.reads.row(id));
  }

  async status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.#keep(this.held.rows, await this.reads.status(field, writer));
  }

  async markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    const docs = await this.reads.markers(writer);
    for (const doc of docs) this.#keep(this.held.markers, doc);
    return docs;
  }

  async marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null> {
    return this.#keep(this.held.markers, await this.reads.marker(id));
  }

  async hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    return this.#keep(this.held.counters, await this.reads.hosted(field));
  }

  hostedField(table: string, after: string | undefined): Promise<string | undefined> {
    return this.reads.hostedField(table, after);
  }

  async admission(writer: string): Promise<Doc<"admissions"> | null> {
    return this.#keep(this.held.admissions, await this.reads.admission(writer));
  }
}

/** {@link Reads} over a {@link Recorded} reader's documents: a read the recording did not make
 * answers nothing. */
export class Snapshot implements Reads {
  readonly #held: Held;
  readonly #bodies = new Map<string, Doc<"chunkBodies">>();
  readonly #maps = new Map<string, Doc<"chunkMaps">>();
  readonly snapshot: bigint;

  constructor(snap: Snap) {
    this.snapshot = snap.snapshot;
    this.#held = { ...snap, counters: snap.counters ?? [] };
    for (const doc of this.#held.bodies) this.#bodies.set(`${doc.inc} ${doc.field}`, doc);
    for (const doc of this.#held.maps) this.#maps.set(`${doc.inc} ${doc.field}`, doc);
  }

  head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return Promise.resolve(this.#held.heads.find((doc) => doc.field === field) ?? null);
  }

  body(field: string, inc: number): Promise<Doc<"chunkBodies"> | null> {
    return Promise.resolve(this.#bodies.get(`${inc} ${field}`) ?? null);
  }

  map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    return Promise.resolve(this.#maps.get(`${inc} ${field}`) ?? null);
  }

  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    return Promise.resolve(
      this.#held.names.find((doc) => doc.field === field && doc.writer === writer) ?? null,
    );
  }

  bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    return Promise.resolve(this.#held.bodies.filter((doc) => doc.field === field));
  }

  maps(field: string): Promise<Doc<"chunkMaps">[]> {
    return Promise.resolve(this.#held.maps.filter((doc) => doc.field === field));
  }

  names(field: string): Promise<Doc<"chunkNames">[]> {
    return Promise.resolve(this.#held.names.filter((doc) => doc.field === field));
  }

  rows(field: string): Promise<Doc<"chunkRows">[]> {
    return Promise.resolve(this.#held.rows.filter((doc) => doc.field === field));
  }

  oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null> {
    return Promise.resolve(
      this.#held.rows.find(
        (doc) =>
          doc.field === field &&
          (doc.ts !== cursor.ts || doc.seq > cursor.seq) &&
          (typeof doc.ts !== "bigint" || doc.ts >= cursor.ts),
      ) ?? null,
    );
  }

  own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    return Promise.resolve(
      this.#held.rows.filter((doc) => doc.field === field && doc.writer === writer),
    );
  }

  row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null> {
    return Promise.resolve(this.#held.rows.find((doc) => doc._id === id) ?? null);
  }

  status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    const ts = (doc: Doc<"chunkRows">): bigint => (typeof doc.ts === "bigint" ? doc.ts : 0n);
    let first: Doc<"chunkRows"> | null = null;
    for (const doc of this.#held.rows)
      if (
        doc.field === field &&
        doc.writer === writer &&
        (first === null || ts(doc) < ts(first) || (ts(doc) === ts(first) && doc.seq < first.seq))
      )
        first = doc;
    return Promise.resolve(first);
  }

  markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    return Promise.resolve(this.#held.markers.filter((doc) => doc.writer === writer));
  }

  marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null> {
    return Promise.resolve(this.#held.markers.find((doc) => doc._id === id) ?? null);
  }

  hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    return Promise.resolve(this.#held.counters.find((doc) => doc.field === field) ?? null);
  }

  hostedField(): Promise<string | undefined> {
    return Promise.resolve(undefined);
  }

  admission(writer: string): Promise<Doc<"admissions"> | null> {
    return Promise.resolve(this.#held.admissions.find((doc) => doc.writer === writer) ?? null);
  }
}
