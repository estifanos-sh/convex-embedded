/**
 * G9 ({@link DroppedAt}), the TypeScript half of `crates/bench/src/scale/chains.rs`
 * `chains`: a pinned chain of 0, 10², 10³ and 10⁴ dropped tombstone runs after one item. A
 * placement's pass over it (absent from a record standing past the drop) and the `named` raise over
 * its gap each walk a number of nodes flat in the chain's length, at most two a level of height.
 */
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Id, Writer } from "../../src/sequence/id";
import { Collect } from "../../src/sequence/v2/collect";
import { Frame } from "../../src/sequence/v2/frame";
import { Lazy } from "../../src/sequence/v2/summary";
import { Tag } from "../../src/sequence/v2/tag";
import type { TextOp } from "../../src/sequence/v2/ops";
import { Text } from "../../src/sequence/v2/text";
import type { DroppedAt } from "../../../../docs/spec/fields/drops.md";

const writer = (index: number): Writer => Writer.replica(`gates writer-${index}`);

export class Chains {
  readonly #text = new Text(0);
  #seq = 0;

  #apply(op: TextOp): void {
    this.#seq += 1;
    this.#text.apply({ kind: "text", op }, new Tag(this.#seq, 0), undefined);
  }

  /** G9 for one chain length: the walks, and the order tree's height. */
  static chain(len: number): readonly [number, number, number] {
    const chains = new Chains();
    const first = new Id(writer(0), 0);
    chains.#apply({ kind: "insert", left: undefined, first, text: "a".repeat(1000) });
    const anchor = first.add(499);
    // The chain: `len` runs, each its own placement, right after the anchor, all deleted.
    const chained: Id[] = [];
    for (let at = 0; at < len; at++) {
      const id = new Id(writer(1 + (at % 2)), at);
      chains.#apply({ kind: "insert", left: anchor, first: id, text: "x" });
      chained.push(id);
    }
    for (const id of chained) chains.#apply({ kind: "delete", interval: { first: id, last: id } });
    chains.#seq += 1;
    const order = chains.#text.order;
    for (const id of chained) Collect.drop(order, id, 1, chains.#seq);
    const spot = order.locate(anchor);
    if (spot === undefined) throw new EmbeddedInvariantError("g9: no anchor");
    const from = spot.total + 1;
    const frame = Frame.of(order, writer(0), chains.#text.overrides);
    let before = order.reads;
    const through = frame.present(order, from, chains.#seq);
    const read = order.reads - before;
    if (through !== from + len)
      throw new EmbeddedInvariantError(`g9: read-through landed at ${through}, not ${from + len}`);
    before = order.reads;
    chains.#seq += 1;
    order.tag(from, from + Math.max(len, 1), new Lazy(undefined, undefined, chains.#seq));
    const raise = order.reads - before;
    return [read, raise, order.height];
  }

  static lines(): string[] {
    const [read0, raise0, h0] = Chains.chain(0);
    const out = [`g9 chain=0 read-through=${read0} named-raise=${raise0} order-height=${h0}`];
    const reads: number[] = [];
    let pass = true;
    for (const len of [100, 1_000, 10_000]) {
      const [read, raise, h] = Chains.chain(len);
      reads.push(read);
      pass &&= read <= 2 * h && raise <= 2 * h;
      const slack = 2 * Math.max(h - h0, 0);
      // G9: flat in the chain's length, at most two nodes a level of height. The length-0 walk
      // plus 2·Δh is printed beside it: a chain that straddles a leaf boundary at the same height
      // reads the leaf after it too.
      out.push(
        `g9 chain=${len} read-through=${read} named-raise=${raise} order-height=${h} bound(2 a level)=${2 * h} pass=${read <= 2 * h && raise <= 2 * h} length-0+2dh=${read0 + slack} within-length-0+2dh=${read <= read0 + slack && raise <= raise0 + slack}`,
      );
    }
    // The line `run.ts --race scale` reads.
    out.push(
      `gate ${JSON.stringify({ item: "G9", gate: "chains (TS)", unit: "nodes a read through a chain walks", n: 1_000, m: 10_000, at: reads[1], atM: reads[2], bound: "<= 2 a level of height", pass })}`,
    );
    return out;
  }
}
