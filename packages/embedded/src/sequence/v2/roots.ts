/**
 * A version's tops as a snapshot's opening names them:
 * `opt(key summary lazy) opt(item) opt(item) opt(item) aliases`, the order's, the view's, and a
 * rich text's mark view's and starts', each item as a view page holds it (`Item.write`), and the field's reclaims
 * (`Aliases.write`). A device opens the version from the snapshot's pages by these.
 * `crates/sequence/src/v2/text.rs` `Roots` is the same.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Aliases } from "./aliases";
import { Codec } from "./codec";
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
  return { order, view, marks, starts, aliases };
}
