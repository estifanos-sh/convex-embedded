import { ConvexError } from "convex/values";
import { describe, expect, test } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import type { Frame } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { ACTOR, frame } from "../testkit/merge/requirement";

/**
 * The multi-row graph as the deployment holds it: every node is a row with its own `links` map,
 * whose keys name the rows it links to. Deleting a node deletes its row; what that does to the
 * row's field and to the rows that name it is the reference law under test.
 */
const encoder = new TextEncoder();
const links = (id: string): Address => ({ table: "nodes", rowId: `nodes:${id}`, field: "links" });

const assign = (key: string) =>
  ({
    type: "mapAssign",
    address: null,
    key: encoder.encode(key),
    value: { kind: "string", value: "edge" },
  }) as const;

async function effect(at: Address, authored: Frame, id: string): Promise<MergeEffect> {
  const payload = authored.bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: id,
    actorId: hex(authored.actor),
    ...at,
    kind: "doc",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

/**
 * The writer that created node `id`: an actor writes one field, so every row's seed has its own.
 * Its 16 bytes spell the node's index so they are distinct and nonzero.
 */
const seeder = (id: string) => {
  const actor = new Uint8Array(16).fill(0x5e);
  new DataView(actor.buffer).setUint32(12, Number(id.slice(1)) + 1);
  return actor;
};

/** Node `id` created by its own seeding actor with one link. */
async function seed(host: Host, ids: readonly string[], target = "n0") {
  for (let start = 0; start < ids.length; start += 100) {
    const batch = ids.slice(start, start + 100);
    await host.push(
      await Promise.all(
        batch.map((id) =>
          effect(links(id), frame(seeder(id), 0n, [], [assign(target)]), `seed:${id}`),
        ),
      ),
    );
  }
}

/** A device's link from `id` to `to` under `actor`, standing on the row's seed. */
const link = (id: string, to: string, actor = ACTOR, counter = 0n) =>
  effect(
    links(id),
    frame(actor, counter, [{ actor: seeder(id), counter: 0n, height: 1n }], [assign(to)]),
    `link:${id}:${to}`,
  );

async function remove(host: Host, id: string) {
  const request = await host.request([]);
  const deleted = {
    ...request,
    changes: [{ op: "del" as const, table: "nodes", rowId: `nodes:${id}`, plainHash: "gone" }],
  };
  return await host.measure((ctx) => ctx.runMutation(api.protocol.commit, { request: deleted }));
}

async function state(host: Host, id: string) {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, links(id)));
    if (field === null) throw new Error("field missing");
    const groups = await ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .collect();
    const value = (await new Fields(ctx).fold(field)).engine.materialize("doc");
    return { detached: field.detached, epoch: field.epoch, groups: groups.length, value };
  });
}

const refusedAs = (refusal: string) => (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === refusal;

describe("row deletion against live references", () => {
  test("a group pushed into a row deleted before it lands is refused as targetNotLive and lands nothing", async () => {
    const host = new Host();
    await seed(host, ["n1"]);
    await remove(host, "n1");
    const before = await state(host, "n1");
    await expect(host.push([await link("n1", "n2")])).rejects.toSatisfy(refusedAs("targetNotLive"));
    expect(await state(host, "n1")).toEqual(before);
  });

  test("a deleted row's field is detached with its history retained, and no pull or fold resurrects it", async () => {
    const host = new Host();
    await seed(host, ["n1"]);
    await host.push([await link("n1", "n2")]);
    const live = await state(host, "n1");
    await remove(host, "n1");
    const deleted = await state(host, "n1");
    expect(deleted).toEqual({ ...live, detached: true });

    const pulled = await host.convex.query(api.protocol.pull, {
      runtime: {
        schemaHash: "schema",
        moduleGraphHash: "modules",
        contractId: CURRENT_WIRE_CONTRACT_ID,
      },
      rows: [
        {
          table: "nodes",
          rowId: "nodes:n1",
          fields: {},
          mergeFields: ["links"],
          mergeKinds: ["doc"],
        },
      ],
    });
    expect(pulled.merge).toEqual([]);
    await host.folds();
    expect(await state(host, "n1")).toEqual(deleted);
    const fieldId = await host.fieldId(links("n1"));
    expect(await host.convex.query(internal.protocol.foldRead, { fieldId, epoch: 0 })).toBeNull();
  });

  test("rows that name a deleted row keep their links as written", async () => {
    const host = new Host();
    await seed(host, ["n1", "n2", "n3"], "n1");
    await remove(host, "n1");
    for (const id of ["n2", "n3"]) {
      const held = await state(host, id);
      expect(held.detached).toBe(false);
      expect(held.value).toEqual({ n1: "edge" });
    }
    await host.push([await link("n2", "n4")]);
    expect((await state(host, "n2")).value).toEqual({ n1: "edge", n4: "edge" });
  });

  test("hosted counted cost of a link and a delete does not follow the number of rows", async () => {
    const costs: Record<number, { link: Cost; delete: Cost }> = {};
    // convex-test answers every index range by scanning every stored document, so seeding is
    // quadratic in wall time while the counted cost per push stays flat; 2,000 rows keep the gate
    // twentyfold apart without spending the lane's time in the harness.
    for (const size of [100, 2_000]) {
      const host = new Host();
      await seed(
        host,
        Array.from({ length: size }, (_, index) => `n${index}`),
      );
      const linked = await host.push([await link("n1", "n2")]);
      const deleted = await remove(host, "n2");
      costs[size] = { link: linked.cost, delete: deleted.cost };
    }
    console.table(
      Object.entries(costs).flatMap(([size, measured]) =>
        Object.entries(measured).map(([operation, cost]) => ({ size, operation, ...cost })),
      ),
    );
    for (const operation of ["link", "delete"] as const) {
      const small = costs[100]?.[operation];
      const large = costs[2_000]?.[operation];
      if (small === undefined || large === undefined) throw new Error("missing measurement");
      expect(large.documentsRead, operation).toBeLessThanOrEqual(small.documentsRead + 2);
      expect(large.documentsWritten, operation).toBe(small.documentsWritten);
      expect(large.bytesRead, operation).toBeLessThanOrEqual(small.bytesRead + 1_024);
    }
  }, 300_000);
});
