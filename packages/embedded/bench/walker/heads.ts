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
  static #tests = 0;

  /** Run `work` while counting the order searches it makes. */
  static async #counted<T>(
    work: () => Promise<T>,
  ): Promise<{ out: T; steps: number; tests: number }> {
    const find = Order.prototype.find;
    HeadCost.#steps = 0;
    HeadCost.#tests = 0;
    Order.prototype.find = function (this: Order, from, to, test, hit, starts) {
      HeadCost.#steps += 1;
      return find.call(
        this,
        from,
        to,
        (summary) => {
          HeadCost.#tests += 1;
          return test(summary);
        },
        (run) => {
          HeadCost.#tests += 1;
          return hit(run);
        },
        starts,
      );
    };
    try {
      const out = await work();
      return { out, steps: HeadCost.#steps, tests: HeadCost.#tests };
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
    const simulation = await HeadCost.#deleted(tombstones);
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
   * The same text, drained whole: batch after batch, each the floor's next jump, until the head
   * holds no tombstone and its floor stands at its seq. A jump is capped by what a batch's meter
   * reads, a few hundred tombstones, so a drain of ten times the tombstones walks ten times, and
   * each walk is metered per tombstone by the order's summary and run tests it makes.
   */
  static async drain(
    tombstones: number,
  ): Promise<{ steps: number; tests: number; read: number; ranges: number; batches: number }> {
    const simulation = await HeadCost.#deleted(tombstones);
    const read = simulation.batch.documentsRead;
    const ranges = simulation.batch.databaseQueries;
    let batches = 0;
    const { steps, tests } = await HeadCost.#counted(async () => {
      for (;;) {
        await simulation.author(0, [[0, 0, "x"]]);
        await simulation.sequence(0);
        batches += 1;
        if (await simulation.drained()) break;
      }
    });
    return {
      steps: +(steps / tombstones).toFixed(2),
      tests: +(tests / tombstones).toFixed(2),
      read: +((simulation.batch.documentsRead - read) / tombstones).toFixed(2),
      ranges: +((simulation.batch.databaseQueries - ranges) / tombstones).toFixed(2),
      batches,
    };
  }

  /**
   * A text drained after `swept` tombstones were dropped and purged, then `fresh` adjacent
   * characters deleted, each its own record, at the text's middle: the documents the batches read
   * until it is drained again. Only the fresh tombstones are due, so the swept history, which the
   * order's summaries skip, must not show.
   */
  static async resume(swept: number, fresh: number): Promise<number> {
    const simulation = await HeadCost.#deleted(swept);
    do {
      await simulation.author(0, [[0, 0, "x"]]);
      await simulation.sequence(0);
    } while (!(await simulation.drained()));
    const middle = Math.floor((3 * swept) / 2);
    const read = simulation.batch.documentsRead;
    for (let at = fresh - 1; at >= 0; at--) await simulation.author(0, [[middle + at, 1, ""]]);
    do {
      await simulation.author(0, [[0, 0, "x"]]);
      await simulation.sequence(0);
    } while (!(await simulation.drained()));
    return simulation.batch.documentsRead - read;
  }

  /**
   * A writer away returns after `tombstones` runs were dropped and inserts after each: its
   * overrides hold the purges after it leaves again, read only through `Standing`.
   */
  static async standing(tombstones: number): Promise<{
    ranges: number;
    read: number;
    batches: number;
    audited: Simulation["audited"];
  }> {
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
    await simulation.sequence(0);
    simulation.learn(1);
    simulation.away.add(1);
    await simulation.pins();
    for (let at = 4 * tombstones - 4; at >= 0; at -= 4) await simulation.author(0, [[at, 1, ""]]);
    await simulation.sequence(0);
    await simulation.author(0, [[0, 0, "x"]]);
    await simulation.sequence(0);
    simulation.away.delete(1);
    for (let at = 4 * tombstones - 4; at >= 0; at -= 4)
      await simulation.author(1, [[at + 1, 0, "y"]]);
    await simulation.sequence(1);
    simulation.away.add(1);
    await simulation.pins();
    const read = simulation.batch.documentsRead;
    const ranges = simulation.batch.databaseQueries;
    let batches = 0;
    do {
      await simulation.author(0, [[0, 0, "x"]]);
      await simulation.sequence(0);
      batches += 1;
    } while (!(await simulation.drained()));
    return {
      ranges: +((simulation.batch.databaseQueries - ranges) / tombstones).toFixed(2),
      read: +((simulation.batch.documentsRead - read) / tombstones).toFixed(2),
      batches,
      audited: simulation.audited,
    };
  }

  /**
   * A writer one version behind inserts after each character another deletes, `records` times,
   * while a third device holds the floor: the `tracks` rows the batches read, per placed record.
   */
  static async tracks(records: number): Promise<{ read: number; rows: number }> {
    const simulation = new Simulation(3, Number.POSITIVE_INFINITY);
    await simulation.start();
    await simulation.author(0, [
      [
        0,
        0,
        Array.from({ length: 4 * records }, (_, at) => String.fromCodePoint(0x4e00 + at)).join(""),
      ],
    ]);
    await simulation.sequence(0);
    simulation.learn(1);
    const read = simulation.batch.tables.get("tracks")?.docs ?? 0;
    for (let at = 4 * records - 4; at >= 0; at -= 4) {
      await simulation.author(0, [[at, 1, ""]]);
      await simulation.sequence(0);
      await simulation.author(1, [[at + 1, 0, "y"]]);
      await simulation.sequence(1);
    }
    return {
      read: +(((simulation.batch.tables.get("tracks")?.docs ?? 0) - read) / records).toFixed(2),
      rows: simulation.deployment.tables.table("tracks").docs.size,
    };
  }

  /** `drops`' text, its second device away with its pin released. */
  static async #deleted(tombstones: number): Promise<Simulation> {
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
    return simulation;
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
        search: {
          table: "notes",
          id: "n1",
          field: "body",
        },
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
