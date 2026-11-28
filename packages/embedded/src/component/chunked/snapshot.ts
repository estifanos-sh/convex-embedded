/**
 * A reader's documents carried across the component boundary: the check query reads a field on
 * its stale snapshot through `Recorded`, which keeps every document it read, and the push
 * reads the same documents again through {@link Snapshot}, so the field's state the handler runs
 * at is built by one implementation (`field.ts`) on both sides, and no document crosses twice.
 */
import { type Infer, v } from "convex/values";

import type { Applied, Behind } from "../../../../../docs/spec/fields/log.yaml";
import { compare } from "../../lib/compare";
import type { Doc, Id } from "../server";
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
}

/** {@link Reads} over a `Recorded` reader's documents: a read the recording did not make
 * answers nothing. */
export class Snapshot implements Reads {
  readonly #held: Held;
  /** Each document's parts, in order. */
  readonly #bodies = new Map<string, Doc<"chunkBodies">[]>();
  readonly #maps = new Map<string, Doc<"chunkMaps">>();
  readonly snapshot: bigint;
  readonly #behind: boolean;
  /** Whether the check took its writer's kept state in place of its rows ({@link Applied}). */
  readonly kept: boolean;

  constructor(snap: Snap) {
    this.snapshot = snap.snapshot;
    this.#behind = snap.behind === true;
    this.kept = snap.kept === true;
    this.#held = { ...snap, counters: snap.counters ?? [], applied: snap.applied ?? [] };
    for (const doc of this.#held.bodies) {
      const key = `${doc.inc} ${doc.field}`;
      const parts = this.#bodies.get(key) ?? [];
      parts.push(doc);
      this.#bodies.set(key, parts);
    }
    for (const parts of this.#bodies.values())
      parts.sort((a, b) => compare(a.part ?? 0, b.part ?? 0));
    for (const doc of this.#held.maps) this.#maps.set(`${doc.inc} ${doc.field}`, doc);
  }

  head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return Promise.resolve(this.#held.heads.find((doc) => doc.field === field) ?? null);
  }

  body(field: string, inc: number): Promise<Doc<"chunkBodies">[]> {
    return Promise.resolve(this.#bodies.get(`${inc} ${field}`) ?? []);
  }

  map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    return Promise.resolve(this.#maps.get(`${inc} ${field}`) ?? null);
  }

  name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    return Promise.resolve(
      this.#held.names.find((doc) => doc.field === field && doc.writer === writer) ?? null,
    );
  }

  named(field: string, index: number): Promise<Doc<"chunkNames"> | null> {
    return Promise.resolve(
      this.#held.names.find((doc) => doc.field === field && doc.index === index) ?? null,
    );
  }

  bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    return Promise.resolve(this.#held.bodies.filter((doc) => doc.field === field && doc.inc > 0));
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
    return Promise.resolve(this.#end(field, writer, -1));
  }

  newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return Promise.resolve(this.#end(field, writer, 1));
  }

  /** The writer's held row of the field furthest in cursor order `way`. */
  #end(field: string, writer: string, way: 1 | -1): Doc<"chunkRows"> | null {
    const ts = (doc: Doc<"chunkRows">): bigint => (typeof doc.ts === "bigint" ? doc.ts : 0n);
    let end: Doc<"chunkRows"> | null = null;
    for (const doc of this.#held.rows) {
      if (doc.field !== field || doc.writer !== writer) continue;
      const order = end === null ? way : compare(ts(doc), ts(end)) || compare(doc.seq, end.seq);
      if (order === way) end = doc;
    }
    return end;
  }

  applied(field: string, writer: string): Promise<Doc<"chunkApplied"> | null> {
    return Promise.resolve(
      this.#held.applied.find((doc) => doc.field === field && doc.writer === writer) ?? null,
    );
  }

  states(field: string): Promise<Doc<"chunkApplied">[]> {
    return Promise.resolve(this.#held.applied.filter((doc) => doc.field === field));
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

  /** {@link Behind}: whether the push reads `S` again in its transaction, given the newest counter
   * its writer's admission row names there. */
  async behind(writer: string, logged?: number): Promise<boolean> {
    if (this.#behind) return true;
    return (await this.admission(writer))?.logged !== logged;
  }
}
