/**
 * What a rich text's batch reads on the deployment (architecture v2 §4.2, §11 "coordinator": per-batch
 * reads flat in the document): a rich text of `n` scalars holding a mark every tenth scalar (keys `b`
 * and `i` in turn) under one stretch of `u` over all of it is persisted and reopened with every page
 * unloaded, as a batch opens the head. One record is then placed that inserts inside a stretch,
 * marks a span and deletes across a stretch's end, in the middle of the text, and the pages it
 * loaded are counted. They must stay flat as `n` and the marks grow tenfold.
 */
import type { Change } from "../../src/sequence/op";
import { Writer } from "../../src/sequence/id";
import { FOLD } from "../../src/sequence/v2/integrate";
import { Mint } from "../../src/sequence/v2/mint";
import type { EditForm } from "../../src/sequence/v2/ops";
import { Text } from "../../src/sequence/v2/text";
import { Shadow } from "./lazy";

export class MarkCost {
  readonly #device = Text.rich(0);
  readonly #head = new Shadow(true);
  readonly #writer = Writer.replica("markcost");
  readonly #mint = new Mint(this.#writer, 0);
  #seq = 0;

  /** One record of `changes`, resolved on the device and placed at the head: the pages it loaded. */
  #record(changes: readonly Change[]): number {
    this.#seq += 1;
    const seq = this.#seq;
    const placing = { writer: this.#writer, base: seq - 1, pin: 0, own: true, names: false };
    const edits: EditForm[] = this.#device
      .clone()
      .resolve(changes, { ...placing, seq: FOLD }, this.#mint);
    const loads = this.#head.loads;
    this.#head.trees.clear();
    this.#head.run((text) => {
      const op = { next: 0 };
      for (const edit of edits) text.place(edit, { ...placing, seq, names: true }, op);
    });
    // The device learns its own record at its seq, as the head placed it.
    const op = { next: 0 };
    for (const edit of edits) this.#device.place(edit, { ...placing, seq, names: true }, op);
    return this.#head.loads - loads;
  }

  /** The pages one middle batch loads in a text of `n` scalars. */
  static batch(this: void, n: number): Record<string, number> {
    const cost = new MarkCost();
    cost.#record([{ kind: "insert", rank: 0, text: "a".repeat(n) }]);
    cost.#record([{ kind: "mark", from: 0, to: n, key: "u", value: true, covers: [] }]);
    for (let at = 0; at + 3 <= n; at += 10)
      cost.#record([
        {
          kind: "mark",
          from: at,
          to: at + 3,
          key: (at / 10) % 2 === 0 ? "b" : "i",
          value: true,
          covers: [],
        },
      ]);
    cost.#head.reopen(cost.#seq);
    const middle = Math.floor(n / 2 / 10) * 10;
    const loads = cost.#record([
      { kind: "insert", rank: middle + 1, text: "xy" },
      { kind: "mark", from: middle + 4, to: middle + 9, key: "i", value: true, covers: [] },
      { kind: "delete", rank: middle + 12, len: 4 },
    ]);
    return {
      scalars: n,
      marks: Math.floor(n / 10) + 1,
      loads,
      order: cost.#head.trees.get("order") ?? 0,
      view: cost.#head.trees.get("view") ?? 0,
      markView: cost.#head.trees.get("marks") ?? 0,
    };
  }

  static lines(this: void): string[] {
    return [1_000, 10_000, 100_000].map((n) => JSON.stringify(MarkCost.batch(n)));
  }
}
