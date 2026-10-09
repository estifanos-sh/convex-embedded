import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable, paginationOptsValidator } from "convex/server";
import type { DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { LocalRunner } from "../../src/runtime/runner";
import { defineFunctions } from "../testkit/functions";
import { localIdForIndex } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { RetainedResultStore } from "../testkit/result";
import { embedded } from "../testkit/schema";

const schema = defineSchema({
  members: defineTable({ user: v.string() }),
});
type Data = DataModelFromSchemaDefinition<typeof schema>;
const runtime = embedded(schema).runtime;
const { query } = defineFunctions<Data>().replicated;

const split = {
  enrolled: query({
    args: { paginationOpts: paginationOptsValidator, user: v.string() },
    handler: async (ctx, { paginationOpts, user }) =>
      await ctx.db
        .query("members")
        .filter((q) => q.eq(q.field("user"), user))
        .paginate(paginationOpts),
  }),
};

/**
 * A device's page reads as Convex's `queryPage` does: `maximumRowsRead` counts the rows the index
 * yields before the filter, so a filtered page that finds nothing within them ends there, not
 * done, `SplitRequired`, past the last row it read (convex-backend `index_range.rs`).
 */
test("a filtered page stops at maximumRowsRead, split required", async () => {
  await hegel.testAsync(async (tc) => {
    const misses = tc.draw(gs.integers({ minValue: 2, maxValue: 12 }));
    const maximumRowsRead = tc.draw(gs.integers({ minValue: 1, maxValue: misses - 1 }));
    const store = new RetainedResultStore(runtime, false);
    for (let row = 0; row <= misses; row += 1) {
      const id = localIdForIndex("members", row);
      store.docs.set(id, { _id: id, _creationTime: row + 1, user: row === misses ? "z" : "x" });
    }
    const runner = new LocalRunner({ split }, store, runtime, {});
    const page = await runner.query("split:enrolled", {
      paginationOpts: { numItems: 1, cursor: null, maximumRowsRead },
      user: "z",
    });
    expect(page).toMatchObject({ page: [], isDone: false, pageStatus: "SplitRequired" });
  }, settings(20));
});

/**
 * Convex checks the byte limit before it finds a range exhausted, so a page whose last row
 * reaches `maximumBytesRead` as the range runs out is cut, not done (`index_range.rs`).
 */
test("a page whose range runs out at maximumBytesRead is split required, not done", async () => {
  await hegel.testAsync(async (tc) => {
    const rows = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    const store = new RetainedResultStore(runtime, false);
    for (let row = 0; row < rows; row += 1) {
      const id = localIdForIndex("members", row);
      store.docs.set(id, { _id: id, _creationTime: row + 1, user: "z" });
    }
    const runner = new LocalRunner({ split }, store, runtime, {});
    const page = await runner.query("split:enrolled", {
      paginationOpts: { numItems: rows + 1, cursor: null, maximumBytesRead: 1 },
      user: "z",
    });
    expect(page).toMatchObject({ isDone: false, pageStatus: "SplitRequired" });
  }, settings(10));
});

/** Convex reads the limits as positive integers and refuses any other (`async_syscall.rs`). */
test("a page with a limit that is no positive integer is refused", async () => {
  await hegel.testAsync(async (tc) => {
    const limit = tc.draw(gs.sampledFrom([0, -1, 1.5]));
    const named = tc.draw(gs.sampledFrom(["maximumRowsRead", "maximumBytesRead"]));
    const runner = new LocalRunner({ split }, new RetainedResultStore(runtime, false), runtime, {});
    await expect(
      runner.query("split:enrolled", {
        paginationOpts: { numItems: 1, cursor: null, [named]: limit },
        user: "z",
      }),
    ).rejects.toMatchObject({ code: "EMBEDDED_INVALID_ARGUMENT" });
  }, settings(10));
});
