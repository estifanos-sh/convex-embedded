import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { WRITER, Writer } from "../../sequence/id";
import { Codec } from "../../sequence/v2/codec";
import type { Override } from "../../sequence/v2/frame";
import type { Listed } from "../../sequence/v2/held";
import { Tag, type Under } from "../../sequence/v2/tag";
import type { Mark } from "../../sequence/v2/text";

/** A text's standing overrides and FIX 4 marks: the index of what its order's runs carry. */
export interface Held {
  readonly overrides: Listed<Override>;
  readonly marks: Listed<Mark>;
}

/**
 * A text version's overrides and FIX 4 marks (architecture v2 §3.5), as its version and head rows
 * keep them beside its tops: a writer's branch is the shared tree with its own overrides applied,
 * so a placement and a `B` find them here, never by walking the order.
 * `count (writer first under tag u64(pin))* count (writer u64(seq) first last)*`,
 * `under := 0x00 | 0x01 id`.
 */
export class Tracks {
  static encode(this: void, held: Held): ArrayBuffer {
    const bytes = Bytes.encode((out) => {
      out.count(held.overrides.length);
      for (const override of held.overrides) {
        out.raw(override.writer.bytes);
        Codec.id(out, override.first);
        if (override.under.kind === "start") out.byte(0);
        else {
          out.byte(1);
          Codec.id(out, override.under.id);
        }
        override.placed.write(out);
        out.count(override.pin);
      }
      out.count(held.marks.length);
      for (const mark of held.marks) {
        out.raw(mark.writer.bytes);
        out.count(mark.seq);
        Codec.id(out, mark.first);
        Codec.id(out, mark.last);
      }
    }, 16);
    return bytes.slice().buffer;
  }

  static decode(this: void, buffer: ArrayBuffer | undefined): Held {
    if (buffer === undefined) return { overrides: [], marks: [] };
    const reader = new Reader(new Uint8Array(buffer));
    const overrides: Override[] = [];
    for (let count = reader.count(); count > 0; count--) {
      const writer = new Writer(reader.take(WRITER).slice());
      const first = Codec.readId(reader);
      const under: Under =
        reader.tag(2) === 0 ? { kind: "start" } : { kind: "after", id: Codec.readId(reader) };
      const placed = Tag.read(reader);
      overrides.push({
        writer,
        first,
        under,
        placed,
        pin: Codec.number(reader, "an override's floor"),
      });
    }
    const marks: Mark[] = [];
    for (let count = reader.count(); count > 0; count--) {
      const writer = new Writer(reader.take(WRITER).slice());
      const seq = Codec.number(reader, "a mark's seq");
      const first = Codec.readId(reader);
      marks.push({ writer, seq, first, last: Codec.readId(reader) });
    }
    reader.finish();
    return { overrides, marks };
  }

  /** The writers whose overrides or marks stand. */
  static writers(this: void, held: Held): Writer[] {
    const out = new Map<string, Writer>();
    for (const { writer } of [...held.overrides, ...held.marks]) out.set(writer.hex, writer);
    return [...out.values()];
  }
}
