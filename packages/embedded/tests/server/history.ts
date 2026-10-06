import { expect, test, vi } from "vitest";

import { LEAF_BYTES } from "../../src/component/merge/tree";
import { api } from "../../src/component/_generated/api";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { Carrier, finalLineage } from "../testkit/merge/lineage";
import { Scaling } from "../testkit/scaling";
import { Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 600_000 });

const at: Address = { table: "documents", rowId: "documents:history", field: "title" };
const SEED = "seed";

type Read = { value: unknown; cost: Cost };

/**
 * A text whose history grows while its state stays put: the seed in two groups, then `rounds` of a
 * character typed and taken away again, folded as the deployment folds it. Rounds that end on a
 * fold height leave no tail, so each history stands on the same state, and its checkpoint holds no
 * history: a read, a replay's cut and an admission each answer from the arena; each is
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
    await host.scheduled();
  }
  await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const checkpoints = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
      .collect();
    expect(checkpoints.length).toBeGreaterThan(0);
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
 * No read, replay or push folds a field's history: a read and a replay's cut answer from the
 * arena's state, and a push, which applies its own group, reads and writes (the page versions it
 * adds and the ones it closes), each within the log factor of the arena's depth however much
 * history lies behind one state.
 */
test("a read, a replay's cut and a push never read the field's history, as it scales", async () => {
  // A push's path down each tree may be a level deeper past the log factor: a leaf more to read,
  // and a leaf more to write.
  await new Scaling([Scaling.flat("cadences", 2, 4)], {
    slack: { "push bytesRead": LEAF_BYTES, "push bytesWritten": LEAF_BYTES },
  }).run(2, async (shape) => {
    const measure = await measured(24 * (shape["cadences"] ?? 0) - 1);
    expect(measure.read.value).toBe(SEED);
    expect(measure.cut.value).toBe(SEED);
    const counted = ({ queries, documentsRead }: Cost) => ({ queries, documentsRead });
    return {
      ...Scaling.named("read", counted(measure.read.cost)),
      ...Scaling.named("cut", counted(measure.cut.cost)),
      ...Scaling.named("push", measure.push),
    };
  });
});
