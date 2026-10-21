/**
 * The sequencer's walks at a text's head, held (the quadratics audit's C2 and C8): the drop and
 * purge walks a floor jump makes due, and the render a searched field writes, over the in-memory
 * deployment (`deployment.ts`).
 */
import { Order } from "../../src/sequence/v2/order";
import { View } from "../../src/sequence/v2/view";
import type { MutationCtx } from "../../src/component/server";
import { Simulation } from "./component";

export class HeadCost {
  static #steps = 0;

  /** Run `work` while counting the order searches it makes. */
  static async #counted<T>(work: () => Promise<T>): Promise<{ out: T; steps: number }> {
    const find = Order.prototype.find;
    HeadCost.#steps = 0;
    Order.prototype.find = function (this: Order, ...args: Parameters<Order["find"]>) {
      HeadCost.#steps += 1;
      return find.apply(this, args);
    };
    try {
      const out = await work();
      return { out, steps: HeadCost.#steps };
    } finally {
      Order.prototype.find = find;
    }
  }

  /**
   * A text of `4 * tombstones` distinct characters loses every fourth one, each deletion its own
   * record, so every tombstone is a run of its own, while a second device holds the floor at the
   * start. Once that device is away one batch moves the floor past every tombstone: it and the
   * batch after it, which purges them, are measured per due tombstone.
   */
  static async drops(tombstones: number): Promise<{ steps: number; read: number }> {
    const simulation = new Simulation(2, Number.POSITIVE_INFINITY);
    await simulation.start();
    await simulation.author(0, [
      [
        0,
        0,
        Array.from({ length: 4 * tombstones }, (_, at) => String.fromCodePoint(0x4e00 + at)).join(
          "",
        ),
      ],
    ]);
    for (let at = 4 * tombstones - 4; at >= 0; at -= 4) await simulation.author(0, [[at, 1, ""]]);
    await simulation.sequence(0);
    simulation.away.add(1);
    await simulation.pins();
    const read = simulation.batch.documentsRead;
    const { steps } = await HeadCost.#counted(async () => {
      for (let at = 0; at < 2; at++) {
        await simulation.author(0, [[at, 0, "x"]]);
        await simulation.sequence(0);
      }
    });
    return {
      steps: +(steps / tombstones).toFixed(2),
      read: +((simulation.batch.documentsRead - read) / tombstones).toFixed(2),
    };
  }

  /**
   * A searched text built by `records` single-character inserts at scattered places, each its own
   * batch, then one batch more: the times that batch renders the text from its start, a render
   * being cut by each page of the view it has not loaded.
   */
  static async render(records: number): Promise<number> {
    const simulation = new Simulation(1, 1);
    await simulation.start();
    for (let at = 0; at < records; at++)
      await simulation.author(0, [[(at * 7919) % (at + 1), 0, String.fromCodePoint(0x4e00 + at)]]);
    await simulation.deployment.run("search", async (ctx: MutationCtx) => {
      const head = await ctx.db.query("heads").first();
      if (head === null) throw new Error("no head");
      await ctx.db.patch(head._id, {
        search: { handle: "function://write", table: "notes", id: "n1", field: "body" },
      });
    });
    const view = View.prototype.all;
    let steps = 0;
    View.prototype.all = function (this: View) {
      steps += 1;
      return view.call(this);
    };
    try {
      await simulation.author(0, [[0, 0, "x"]]);
    } finally {
      View.prototype.all = view;
    }
    return steps;
  }
}
