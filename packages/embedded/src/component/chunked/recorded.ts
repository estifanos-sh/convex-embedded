/**
 * {@link Reads} that keeps every document it read, and every read no document it kept answers,
 * which the check query answers as its `Snap`.
 */
import type { Doc, Id } from "../server";
import { type Held, type Snap, asked } from "./snapshot";
import type { Reads } from "./store";
import type { Cursor } from "./version";
import type { Applied } from "../../../../../docs/spec/fields/log.yaml";

const empty = (): Held => ({
  heads: [],
  bodies: [],
  maps: [],
  names: [],
  rows: [],
  markers: [],
  admissions: [],
  counters: [],
  applied: [],
  adoptions: [],
});

/** {@link Reads} that keeps what it read. */
export class Recorded implements Reads {
  readonly held: Held = empty();
  readonly #kept = new Set<string>();
  /** Each read no document it kept answers by its key alone: one that found none, and each range. */
  readonly #asked = new Set<string>();
  /** Whether the check took its writer's kept state in place of its rows ({@link Applied}). */
  kept = false;

  constructor(private readonly reads: Reads) {}

  get snapshot(): bigint {
    return this.reads.snapshot;
  }

  get snap(): Snap {
    return {
      snapshot: this.snapshot,
      ...this.held,
      asked: [...this.#asked],
      ...(this.kept ? { kept: true as const } : {}),
    };
  }

  #keep<T extends { _id: string }>(into: T[], doc: T | null): T | null {
    if (doc !== null && !this.#kept.has(doc._id)) {
      this.#kept.add(doc._id);
      into.push(doc);
    }
    return doc;
  }

  /** A read answering at most one document by its key: the document kept, or the read when none. */
  #one<T extends { _id: string }>(into: T[], doc: T | null, key: string): T | null {
    if (doc === null) this.#asked.add(key);
    return this.#keep(into, doc);
  }

  /** A read answering a range or the first of one: the read, and what it answered. */
  #range<T extends { _id: string }>(into: T[], docs: readonly (T | null)[], key: string): void {
    this.#asked.add(key);
    for (const doc of docs) this.#keep(into, doc);
  }

  async head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return this.#one(this.held.heads, await this.reads.head(field), asked("head", field));
  }

  async parts(field: string, incs: readonly number[]): Promise<Doc<"chunkBodies">[][]> {
    const docs = await this.reads.parts(field, incs);
    for (const [at, parts] of docs.entries()) {
      if (parts.length === 0) this.#asked.add(asked("body", field, incs[at] ?? -1));
      for (const doc of parts) this.#keep(this.held.bodies, doc);
    }
    return docs;
  }

  async map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    return this.#one(this.held.maps, await this.reads.map(field, inc), asked("map", field, inc));
  }

  async name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    const doc = await this.reads.name(field, writer);
    return this.#one(this.held.names, doc, asked("name", field, writer));
  }

  async named(field: string, index: number): Promise<Doc<"chunkNames"> | null> {
    const doc = await this.reads.named(field, index);
    return this.#one(this.held.names, doc, asked("named", field, index));
  }

  async bodies(field: string): Promise<Doc<"chunkBodies">[]> {
    const docs = await this.reads.bodies(field);
    this.#range(this.held.bodies, docs, asked("bodies", field));
    return docs;
  }

  async maps(field: string): Promise<Doc<"chunkMaps">[]> {
    const docs = await this.reads.maps(field);
    this.#range(this.held.maps, docs, asked("maps", field));
    return docs;
  }

  async names(field: string): Promise<Doc<"chunkNames">[]> {
    const docs = await this.reads.names(field);
    this.#range(this.held.names, docs, asked("names", field));
    return docs;
  }

  async rows(
    field: string,
    cursor: Cursor,
    upto: bigint,
    limit: number,
  ): Promise<Doc<"chunkRows">[]> {
    const docs = await this.reads.rows(field, cursor, upto, limit);
    this.#range(this.held.rows, docs, asked("rows", field, cursor, upto, limit));
    return docs;
  }

  async oldest(field: string, cursor: Cursor): Promise<Doc<"chunkRows"> | null> {
    const doc = await this.reads.oldest(field, cursor);
    this.#range(this.held.rows, [doc], asked("oldest", field, cursor));
    return doc;
  }

  async own(field: string, writer: string): Promise<Doc<"chunkRows">[]> {
    const docs = await this.reads.own(field, writer);
    this.#range(this.held.rows, docs, asked("own", field, writer));
    return docs;
  }

  async row(id: Id<"chunkRows">): Promise<Doc<"chunkRows"> | null> {
    return this.#one(this.held.rows, await this.reads.row(id), asked("row", id));
  }

  async status(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    const doc = await this.reads.status(field, writer);
    this.#range(this.held.rows, [doc], asked("status", field, writer));
    return doc;
  }

  async newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    const doc = await this.reads.newest(field, writer);
    this.#range(this.held.rows, [doc], asked("newest", field, writer));
    return doc;
  }

  async applied(field: string, writer: string): Promise<Doc<"chunkApplied"> | null> {
    const doc = await this.reads.applied(field, writer);
    return this.#one(this.held.applied, doc, asked("applied", field, writer));
  }

  async states(field: string): Promise<Doc<"chunkApplied">[]> {
    const docs = await this.reads.states(field);
    this.#range(this.held.applied, docs, asked("states", field));
    return docs;
  }

  async markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    const docs = await this.reads.markers(writer);
    this.#range(this.held.markers, docs, asked("markers", writer));
    return docs;
  }

  async marker(id: Id<"chunkMarkers">): Promise<Doc<"chunkMarkers"> | null> {
    return this.#one(this.held.markers, await this.reads.marker(id), asked("marker", id));
  }

  async hosted(field: string): Promise<Doc<"chunkHosted"> | null> {
    return this.#one(this.held.counters, await this.reads.hosted(field), asked("hosted", field));
  }

  async adoptions(field: string): Promise<Doc<"chunkAdoptions">[]> {
    const docs = await this.reads.adoptions(field);
    this.#range(this.held.adoptions, docs, asked("adoptions", field));
    return docs;
  }

  hostedField(table: string, after: string | undefined): Promise<string | undefined> {
    return this.reads.hostedField(table, after);
  }

  async admission(writer: string): Promise<Doc<"admissions"> | null> {
    const doc = await this.reads.admission(writer);
    return this.#one(this.held.admissions, doc, asked("admission", writer));
  }
}
