/**
 * A version's tops as a snapshot's opening names them (architecture v2 §7): `opt(key summary lazy)
 * opt(item)`, `item := (0x00 lp(key) u64(weight) lp(bytes) | 0x01 key) opt(digest) u8(lvl)
 * u64(weight) u64(leaves)`, the item as a view page holds it. A device opens the version from the
 * snapshot's pages by these. `crates/sequence/src/v2/text.rs` `Roots` is the same.
 */
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Codec } from "./codec";
import { Child } from "./order";
import { Key } from "./store";
import { Lazy, Summary } from "./summary";
import type { Roots } from "./text";
import { Item, type Node, Row } from "./view";

export function encodeRoots(roots: Roots): Uint8Array {
  return Bytes.encode((out) => {
    Codec.option(out, roots.order, (top) => {
      top.key.write(out);
      top.summary.write(out);
      top.lazy.write(out);
    });
    Codec.option(out, roots.view, (top) => {
      const node = top.node;
      if (node.kind === "leaf") {
        out.byte(0);
        out.bytes(node.leaf.key);
        out.count(node.leaf.weight);
        out.bytes(node.leaf.bytes);
      } else {
        out.byte(1);
        node.key.write(out);
      }
      Codec.option(out, top.digest, (digest) => out.raw(digest));
      out.byte(top.lvl);
      out.count(top.weight);
      out.count(top.leaves);
    });
  });
}

export function decodeRoots(bytes: Uint8Array): Roots {
  const reader = new Reader(bytes);
  const order = Codec.readOption(
    reader,
    () => new Child(Key.read(reader), Summary.read(reader), Lazy.read(reader)),
  );
  const view = Codec.readOption(reader, () => {
    let node: Node;
    if (reader.tag(2) === 0) {
      const key = reader.bytes().slice();
      const weight = Codec.number(reader, "a weight");
      node = { kind: "leaf", leaf: new Row(key, weight, reader.bytes().slice()) };
    } else node = { kind: "page", key: Key.read(reader) };
    const digest = Codec.readOption(reader, () => reader.take(32).slice());
    const lvl = reader.byte();
    const weight = Codec.number(reader, "a weight");
    return new Item(node, digest, lvl, weight, Codec.number(reader, "a leaf count"));
  });
  reader.finish();
  return { order, view };
}
