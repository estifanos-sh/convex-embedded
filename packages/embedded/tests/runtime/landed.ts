import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable, paginationOptsValidator } from "convex/server";
import type { DataModelFromSchemaDefinition, PaginationResult } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { consumeRemoteTick } from "../../src/runtime/rev";
import { LocalRunner } from "../../src/runtime/runner";
import type { Span } from "../../src/runtime/trace";
import type { ChangedRow, StoredDoc } from "../../src/storage/types";
import { emptyRemoteTick } from "../testkit/fake/remote";
import { defineFunctions } from "../testkit/functions";
import { localIdForIndex } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { RetainedResultStore } from "../testkit/result";
import { settled } from "../testkit/runtime";
import { Scaling } from "../testkit/scaling";
import { embedded } from "../testkit/schema";

/**
 * A pull names each row it changed, and only the watches whose read sets reach that row's old or
 * new key run again: a range over an index, a page up to its pinned end, and a point read.
 */

const schema = defineSchema({
  messages: defineTable({ rank: v.number(), body: v.string() }).index("by_rank", ["rank"]),
});
type Data = DataModelFromSchemaDefinition<typeof schema>;
const runtime = embedded(schema).runtime;
const { query } = defineFunctions<Data>().replicated;

interface Row {
  _id: string;
  _creationTime: number;
  rank: number;
  body: string;
}

const landed = {
  range: query({
    args: { low: v.number(), high: v.number() },
    handler: async (ctx, { low, high }) =>
      await ctx.db
        .query("messages")
        .withIndex("by_rank", (q) => q.gte("rank", low).lte("rank", high))
        .collect(),
  }),
  page: query({
    args: { paginationOpts: paginationOptsValidator },
    handler: async (ctx, { paginationOpts }) =>
      await ctx.db.query("messages").withIndex("by_rank").paginate(paginationOpts),
  }),
  one: query({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => await ctx.db.get(id),
  }),
};

class Device {
  readonly store = new RetainedResultStore(runtime, false);
  readonly runner = new LocalRunner({ landed }, this.store, runtime, {});
  private time = 0;

  write(index: number, rank: number, body: string): ChangedRow {
    const id = localIdForIndex("messages", index);
    const held = this.store.docs.get(id);
    const doc: StoredDoc = {
      _id: id,
      _creationTime: held?._creationTime ?? ++this.time,
      rank,
      body,
    };
    this.store.docs.set(id, doc);
    return { table: "messages", id, fields: [] };
  }

  remove(index: number): ChangedRow {
    const id = localIdForIndex("messages", index);
    this.store.docs.delete(id);
    return { table: "messages", id, fields: [] };
  }

  async pull(rows: ChangedRow[]): Promise<void> {
    await settled(this.runner.trace, () =>
      consumeRemoteTick({ ...emptyRemoteTick(), changedRows: rows }, this.runner),
    );
  }

  /** The rows in index order: rank, then creation time, then id. */
  ordered(): Row[] {
    return [...this.store.docs.values()]
      .map((doc) => ({
        _id: doc._id,
        _creationTime: Number(doc._creationTime),
        rank: Number(doc["rank"]),
        body: String(doc["body"]),
      }))
      .sort(
        (left, right) =>
          left.rank - right.rank ||
          left._creationTime - right._creationTime ||
          (left._id < right._id ? -1 : 1),
      );
  }
}

/**
 * Law: under drawn pulls that insert, delete, move and rewrite rows, each naming only the rows it
 * changed, every watch answers what a fresh read would: a range the rows whose rank it holds, a
 * page the rows up to the end its first answer pinned, a point read its row.
 */
test("a pull that names its rows re-runs every watch whose reads reach them", async () => {
  await hegel.testAsync(async (tc) => {
    const device = new Device();
    const slots = 8;
    for (let index = 0; index < slots; index += 1)
      if (tc.draw(gs.booleans()))
        device.write(index, tc.draw(gs.integers({ minValue: 0, maxValue: 9 })), "seed");
    const low = tc.draw(gs.integers({ minValue: 0, maxValue: 9 }));
    const high = tc.draw(gs.integers({ minValue: low, maxValue: 9 }));
    const ranged: Row[][] = [];
    const paged: Array<PaginationResult<Row>> = [];
    const pointed: Array<Row | null> = [];
    const point = tc.draw(gs.integers({ minValue: 0, maxValue: slots - 1 }));
    const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    await settled(device.runner.trace, () => {
      device.runner.watch("landed:range", { low, high }, (value) => ranged.push(value as Row[]));
      device.runner.watch("landed:page", { paginationOpts: { cursor: null, numItems } }, (value) =>
        paged.push(value as PaginationResult<Row>),
      );
      device.runner.watch("landed:one", { id: localIdForIndex("messages", point) }, (value) =>
        pointed.push(value as Row | null),
      );
    });
    const first = paged.at(-1);
    const last = first?.page.at(-1);
    // The page's end is its last row's key when it answered short of done, else the range's end.
    const pin =
      first === undefined || first.isDone || last === undefined
        ? undefined
        : ([last.rank, last._creationTime, last._id] as const);
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    for (let step = 0; step < steps; step += 1) {
      const index = tc.draw(gs.integers({ minValue: 0, maxValue: slots - 1 }));
      const row =
        tc.draw(gs.booleans()) && device.store.docs.has(localIdForIndex("messages", index))
          ? device.remove(index)
          : device.write(index, tc.draw(gs.integers({ minValue: 0, maxValue: 9 })), `step ${step}`);
      await device.pull([row]);
      const rows = device.ordered();
      expect(ranged.at(-1)).toEqual(rows.filter((each) => each.rank >= low && each.rank <= high));
      const within = (each: Row) =>
        pin === undefined ||
        each.rank < pin[0] ||
        (each.rank === pin[0] &&
          (each._creationTime < pin[1] || (each._creationTime === pin[1] && each._id <= pin[2])));
      expect(paged.at(-1)?.page).toEqual(rows.filter(within));
      expect(pointed.at(-1) ?? null).toEqual(
        rows.find((each) => each._id === localIdForIndex("messages", point)) ?? null,
      );
    }
  }, settings(60));
}, 120_000);

/**
 * A pull that changes one row re-runs the watches that read it, whatever other watches of its
 * table are open.
 */
test("a pull re-runs the watches that read its rows, not every watch of the table, as it scales", async () => {
  await new Scaling([Scaling.constant("watches", 2, 6)]).run(3, async (shape) => {
    const watches = shape["watches"] ?? 0;
    const device = new Device();
    for (let index = 0; index < watches; index += 1) device.write(index, index, "seed");
    await settled(device.runner.trace, () => {
      for (let index = 0; index < watches; index += 1)
        device.runner.watch(
          "landed:one",
          { id: localIdForIndex("messages", index) },
          () => undefined,
        );
    });
    let reruns = 0;
    const stop = device.runner.trace.subscribe((span: Span) => {
      if (span.name === "watch.rerun" && span.end === undefined) reruns += 1;
    });
    await device.pull([device.write(0, 0, "edited")]);
    stop();
    return { reruns };
  });
}, 120_000);
