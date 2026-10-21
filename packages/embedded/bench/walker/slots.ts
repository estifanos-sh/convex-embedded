/**
 * The quadratics audit's twentieth item, held: a text of `count` scalars typed apart is cloned and
 * one scalar typed into the clone, and the elements the clone and the write step over are counted.
 * A run tree and an order keep their tables in chunks a clone shares (`Slots`, `Starts`,
 * `Shelves`), so the write copies the chunks it changes and the path to them (`Dir`), never the
 * tables. Every copy the engine makes is counted (`Stepped`) for the clone and the write alone; it
 * counts the pages a descent steps through too, which are bounded by the page budget.
 */
import { Writer } from "../../src/sequence/id";
import type { Change } from "../../src/sequence/op";
import { Mint } from "../../src/sequence/v2/mint";
import { Text } from "../../src/sequence/v2/text";
import { Stepped } from "./stepped";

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
    return Stepped.count(() => {
      const clone = text.clone();
      SlotsCost.#type(clone, mint, count + 1, { kind: "insert", rank: count >> 1, text: "b" });
    });
  }
}
