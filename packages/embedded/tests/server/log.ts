import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { IMAGE_FLOOR_BYTES } from "../../src/component/bounds";
import { Effects } from "../../src/component/merge/effect";
import { Host, type Address } from "../testkit/hosted";
import { Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 600_000 });

const SEED = "seed";

/** What the deployment stores of one field: its log, and its per-group fact rows. */
async function stored(host: Host, at: Address) {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const effects = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", fieldId))
      .collect();
    const groups = await ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_groupid", (q) => q.eq("fieldId", fieldId))
      .collect();
    const contexts = await ctx.db
      .query("contexts")
      .withIndex("by_fieldid_and_root", (q) => q.eq("fieldId", fieldId))
      .collect();
    const nodes = await ctx.db
      .query("clockNodes")
      .withIndex("by_fieldid_and_key", (q) => q.eq("fieldId", fieldId))
      .collect();
    const facts = [...groups, ...contexts, ...nodes].reduce(
      (total, row) =>
        total +
        JSON.stringify(row, (_, held: unknown) =>
          held instanceof ArrayBuffer
            ? "x".repeat(held.byteLength)
            : typeof held === "bigint"
              ? `${held}`
              : held,
        ).length,
      0,
    );
    return {
      effects: effects.length,
      bytes: effects.reduce((total, effect) => total + effect.bytes.byteLength, 0),
      groups: groups.length,
      factBytes: facts,
    };
  });
}

/** A text whose state stays put while `rounds` of a character typed and taken away again grow its history. */
async function grown(rounds: number) {
  const host = new Host();
  const at: Address = { table: "documents", rowId: "documents:log", field: "title" };
  const typist = new Typist(at);
  const pushes = [];
  const seeded = await typist.splice(0, 0, SEED);
  expect((await host.push([seeded.effect])).result.outcome).toBe("applied");
  pushes.push(seeded.effect);
  seeded.commit();
  for (let round = 0; round < rounds; round += 1) {
    for (const [index, remove, insert] of [
      [SEED.length, 0, "x"],
      [SEED.length, 1, ""],
    ] as const) {
      const step = await typist.splice(index, remove, insert);
      expect((await host.push([step.effect])).result.outcome).toBe("applied");
      pushes.push(step.effect);
      step.commit();
    }
    await host.scheduled();
  }
  return { host, at, typist, pushes };
}

const read = async (host: Host, at: Address) =>
  (
    await host.convex.query(api.protocol.materialize, {
      rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
    })
  )[0]?.values[at.field];

/** A count whose state stays put while `rounds` of one added and taken away again grow its history. */
async function counted(rounds: number) {
  const host = new Host();
  const at: Address = { table: "documents", rowId: "documents:count", field: "views" };
  for (let round = 0; round < rounds; round += 1) {
    for (const delta of [1n, -1n]) await host.edit(at, "count", (editor) => editor.add({ delta }));
    if (round % 16 === 15) await host.scheduled();
  }
  await host.scheduled();
  return { host, at };
}

/**
 * A field's log below its newest state image's cut is collected: what the deployment stores of a
 * field whose state stays put is bounded by the image floor, flat beside ten times the history
 * behind it. The per-group fact rows admission reads for a stale author stay, and cost the same
 * per group at either size (about 710 bytes a group over its group, context and clock-node rows).
 */
test("the stored log stays within the image floor beside 1x and 10x the history, and per-group facts cost alike", async () => {
  const one = await counted(400);
  const ten = await counted(4_000);
  const small = await stored(one.host, one.at);
  const large = await stored(ten.host, ten.at);
  const perGroup = (measured: typeof small) => measured.factBytes / measured.groups;
  console.info(
    JSON.stringify({ small, large, factBytesPerGroup: [perGroup(small), perGroup(large)] }),
  );
  for (const measured of [small, large]) {
    expect(measured.bytes).toBeLessThanOrEqual(2 * IMAGE_FLOOR_BYTES);
  }
  expect(large.effects).toBeLessThanOrEqual(small.effects + 2 * 64);
  expect(large.groups).toBe(10 * small.groups);
  expect(perGroup(large)).toBeLessThanOrEqual(1.25 * perGroup(small));
  const value = await ten.host.convex.query(api.protocol.materialize, {
    rows: [{ table: ten.at.table, rowId: ten.at.rowId, fields: [ten.at.field] }],
  });
  expect(value[0]?.values[ten.at.field]).toBe(0);
});

/**
 * A replica that reads the log from below what collection took is told `stale`, offered the
 * image it installs instead; from the floor on, the log reads whole.
 */
test("a causal read from below the collected log is stale", async () => {
  const { host, at } = await grown(400);
  const causal = (cursor: string | null) =>
    host.convex.query(api.protocol.causalRead, { ...at, cursor });
  const stale = await causal(null);
  expect(stale).toMatchObject({ kind: "stale", checkpoint: { id: expect.any(String) } });
  const floor = await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    return (
      await ctx.db
        .query("floors")
        .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
        .unique()
    )?.through;
  });
  if (floor === undefined) throw new Error("nothing was collected");
  expect(await causal(Effects.encode(floor - 1n))).toEqual(stale);
  const from = await causal(Effects.encode(floor));
  expect("kind" in from).toBe(false);
});

/**
 * An effect pushed again after collection took its row places nothing: its groups are held with
 * the same bytes, so the field reads as it did, and no group is placed twice.
 */
test("an effect pushed again after its row was collected places nothing", async () => {
  const { host, at, pushes } = await grown(400);
  const before = await stored(host, at);
  const [first] = pushes;
  if (first === undefined) throw new Error("no push");
  expect((await host.push([first])).result.outcome).toBe("applied");
  expect((await stored(host, at)).groups).toBe(before.groups);
  expect(await read(host, at)).toBe(SEED);
});

/**
 * An actor stays bound to the field its effects first landed in after collection took every one
 * of them: authoring into another field is refused `foreignField`.
 */
test("an actor stays bound to its field after its effects were collected", async () => {
  const host = new Host();
  const at: Address = { table: "documents", rowId: "documents:log", field: "title" };
  const early = new Typist(at, "11223344556677889900aabbccddeeff");
  const once = await early.splice(0, 0, "e");
  expect((await host.push([once.effect])).result.outcome).toBe("applied");
  once.commit();
  const typist = new Typist(at);
  for (let round = 0; round < 400; round += 1) {
    const step = await typist.splice(typist.length, 0, "x");
    expect((await host.push([step.effect])).result.outcome).toBe("applied");
    step.commit();
    if (round % 16 === 15) await host.scheduled();
  }
  await host.scheduled();
  const held = await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const effects = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", fieldId))
      .collect();
    return effects.filter((effect) => effect.actorId === early.actorId).length;
  });
  expect(held).toBe(0);
  const elsewhere = new Typist(
    { table: "documents", rowId: "documents:elsewhere", field: "title" },
    early.actorId,
  );
  const step = await elsewhere.splice(0, 0, "x");
  await expect(host.push([step.effect])).rejects.toMatchObject({
    data: { code: "EMBEDDED_INADMISSIBLE", refusal: "foreignField" },
  });
});
