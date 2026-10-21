/**
 * A rich text `2n` long with the stretch of key `k` over ranks `k..k + n`, so every stretch overlaps
 * every other (`crates/bench/src/scale/engine.rs`, `overlaps` and `reopened`): the work of the `n`
 * assignments, and of one scalar typed inside every stretch once the marks are read again from their
 * view, as an opened version's are. Each counts the elements stepped over (`Stepped`), the order's
 * descents and the steps of the marks' index of stretches, within `n log n`.
 */
import { Writer } from "../../src/sequence/id";
import type { Change } from "../../src/sequence/op";
import { Marks } from "../../src/sequence/v2/marks";
import { Mint } from "../../src/sequence/v2/mint";
import { Text } from "../../src/sequence/v2/text";
import { Stepped } from "./stepped";

export class OverlapCost {
  readonly #text = Text.rich(0);
  readonly #mint = new Mint(Writer.replica("overlaps"), 0);
  #seq = 0;

  #type(text: Text, change: Change): void {
    this.#seq += 1;
    const seq = this.#seq;
    text.resolve(
      [change],
      { writer: this.#mint.writer, base: seq - 1, pin: 0, seq, own: true, names: false },
      this.#mint,
    );
  }

  #marks(n: number): void {
    for (let key = 0; key < n; key++)
      this.#type(this.#text, {
        kind: "mark",
        from: key,
        to: key + n,
        key: `k${key}`,
        value: true,
        covers: [],
      });
  }

  static #work(text: Text, work: () => void): number {
    const reads = text.order.reads;
    const steps = text.rich?.steps ?? 0;
    const stepped = Stepped.count(work);
    return stepped + text.order.reads - reads + (text.rich?.steps ?? 0) - steps;
  }

  static #of(n: number): OverlapCost {
    const cost = new OverlapCost();
    cost.#type(cost.#text, { kind: "insert", rank: 0, text: "a".repeat(2 * n) });
    return cost;
  }

  /** The `n` overlapping stretches assigned one by one. */
  static assign(this: void, n: number): number {
    const cost = OverlapCost.#of(n);
    return OverlapCost.#work(cost.#text, () => cost.#marks(n));
  }

  /** One scalar typed at rank `n`, inside every stretch, its marks read again from their view. */
  static reopened(this: void, n: number): number {
    const cost = OverlapCost.#of(n);
    cost.#marks(n);
    const text = cost.#text.clone();
    const rich = text.rich;
    if (rich !== undefined) text.rich = Marks.open(rich.view);
    return OverlapCost.#work(text, () => cost.#type(text, { kind: "insert", rank: n, text: "b" }));
  }
}
