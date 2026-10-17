/**
 * The quadratics audit's twentieth item, held: a text of `count` scalars typed apart is cloned and
 * one scalar typed into the clone, and the elements the clone and the write step over are counted.
 * A run tree and an order keep their tables in chunks a clone shares (`Slots`, `Starts`,
 * `Shelves`), so the write copies the chunks it changes and the path to them (`Dir`), never the
 * tables. Every copy the engine makes goes through an array's or a map's iterator (a spread, `new
 * Map`) or an array's `slice`, which the count wraps for the clone and the write alone; it counts
 * the pages a descent steps through too, which are bounded by the page budget.
 */
import { Writer } from "../../src/sequence/id";
import type { Change } from "../../src/sequence/op";
import { Mint } from "../../src/sequence/v2/mint";
import { Text } from "../../src/sequence/v2/text";

export class SlotsCost {
  static #type(text: Text, mint: Mint, seq: number, change: Change): void {
    text.resolve(
      [change],
      { writer: mint.writer, base: seq - 1, pin: 0, seq, own: true, names: false },
      mint,
    );
  }

  /** The elements iterated by one clone of a text of `count` scalars and one scalar typed into it. */
  static run(count: number): number {
    const text = new Text(0);
    const mint = new Mint(Writer.replica("slots"), 0);
    for (let seq = 1; seq <= count; seq++)
      SlotsCost.#type(text, mint, seq, { kind: "insert", rank: 0, text: "a" });
    const arrays = Array.prototype[Symbol.iterator];
    const maps = Map.prototype[Symbol.iterator];
    const slice = Array.prototype.slice;
    let stepped = 0;
    function* counted<T>(inner: Iterator<T>): Generator<T, void, undefined> {
      for (let next = inner.next(); next.done !== true; next = inner.next()) {
        stepped += 1;
        yield next.value;
      }
    }
    Array.prototype[Symbol.iterator] = function (this: unknown[]) {
      return counted(arrays.call(this));
    } as typeof arrays;
    Map.prototype[Symbol.iterator] = function (this: Map<unknown, unknown>) {
      return counted(maps.call(this));
    } as typeof maps;
    Array.prototype.slice = function (this: unknown[], start?: number, end?: number) {
      const out = slice.call(this, start, end);
      stepped += out.length;
      return out;
    };
    try {
      const clone = text.clone();
      SlotsCost.#type(clone, mint, count + 1, { kind: "insert", rank: count >> 1, text: "b" });
    } finally {
      Array.prototype[Symbol.iterator] = arrays;
      Map.prototype[Symbol.iterator] = maps;
      Array.prototype.slice = slice;
    }
    return stepped;
  }
}
