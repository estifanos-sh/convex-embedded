import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { WRITER, Writer } from "../../sequence/id";
import { Codec } from "../../sequence/v2/codec";
import type { Override } from "../../sequence/v2/frame";
import type { Listed } from "../../sequence/v2/held";
import { Tag, type Under } from "../../sequence/v2/tag";
import type { Mark } from "../../sequence/v2/text";
import type { Branches } from "../../../../../docs/spec/fields/conflicts.yaml";

/**
 * A text's standing overrides and own-authored-delete marks: the index of what its order's runs
 * carry.
 */
export interface Held {
  readonly overrides: Listed<Override>;
  readonly marks: Listed<Mark>;
}

/**
 * Overrides and own-authored-delete marks ({@link Branches}) as one writer's fold
 * cursor and a `B`'s frame keep them, and each entry as its `tracks` row holds it (`Standing`): a
 * writer's branch is the shared tree with its own overrides applied, so a placement and a `B` find
 * them here, never by walking the order. `count (writer first under tag u64(pin))* count (writer
 * u64(seq) first last)*`, `under := 0x00 | 0x01 id`.
 */
export class Tracks {
  static encode(this: void, held: Held): ArrayBuffer {
    const bytes = Bytes.encode((out) => {
      out.count(held.overrides.length);
      for (const override of held.overrides) Tracks.writeOverride(out, override);
      out.count(held.marks.length);
      for (const mark of held.marks) Tracks.writeMark(out, mark);
    }, 16);
    return bytes.slice().buffer;
  }

  static decode(this: void, buffer: ArrayBuffer | undefined): Held {
    if (buffer === undefined) return { overrides: [], marks: [] };
    const reader = new Reader(new Uint8Array(buffer));
    const overrides: Override[] = [];
    for (let count = reader.count(); count > 0; count--)
      overrides.push(Tracks.readOverride(reader));
    const marks: Mark[] = [];
    for (let count = reader.count(); count > 0; count--) marks.push(Tracks.readMark(reader));
    reader.finish();
    return { overrides, marks };
  }

  static writeOverride(this: void, out: Bytes, override: Override): void {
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

  static readOverride(this: void, reader: Reader): Override {
    const writer = new Writer(reader.take(WRITER).slice());
    const first = Codec.readId(reader);
    const under: Under =
      reader.tag(2) === 0 ? { kind: "start" } : { kind: "after", id: Codec.readId(reader) };
    const placed = Tag.read(reader);
    return { writer, first, under, placed, pin: Codec.number(reader, "an override's floor") };
  }

  static writeMark(this: void, out: Bytes, mark: Mark): void {
    out.raw(mark.writer.bytes);
    out.count(mark.seq);
    Codec.id(out, mark.first);
    Codec.id(out, mark.last);
  }

  static readMark(this: void, reader: Reader): Mark {
    const writer = new Writer(reader.take(WRITER).slice());
    const seq = Codec.number(reader, "a mark's seq");
    const first = Codec.readId(reader);
    return { writer, seq, first, last: Codec.readId(reader) };
  }
}
