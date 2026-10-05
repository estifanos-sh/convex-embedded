import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { getDocumentSize } from "convex/values";
import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Effects } from "../../src/component/merge/effect";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";
import { Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 1_800_000 });

const at: Address = { table: "documents", rowId: "documents:pulled", field: "body" };
const runtime = {
  schemaHash: "schema",
  moduleGraphHash: "modules",
  contractId: CURRENT_WIRE_CONTRACT_ID,
};

/** A drawn typing pattern: the splice each group makes and how many groups each push carries. */
type Shape = { runs: string[]; batch: number };

async function typed(host: Host, typist: Typist, shape: Shape, groups: number) {
  for (let done = 0; done < groups;) {
    const effects: MergeEffect[] = [];
    for (let index = 0; index < shape.batch && done < groups; index += 1, done += 1) {
      const run = shape.runs[done % shape.runs.length] ?? "a";
      const step = await typist.splice(typist.length, 0, run);
      effects.push(step.effect);
      step.commit();
    }
    const pushed = await host.push(effects);
    expect(pushed.result.outcome).toBe("applied");
    await host.folds();
  }
}

type Read = { cost: Cost; returned: number; effects: number; facts: number };

/**
 * What one learned fact a read ships costs beyond its group rows: its context row and that trie's
 * one node, since one writer's clock is a single leaf. Where the state image's cut falls against a
 * read's window moves with byte counts, so whether a read ships one is incidental to its scale.
 */
const FACT_READS = 2;

const learned = (effect: object): ArrayBuffer | undefined =>
  "learned" in effect && effect.learned instanceof ArrayBuffer ? effect.learned : undefined;

const facts = (effects: readonly object[]) =>
  effects.filter((effect) => learned(effect) !== undefined).length;

/** Every read a replica makes to catch up on the field, each with what it returned. */
async function reads(shape: Shape, groups: number, recent: number) {
  const host = new Host();
  const typist = new Typist(at);
  await typed(host, typist, shape, groups);
  const pull = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.pull, {
      runtime,
      rows: [
        {
          table: at.table,
          rowId: at.rowId,
          fields: {},
          mergeFields: [at.field],
          mergeKinds: ["text"],
        },
      ],
    }),
  );
  const [manifest] = pull.result.merge;
  if (manifest?.checkpoint === undefined) throw new Error("the pulled field names no checkpoint");
  const named = manifest.checkpoint.id;
  // A checkpoint is named by its state image's blob.
  const checkpointId = await host.convex.run(async (ctx) => ctx.db.normalizeId("blobs", named));
  if (checkpointId === null) throw new Error("the pulled checkpoint is no checkpoint id");
  const chunks = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.checkpointRead, { ...at, checkpointId, cursor: null }),
  );
  if ("kind" in chunks.result) throw new Error("the checkpoint read is stale");
  const past = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.checkpointRead, {
      ...at,
      checkpointId,
      cursor: chunks.result.continueCursor ?? null,
    }),
  );
  if ("kind" in past.result) throw new Error("the read past the checkpoint is stale");
  // A replica that held all but the field's last `recent` pushes asks for the rest, or for as many
  // as the collected log still holds past its floor; the effects of one push share its commit's
  // cursor.
  const behind = await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const rows = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", fieldId))
      .order("desc")
      .take((recent + 1) * shape.batch);
    const cursors = [...new Set(rows.map((row) => Effects.encode(Effects.cursor(row))))];
    const cursor = cursors[Math.min(recent, cursors.length - 1)];
    if (cursor !== undefined && cursors.length > 1) return cursor;
    const floor = await ctx.db
      .query("floors")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
      .unique();
    if (floor === null) throw new Error("fewer pushes than the read is behind");
    return Effects.encode(floor.through);
  });
  const causal = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.causalRead, { ...at, cursor: behind }),
  );
  if ("kind" in causal.result) throw new Error("the causal read is stale");
  expect(causal.result.effects.length).toBeGreaterThan(0);
  // What a page of effects returns is each one's row as stored, and the facts it ships beside.
  const rows = async (effects: readonly { effectId: string }[]) =>
    await host.convex.run(async (ctx) => {
      const fieldId = await host.fieldIdIn(ctx, at);
      let total = 0;
      for (const effect of effects) {
        const row = await ctx.db
          .query("effects")
          .withIndex("by_fieldid_and_effectid", (q) =>
            q.eq("fieldId", fieldId).eq("effectId", effect.effectId),
          )
          .unique();
        if (row === null) throw new Error("a returned effect has no row");
        total += getDocumentSize(row) + (learned(effect)?.byteLength ?? 0);
      }
      return total;
    });
  const tail = manifest.recent?.effects ?? [];
  const read = (cost: Cost, returned: number, effects: number, shipped = 0): Read => ({
    cost,
    returned,
    effects,
    facts: shipped,
  });
  return {
    pull: read(pull.cost, await rows(tail), tail.length),
    chunks: read(
      chunks.cost,
      chunks.result.chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0),
      0,
    ),
    past: read(past.cost, await rows(past.result.effects), past.result.effects.length),
    causal: read(
      causal.cost,
      await rows(causal.result.effects),
      causal.result.effects.length,
      facts(causal.result.effects),
    ),
  };
}

test("pull, checkpointRead and causalRead read what they return, flat beside their history, as it scales", async () => {
  // Past what each returns and the facts it learns, the queries and documents stay level, and the
  // bytes grow by a log factor at most.
  const scaling = new Scaling([Scaling.flat("history", 96, 192)], { steady: ["queries", "reads"] });
  await hegel.testAsync(async (tc) => {
    const shape: Shape = {
      runs: tc.draw(
        gs.arrays(gs.text({ minSize: 1, maxSize: 8, alphabet: "abcdef " }), {
          minSize: 1,
          maxSize: 8,
        }),
      ),
      batch: tc.draw(gs.integers({ minValue: 1, maxValue: 16 })),
    };
    const recent = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    await scaling.check(tc, async (drawn) => {
      const measured = await reads(shape, drawn["history"] ?? 0, recent);
      return Object.fromEntries(
        (["pull", "chunks", "past", "causal"] as const).flatMap((name) => {
          const { cost, facts, effects, returned } = measured[name];
          return [
            [`${name} queries`, cost.queries - FACT_READS * facts],
            [`${name} reads`, cost.documentsRead - effects - FACT_READS * facts],
            [`${name} bytes`, cost.bytesRead - returned],
          ];
        }),
      );
    });
  }, settings(3));
});
