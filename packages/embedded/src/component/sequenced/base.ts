import { EmbeddedInvariantError } from "../../lib/error";
import { Hasher, Hex } from "../../lib/digest";
import { Keyed } from "../../lib/domain";
import { scalars } from "../../sequence/proto/delta";
import { Writer } from "../../sequence/proto/id";
import { Record } from "../../sequence/proto/op";
import { type Pending, Push } from "../../sequence/proto/push";
import type { QueryCtx } from "../server";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import { Copy } from "./copy";
import { Rows } from "./rows";
import { Secret } from "./secret";

/** A record of the batch whose `B` is read, as it merges when its push runs. */
export type Batched = Pending & { readonly field: string };

/**
 * `B` for a record queued for the sequencer (protocol §4.2): canonical(base) from the immutable
 * copy, and the writer's `pending` records (its merged records canonical(base) lacks, by counter)
 * on top, so the read conflicts with no other push and with no sequencer batch. It is handed to
 * the push that compiles against it sealed as a `base-token`, which names the writer, the field,
 * the base, the oldest seq its placement reads and the text.
 */
export class Base {
  private constructor(
    private readonly db: QueryCtx["db"],
    private readonly secret: Uint8Array,
  ) {}

  static async open(this: void, db: QueryCtx["db"]): Promise<Base> {
    return new Base(db, await Secret.read(db));
  }

  seal(writer: Uint8Array, field: string, base: number, needs: number, text: string): string {
    return Hex.encode(
      Hasher.keyed(Keyed.BASE_TOKEN, this.secret)
        .bytes(writer)
        .text(field)
        .fixed(Bytes.u64(base))
        .fixed(Bytes.u64(needs))
        .text(text)
        .finish(),
    );
  }

  /** Refuses a `B` this deployment did not hand over for this writer, field and base. */
  verify(writer: Uint8Array, field: string, base: number, read: Based): void {
    if (this.seal(writer, field, base, read.needs, read.text) !== read.token)
      throw new EmbeddedInvariantError("sequencer: a push's base is not the one handed over");
  }

  /** `B`; a pending record of the same batch is taken from `batch` as it will merge, not read. */
  async read(
    field: string,
    writer: Uint8Array,
    base: number,
    pending: readonly number[],
    batch: ReadonlyMap<number, Batched>,
  ): Promise<Based> {
    const db = this.db;
    const text = await new Copy(db, field).text(base);
    if (text === undefined)
      throw new EmbeddedInvariantError("sequencer: a base below the copy's oldest");
    const hex = new Writer(writer).hex;
    const records: Pending[] = [];
    for (const counter of pending) {
      const held = batch.get(counter);
      if (held !== undefined) {
        if (held.field === field) records.push(held);
        continue;
      }
      const record = await db
        .query("records")
        .withIndex("by_hex_and_counter", (q) => q.eq("hex", hex).eq("counter", counter))
        .unique();
      if (record !== null && record.field === field && record.merged)
        records.push({
          merged: true,
          base: record.base,
          clock: record.clock,
          changes: Record.parse(Bytes.of(record.changes)),
          removed: record.removed,
        });
    }
    if (records.length === 0)
      return { text, token: this.seal(writer, field, base, base, text), needs: base };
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
    const needs = Math.min(base, floor - 1);
    return { text: ahead, token: this.seal(writer, field, base, needs, ahead), needs };
  }
}
