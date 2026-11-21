import { Reader } from "../../src/lib/reader";
import { Writer as Bytes } from "../../src/lib/writer";
import { Codec, Writers } from "../../src/sequence/codec";
import { Frontier, Ops, Row } from "../../src/sequence/fold/row";
import { WRITER, Writer } from "../../src/sequence/id";
import type { Named as NamedLaw } from "../../../../docs/spec/fields/merge.yaml";

/**
 * The reader of a feed's rows, each spelled against its writer's last logged row
 * (`crates/sequence/src/fold/row.rs`, `named`): it holds that last row of each writer it has read.
 * {@link NamedLaw}
 */
export class Spelled {
  readonly #bases = new Map<string, Row>();

  /** The row `bytes` spell, or `undefined` where this reader holds another row of its writer than the one it stands on. */
  read(bytes: Uint8Array): Row | undefined {
    const reader = new Reader(bytes);
    const writer = new Writer(reader.take(WRITER).slice());
    const counter = Codec.number(reader, "a u64 within a safe integer");
    const below = Codec.number(reader, "a u64 within a safe integer");
    let base: Row | undefined;
    if (below !== 0) {
      if (counter <= below) reader.refuse("a base below its row");
      base = this.#bases.get(writer.hex);
      if (base?.counter !== counter - below) return undefined;
    }
    const stamp = (base?.stamp ?? 0) + reader.i64();
    if (!Number.isSafeInteger(stamp) || stamp < 0) reader.refuse("a stamp within a safe integer");
    const entries = base?.frontier.entries ?? [];
    const frontier = new Frontier(entries);
    if (base !== undefined) frontier.raise(writer, base.counter);
    const count = reader.count();
    let last: Writer | undefined;
    for (let at = 0; at < count; at++) {
      const place = Codec.number(reader, "a u64 within a safe integer");
      const named =
        place === 0
          ? new Writer(reader.take(WRITER).slice())
          : (entries[place - 1]?.[0] ?? reader.refuse("a writer its base names"));
      const raised = Codec.number(reader, "a u64 within a safe integer");
      if ((last !== undefined && last.hex >= named.hex) || raised <= frontier.get(named))
        reader.refuse("a delta in writer order that raises");
      last = named;
      frontier.raise(named, raised);
    }
    const ids = new Writers();
    const held = Bytes.encode((out) => {
      frontier.entries.forEach(([named], slot) => {
        out.count(slot);
        out.raw(named.bytes);
      });
    });
    const slots = new Reader(held);
    for (let at = 0; at < frontier.entries.length; at++) ids.readWriter(slots);
    const ops = [];
    const length = reader.count();
    for (let at = 0; at < length; at++) ops.push(Ops.read(reader, ids));
    reader.finish();
    const row = new Row(writer, counter, stamp, frontier, ops);
    const prior = this.#bases.get(writer.hex);
    if (prior === undefined || row.counter > prior.counter) this.#bases.set(writer.hex, row);
    return row;
  }
}
