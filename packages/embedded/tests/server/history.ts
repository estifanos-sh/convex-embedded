import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { Carrier, finalLineage } from "../testkit/merge/lineage";
import { Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 600_000 });

const at: Address = { table: "documents", rowId: "documents:history", field: "title" };
const SEED = "seed";

type Read = { value: unknown; cost: Cost };

/**
 * A text whose history grows while its state stays put: the seed in two groups, then `rounds` of a
 * character typed and taken away again, folded as the deployment folds it. Rounds that end on a
 * fold height leave no tail, so each history stands on the same state. Its history checkpoint's bytes
 * are then deleted, so a read, a replay's cut or an admission that folded would fail; each is
 * measured at the state the rounds leave.
 */
async function measured(rounds: number): Promise<{ read: Read; cut: Read; push: Cost }> {
  const host = new Host();
  const typist = new Typist(at);
  // The deployment holds the typist's groups under the field's lineage, which their roots bind,
  // and a carrier resolves each root against the groups carried before it.
  const lineage = await finalLineage(at.table, at.rowId, at.field);
  const carrier = new Carrier();
  const scoped = (payload: ArrayBuffer) => carrier.update(new Uint8Array(payload), lineage).buffer;
  for (const half of [SEED.slice(0, 2), SEED.slice(2)]) {
    const seeded = await typist.splice(typist.length, 0, half);
    expect((await host.push([seeded.effect])).result.outcome).toBe("applied");
    scoped(seeded.effect.payload);
    seeded.commit();
  }
  for (let round = 0; round < rounds; round += 1) {
    for (const [index, remove, insert] of [
      [SEED.length, 0, "x"],
      [SEED.length, 1, ""],
    ] as const) {
      const step = await typist.splice(index, remove, insert);
      expect((await host.push([step.effect])).result.outcome).toBe("applied");
      scoped(step.effect.payload);
      step.commit();
    }
    await host.folds();
  }
  await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const checkpoints = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
      .collect();
    expect(checkpoints.length).toBeGreaterThan(0);
    for (const { blobId } of checkpoints) {
      const chunks = await ctx.db
        .query("chunks")
        .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", blobId))
        .collect();
      for (const chunk of chunks) await ctx.db.delete("chunks", chunk._id);
    }
  });

  const read = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.materialize, {
      rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
    }),
  );
  const next = await typist.splice(SEED.length, 0, "!");
  const update = scoped(next.effect.payload);
  const cut = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.cut, { ...at, kind: "text", update, indexes: [0] }),
  );
  const push = await host.push([next.effect]);
  expect(push.result.outcome).toBe("applied");
  return {
    read: { value: read.result[0]?.values[at.field], cost: read.cost },
    cut: { value: cut.result.value, cost: cut.cost },
    push: push.cost,
  };
}

/**
 * No read, replay or admission folds a field's history: each answers from the arena's state and
 * the tail the newest fold left, with the history checkpoint's bytes gone, and costs the same
 * queries and no more documents at ten times the history behind one state.
 */
test("a read, a replay's cut and a push never read the field's history", async () => {
  const one = await measured(47);
  const ten = await measured(479);
  for (const measure of [one, ten]) {
    expect(measure.read.value).toBe(SEED);
    expect(measure.cut.value).toBe(SEED);
  }
  for (const [name, small, large] of [
    ["read", one.read.cost, ten.read.cost],
    ["cut", one.cut.cost, ten.cut.cost],
    ["push", one.push, ten.push],
  ] as const) {
    expect(large.queries, name).toBe(small.queries);
    expect(large.documentsRead, name).toBeLessThanOrEqual(small.documentsRead);
  }
});
