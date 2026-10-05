import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import {
  defineSchema,
  defineTable,
  paginationOptsValidator,
  type DataModelFromSchemaDefinition,
} from "convex/server";
import { v } from "convex/values";
import { expect, test } from "vitest";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { EmbeddedError, StoreEndedError } from "../../src/lib/error";
import { consumeRemoteTick } from "../../src/runtime/rev";
import { LocalRunner } from "../../src/runtime/runner";
import type { StoredDoc } from "../../src/storage/types";
import { emptyRemoteTick } from "../testkit/fake/remote";
import { defineFunctions } from "../testkit/functions";
import { settings } from "../testkit/merge/history";
import { RetainedResultStore } from "../testkit/result";
import { until } from "../testkit/runtime";
import { embedded } from "../testkit/schema";

/**
 * A store instance that ends (a store job panicked, or a durable sync failed) while a remote tick
 * re-runs the watches its results reach takes the store-ended path: every one of those watches
 * answers the end as its error, and nothing is left as an unhandled rejection, whichever store
 * call the tick meets the end on first.
 */
const schema = defineSchema({
  messages: defineTable({ channel: v.string(), rank: v.number() }),
});
const runtime = embedded(schema).runtime;
const { query } = defineFunctions<DataModelFromSchemaDefinition<typeof schema>>().replicated;
const served = {
  page: query({
    args: { channel: v.string(), paginationOpts: paginationOptsValidator },
    handler: async (ctx, { channel, paginationOpts }) =>
      await ctx.db
        .query("messages")
        .filter((q) => q.eq(q.field("channel"), channel))
        .paginate(paginationOpts),
  }),
};

/** A store whose every call answers `EMBEDDED_STORE_ENDED` once it has ended. */
class Ending extends RetainedResultStore {
  ended = false;
  /** The store call that meets the end first: the identity read, or a document read. */
  constructor(readonly first: "identity" | "read") {
    super(runtime, true);
    const page = this.doc.page.read.bind(this.doc.page);
    this.doc.page.read = async (spec) => {
      if (this.ended) throw new StoreEndedError();
      return await page(spec);
    };
  }

  readonly identity = {
    read: async (): Promise<{ identity: null; identityKey: string }> => {
      if (this.ended && this.first === "identity") throw new StoreEndedError();
      return { identity: null, identityKey: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY };
    },
    write: async (): Promise<void> => {
      if (this.ended) throw new StoreEndedError();
    },
  };
}

test("a store that ends while a remote tick reruns its watches leaves each watch its end, and no unhandled rejection", async () => {
  await hegel.testAsync(async (tc) => {
    const watches = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
    const first = tc.draw(gs.sampledFrom(["identity", "read"] as const));
    const store = new Ending(first);
    const row: StoredDoc = { _id: "messages|00", _creationTime: 1, channel: "c0", rank: 1 };
    store.docs.set(row._id, row);
    const runner = new LocalRunner({ served }, store, runtime, { remote: true });
    const unhandled: unknown[] = [];
    const listen = (reason: unknown) => void unhandled.push(reason);
    process.on("unhandledRejection", listen);
    try {
      const errors: unknown[][] = Array.from({ length: watches }, () => []);
      const answered: unknown[][] = Array.from({ length: watches }, () => []);
      for (let channel = 0; channel < watches; channel += 1)
        runner.watch(
          "served:page",
          { channel: `c${channel}`, paginationOpts: { cursor: null, numItems: 4 } },
          (value) => answered[channel]?.push(value),
          (error) => errors[channel]?.push(error),
        );
      await until(
        () =>
          answered.every((values) => values.length > 0) &&
          (store.scope?.subscriptions.length ?? 0) === watches,
      );
      store.ended = true;
      consumeRemoteTick(
        {
          ...emptyRemoteTick(),
          changedResults: store.scope?.subscriptions.map((entry) => entry.resultCacheKey) ?? [],
          pullAttempted: 1,
        },
        runner,
      );
      // A hang guard only: the watches answer once their reruns settle.
      for (let turn = 0; turn < 200 && errors.some((seen) => seen.length === 0); turn += 1)
        await new Promise((resolve) => setTimeout(resolve, 1));
      await new Promise((resolve) => setTimeout(resolve, 10));
      expect(unhandled, `first=${first}`).toEqual([]);
      for (const seen of errors) {
        expect(seen.length, `first=${first}`).toBeGreaterThan(0);
        const [error] = seen;
        expect(error instanceof EmbeddedError ? error.code : error).toBe("EMBEDDED_STORE_ENDED");
      }
      runner.close();
    } finally {
      process.off("unhandledRejection", listen);
    }
  }, settings(20));
}, 300_000);
