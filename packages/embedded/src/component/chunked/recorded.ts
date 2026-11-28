/**
 * {@link Reads} that keeps every document it read, which the check query answers as its `Snap`.
 */
import type { Doc, Id } from "../server";
import type { Held, Snap } from "./snapshot";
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
});

/** {@link Reads} that keeps what it read. */
export class Recorded implements Reads {
  readonly held: Held = empty();
  readonly #kept = new Set<string>();
  /** Whether the check took its writer's kept state in place of its rows ({@link Applied}). */
  kept = false;

  constructor(private readonly reads: Reads) {}

  get snapshot(): bigint {
    return this.reads.snapshot;
  }

  get snap(): Snap {
    return { snapshot: this.snapshot, ...this.held, ...(this.kept ? { kept: true as const } : {}) };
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

  async body(field: string, inc: number): Promise<Doc<"chunkBodies">[]> {
    const docs = await this.reads.body(field, inc);
    for (const doc of docs) this.#keep(this.held.bodies, doc);
    return docs;
  }

  async map(field: string, inc: number): Promise<Doc<"chunkMaps"> | null> {
    return this.#keep(this.held.maps, await this.reads.map(field, inc));
  }

  async name(field: string, writer: string): Promise<Doc<"chunkNames"> | null> {
    return this.#keep(this.held.names, await this.reads.name(field, writer));
  }

  async named(field: string, index: number): Promise<Doc<"chunkNames"> | null> {
    return this.#keep(this.held.names, await this.reads.named(field, index));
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

  async newest(field: string, writer: string): Promise<Doc<"chunkRows"> | null> {
    return this.#keep(this.held.rows, await this.reads.newest(field, writer));
  }

  async applied(field: string, writer: string): Promise<Doc<"chunkApplied"> | null> {
    return this.#keep(this.held.applied, await this.reads.applied(field, writer));
  }

  async states(field: string): Promise<Doc<"chunkApplied">[]> {
    const docs = await this.reads.states(field);
    for (const doc of docs) this.#keep(this.held.applied, doc);
    return docs;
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
