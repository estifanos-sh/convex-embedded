/** {@link Hold} */
import type { Doc, Id } from "../server";
import type { Address } from "../../sequence/chunk/fold";
import { type Held, type Snap, asked, spelled } from "./snapshot";
import type { Reads } from "./store";
import type { Cursor } from "./version";
import type { Placed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Hold } from "../../../../../docs/spec/fields/log.yaml";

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

export class Recorded implements Reads {
  readonly held: Held = empty();
  readonly #kept = new Set<string>();
  readonly #asked = new Set<string>();
  /** {@link Hold} */
  kept = false;
  #floor: number | undefined;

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
      ...(this.#floor === undefined ? {} : { floor: this.#floor }),
    };
  }

  /** docs/spec/sync/reset.md, Ids */
  async floor(): Promise<number> {
    this.#floor ??= await this.reads.floor();
    return this.#floor;
  }

  #keep<T extends { _id: string }>(into: T[], doc: T | null): T | null {
    if (doc !== null && !this.#kept.has(doc._id)) {
      this.#kept.add(doc._id);
      into.push(doc);
    }
    return doc;
  }

  #one<T extends { _id: string }>(into: T[], doc: T | null, key: string): T | null {
    if (doc === null) this.#asked.add(key);
    return this.#keep(into, doc);
  }

  #range<T extends { _id: string }>(into: T[], docs: readonly (T | null)[], key: string): void {
    this.#asked.add(key);
    for (const doc of docs) this.#keep(into, doc);
  }

  async head(field: string): Promise<Doc<"chunkHeads"> | null> {
    return this.#one(this.held.heads, await this.reads.head(field), asked("head", field));
  }

  async parts(
    field: string,
    incs: readonly number[],
    address?: Address,
  ): Promise<Doc<"chunkBodies">[][]> {
    const docs = await this.reads.parts(field, incs, address);
    for (const [at, parts] of docs.entries()) {
      if (parts.length === 0)
        this.#asked.add(asked("body", field, incs[at] ?? -1, ...spelled(address)));
      for (const doc of parts) this.#keep(this.held.bodies, doc);
    }
    return docs;
  }

  async map(field: string, inc: number, address?: Address): Promise<Doc<"chunkMaps"> | null> {
    return this.#one(
      this.held.maps,
      await this.reads.map(field, inc, address),
      asked("map", field, inc, ...spelled(address)),
    );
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

  async maps(field: string, since: number): Promise<Doc<"chunkMaps">[]> {
    const docs = await this.reads.maps(field, since);
    this.#range(this.held.maps, docs, asked("maps", field, since));
    return docs;
  }

  async names(field: string): Promise<Doc<"chunkNames">[]> {
    const docs = await this.reads.names(field);
    this.#range(this.held.names, docs, asked("names", field));
    return docs;
  }

  /** {@link Placed} */
  async fed(field: string, since: number): Promise<Doc<"chunkNames">[]> {
    const docs = await this.reads.fed(field, since);
    this.#range(this.held.names, docs, asked("fed", field, since));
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

  hostedField(table: string, after: string | undefined): Promise<string | undefined> {
    return this.reads.hostedField(table, after);
  }

  async admission(writer: string): Promise<Doc<"admissions"> | null> {
    const doc = await this.reads.admission(writer);
    return this.#one(this.held.admissions, doc, asked("admission", writer));
  }
}
