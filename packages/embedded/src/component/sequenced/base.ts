import { EmbeddedInvariantError } from "../../lib/error";
import { Hasher, Hex } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import { Writer } from "../../sequence/id";
import type { Own } from "../../sequence/lanes";
import { decodeEdits } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { State } from "../../sequence/state";
import { scalars } from "../../sequence/text/delta";
import { type Pending, Push, Record } from "../../sequence/text/push";
import type { QueryCtx } from "../server";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import { Copy } from "./copy";
import { Owns } from "./owns";
import { Rows } from "./rows";
import { Secret } from "./secret";
import { States } from "./states";
import { Versions } from "./versions";
import { View } from "./view";

/** A record of the batch whose `B` is read, as it merges when its push runs, by field. */
export type Batched =
  | { readonly kind: "text"; readonly pending: Pending }
  | { readonly kind: "state"; readonly own: Own };

/** The key a batched record's write of one field is held under. */
export function batchedKey(counter: number, field: string): string {
  return `${counter}\u0000${field}`;
}

/**
 * `B` for a record queued for the sequencer (protocol §4.2): canonical(base) from the immutable
 * copy (a text's) or bases (any other kind's), and the writer's `pending` records (its merged
 * records canonical(base) lacks, by counter) on top, so the read conflicts with no other push and
 * with no sequencer batch. It is handed to the push that compiles against it sealed as a
 * `base-token`, which names the writer, the field, the base, the oldest seq its placement reads
 * and what `B` holds.
 */
export class Base {
  constructor(
    private readonly db: QueryCtx["db"],
    /** None before any field exists: no head stands to seal a `B` of. */
    private readonly secret: Uint8Array | undefined,
  ) {}

  static async open(this: void, db: QueryCtx["db"]): Promise<Base> {
    return new Base(db, await Secret.find(db));
  }

  seal(writer: Uint8Array, field: string, read: Omit<Based, "token">): string {
    if (this.secret === undefined)
      throw new EmbeddedInvariantError("sequencer: a base sealed before any field");
    const hasher = Hasher.keyed(Keyed.BASE_TOKEN, this.secret)
      .bytes(writer)
      .text(field)
      .fixed(Bytes.u64(read.base))
      .fixed(Bytes.u64(read.needs));
    if (read.text !== undefined) hasher.fixed(Uint8Array.of(0)).text(read.text);
    else
      hasher
        .fixed(Uint8Array.of(1))
        .bytes(Bytes.of(read.state ?? new ArrayBuffer(0)))
        .bytes(Bytes.of(read.fixes ?? new ArrayBuffer(0)));
    return Hex.encode(hasher.finish());
  }

  /**
   * Refuses a `B` this deployment did not hand over for this writer and field. An unsealed one is
   * a field's empty `B` before its head exists (`empty`), which its writer starts.
   */
  verify(writer: Uint8Array, field: string, read: Based): void {
    if (read.token !== "" && this.seal(writer, field, read) !== read.token)
      throw new EmbeddedInvariantError("sequencer: a push's base is not the one handed over");
  }

  /**
   * `B` of `field` (of `kind`, a text when absent) at `base`; a pending record of the same batch
   * is taken from `batch` as it will merge, not read.
   */
  async read(
    field: string,
    kind: Kind | undefined,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Promise<Based> {
    const unsealed =
      kind === undefined || kind.kind === "text"
        ? await this.#text(field, writer, base, pending, batch)
        : await this.#state(field, kind, writer, base, pending, batch);
    return { ...unsealed, token: this.seal(writer, field, unsealed) };
  }

  /**
   * `B` of a field no head row holds yet: empty, at seq 0, and unsealed: it names nothing the
   * deployment holds, and a write on it starts the field, which a head that exists refuses.
   */
  static empty(this: void, kind: Kind | undefined): Based {
    return kind === undefined || kind.kind === "text"
      ? { base: 0, text: "", needs: 0, token: "" }
      : {
          base: 0,
          state: Bytes.buffer(States.encode(new State(kind))),
          fixes: Bytes.buffer(Owns.fixes([])),
          needs: 0,
          token: "",
        };
  }

  /** The writer's merged write of `field` under `counter`, as a record row holds it. */
  async #record(writer: Uint8Array, counter: number, field: string) {
    const record = await this.db
      .query("records")
      .withIndex("by_hex_and_counter_and_field", (q) =>
        q.eq("hex", new Writer(writer).hex).eq("counter", counter).eq("field", field),
      )
      .unique();
    return record !== null && record.merged ? record : undefined;
  }

  async #text(
    field: string,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Promise<Omit<Based, "token">> {
    const db = this.db;
    const text = await new Copy(db, field).text(base);
    if (text === undefined)
      throw new EmbeddedInvariantError("sequencer: a base below the copy's oldest");
    const records: Pending[] = [];
    for (const counter of pending) {
      const held = batch.get(batchedKey(counter, field));
      if (held !== undefined) {
        if (held.kind === "text") records.push(held.pending);
        continue;
      }
      const record = await this.#record(writer, counter, field);
      if (record !== undefined)
        records.push({
          merged: true,
          base: record.base,
          clock: record.clock,
          changes: Record.parse(Bytes.of(record.changes)),
          removed: record.removed,
        });
    }
    if (records.length === 0) return { base, text, needs: base };
    const from = Math.min(...records.map((record) => record.base));
    const rows = new Rows(db, field, base);
    const floor = Push.floor(writer, from, await rows.since(from));
    let length: number | undefined;
    if (floor - 1 === base) length = scalars(text);
    else if (floor - 1 === 0) length = scalars((await new Copy(db, field).text(0)) ?? "");
    else length = (await rows.at(floor - 1))?.length;
    if (length === undefined) throw new EmbeddedInvariantError("sequencer: a branch below the log");
    const logged = await rows.since(floor - 1);
    const ahead = Push.ahead(writer, base, text, { length, logged, floor }, records);
    // The sequencer places this record on its writer's branch from the oldest of these bases: the
    // log must keep it until then.
    return { base, text: ahead, needs: Math.min(base, floor - 1) };
  }

  async #state(
    field: string,
    kind: Kind,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<string, Batched>,
  ): Promise<Omit<Based, "token">> {
    const author = new Writer(writer);
    const owns: Own[] = [];
    for (const counter of pending) {
      const held = batch.get(batchedKey(counter, field));
      if (held !== undefined) {
        if (held.kind === "state") owns.push(held.own);
        continue;
      }
      const record = await this.#record(writer, counter, field);
      if (record !== undefined)
        owns.push({
          counter,
          base: record.base,
          clock: record.clock,
          writer: author,
          edits: decodeEdits(Bytes.of(record.changes)),
          fixes: record.fixes === undefined ? [] : Owns.parse(Bytes.of(record.fixes)),
        });
    }
    const viewed = await new View(new Versions(this.db, field, kind)).read(author, base, owns);
    return {
      base,
      state: Bytes.buffer(States.encode(viewed.state)),
      fixes: Bytes.buffer(Owns.fixes(viewed.fixes)),
      needs: viewed.needs,
    };
  }
}
