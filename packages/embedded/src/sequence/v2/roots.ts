/**
 * A version's tops as a snapshot's opening names them:
 * `opt(key summary lazy) opt(item) opt(item) opt(item) aliases own`, the order's, the view's, and
 * a rich text's mark view's and starts', each item as a view page holds it (`Item.write`), the
 * field's reclaims (`Aliases.write`), and the order's runs its writers placed as their own past
 * their bases (`Order.own`, `count (writer u64(seq) id u32(len))*`, ordered by writer and seq). A device opens the version from the snapshot's pages by these.
 * `crates/sequence/src/v2/text.rs` `Roots` is the same.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Aliases } from "./aliases";
import { Codec, Writers } from "./codec";
import { Held, OWN } from "./held";
import type { Own } from "./integrate";
import { Child } from "./order";
import { Key } from "./store";
import { Lazy, Summary } from "./summary";
import type { Roots } from "./text";
import { Item } from "./view";

export function encodeRoots(roots: Roots): Uint8Array {
  return Bytes.encode((out) => {
    Codec.option(out, roots.order, (top) => {
      top.key.write(out);
      top.summary.write(out);
      top.lazy.write(out);
    });
    Codec.option(out, roots.view, (top) => top.write(out));
    Codec.option(out, roots.marks, (top) => top.write(out));
    Codec.option(out, roots.starts, (top) => top.write(out));
    roots.aliases.write(out);
    writeOwn(out, roots.own);
  });
}

export function decodeRoots(bytes: Uint8Array): Roots {
  const reader = new Reader(bytes);
  const roots = readRoots(reader);
  reader.finish();
  return roots;
}

export function readRoots(reader: Reader): Roots {
  const order = Codec.readOption(
    reader,
    () => new Child(Key.read(reader), Summary.read(reader), Lazy.read(reader)),
  );
  const view = Codec.readOption(reader, () => Item.read(reader));
  const marks = Codec.readOption(reader, () => Item.read(reader));
  const starts = Codec.readOption(reader, () => Item.read(reader));
  const aliases = Aliases.read(reader);
  const own = readOwn(reader);
  return { order, view, marks, starts, aliases, own };
}

function writeOwn(out: Bytes, own: Held<Own>): void {
  const ids = new Writers();
  const held = [...own].sort(
    (a, b) =>
      (a.writer.hex < b.writer.hex ? -1 : a.writer.hex > b.writer.hex ? 1 : 0) || a.seq - b.seq,
  );
  out.count(held.length);
  for (const entry of held) {
    ids.writer(out, entry.writer);
    out.u64(BigInt(entry.seq));
    ids.id(out, entry.first);
    out.u32(entry.len);
  }
}

function readOwn(reader: Reader): Held<Own> {
  const ids = new Writers();
  const own: Own[] = [];
  for (let count = reader.count(); count > 0; count--)
    own.push({
      writer: ids.readWriter(reader),
      seq: Number(reader.u64()),
      first: ids.readId(reader),
      len: reader.u32(),
    });
  return new Held(OWN, own);
}
