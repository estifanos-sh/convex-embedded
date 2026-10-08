import { defineSchema, defineTable } from "convex/server";
import type { DataModelFromSchemaDefinition } from "convex/server";
import { ConvexError, v } from "convex/values";
import { expect, test } from "vitest";

import { Change } from "../../src/runtime/change";
import { Core } from "../../src/runtime/core";
import { Queries } from "../../src/runtime/execute";
import { Watch } from "../../src/runtime/watch";
import { defineFunctions } from "../testkit/functions";
import { localIdForKey } from "../testkit/id";
import { RetainedResultStore } from "../testkit/result";
import { until } from "../testkit/runtime";
import { embedded } from "../testkit/schema";

const appSchema = defineSchema({
  notes: defineTable({ body: v.string() }),
});
type DataModel = DataModelFromSchemaDefinition<typeof appSchema>;
const runtimeSchema = embedded(appSchema).runtime;
const { query } = defineFunctions<DataModel>().replicated;

const calls = { flaky: 0, reading: 0 };
let down = true;

const functions = {
  broken: query({
    args: {},
    handler: () => {
      throw new ConvexError("down");
    },
  }),
  flaky: query({
    args: {},
    handler: () => {
      calls.flaky += 1;
      if (down) throw new ConvexError("down");
      return "up";
    },
  }),
  reading: query({
    args: {},
    handler: async (ctx) => {
      calls.reading += 1;
      await ctx.db.query("notes").collect();
      throw new ConvexError("down");
    },
  }),
};

async function quiet(): Promise<void> {
  for (let turn = 0; turn < 8; turn += 1) await new Promise((resolve) => setTimeout(resolve, 0));
}

/**
 * A watch whose run failed before it read anything has nothing a write could change: it runs
 * again on what can heal it (connecting, or a new identity's scope), never on a commit to any
 * table.
 */
test("a watch that failed reading nothing reruns on connecting or a new scope, never on a write", async () => {
  const store = new RetainedResultStore(runtimeSchema, true);
  const core = new Core({ healing: functions }, store, runtimeSchema, { remote: true });
  const watch = new Watch(core, new Queries(core));
  let runs = 0;
  core.trace.subscribe((span) => {
    if (span.name === "watch.rerun" && span.end !== undefined) runs += 1;
  });
  let errors = 0;
  const stop = watch.open(
    "healing:broken",
    {},
    () => undefined,
    () => {
      errors += 1;
    },
  );
  await until(() => errors >= 1);
  await quiet();
  runs = 0;
  const id = localIdForKey("notes", "n1");
  store.docs.set(id, { _id: id, _creationTime: 1, body: "x" });
  watch.invalidate(
    Change.batch({
      docWrites: [{ table: "notes", id, data: { body: "x" }, cols: [], creationTime: 1 }],
      deletes: [],
    }),
  );
  watch.invalidate(Change.wholesale(["notes"]), "remote");
  await quiet();
  expect(runs).toBe(0);
  watch.connect(true);
  await until(() => runs >= 1);
  await quiet();
  expect(runs).toBe(1);
  await watch.publish(true);
  await until(() => runs >= 2);
  await quiet();
  expect(runs).toBe(2);
  stop();
  await quiet();
  expect(watch.idle).toBe(true);
});

/**
 * Only a run that failed reading nothing waits on what can heal it: once a run of it answers it
 * leaves that set, and a run that failed after reading a table reruns on that table's writes
 * alone, so a new identity's scope runs neither again.
 */
test("a healed watch, and one that failed after reading a table, do not rerun on a new scope", async () => {
  const store = new RetainedResultStore(runtimeSchema, true);
  const core = new Core({ healing: functions }, store, runtimeSchema, { remote: true });
  const watch = new Watch(core, new Queries(core));
  down = true;
  let errors = 0;
  const stops = [
    watch.open(
      "healing:flaky",
      {},
      () => undefined,
      () => {
        errors += 1;
      },
    ),
    watch.open(
      "healing:reading",
      {},
      () => undefined,
      () => {
        errors += 1;
      },
    ),
  ];
  await until(() => errors >= 2);
  await quiet();
  down = false;
  calls.flaky = 0;
  watch.connect(true);
  await until(() => calls.flaky >= 1);
  await watch.publish(true);
  await quiet();
  calls.flaky = 0;
  calls.reading = 0;
  await watch.publish(true);
  await quiet();
  expect(calls).toEqual({ flaky: 0, reading: 0 });
  for (const stop of stops) stop();
  await quiet();
  expect(watch.idle).toBe(true);
});
