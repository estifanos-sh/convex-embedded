import { expect, test } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { unhex, identityKeyOf, provisionalKey, lineageKey } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";

const ACTOR = "aabbccddeeff00112233445566778899";

/** The canonical lineage a row inserted by `mutationId` gives its field `at`. */
async function insertedLineage(mutationId: string, at: Address): Promise<Uint8Array> {
  const identity = await identityKeyOf(null);
  const digest = await provisionalKey(unhex(identity.slice(3)), mutationId, 0, at.table, at.field);
  return unhex(await lineageKey({ kind: "provisional", digest: unhex(digest.slice(3)) }));
}

/**
 * The first group an actor authors for `at`: one text insert standing on nothing, authored under
 * `lineage`, the field's final key unless its row was inserted by a replica.
 */
async function first(at: Address, effectId: string, lineage?: Uint8Array): Promise<MergeEffect> {
  const group = new Uint8Array(24);
  group.set(unhex(ACTOR));
  const scoped = lineage ?? unhex(await lineageKey({ kind: "final", ...at }));
  const clock = new Clock(0n, scoped);
  const frame = new Frame(
    {
      groupId: group,
      epoch: 0n,
      authorContextRoot: unhex(clock.root),
      lineage: scoped,
      authorContext: [],
    },
    [{ type: "textInsert", address: null, after: null, text: new TextEncoder().encode("a") }],
  );
  const payload = frame.bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId,
    actorId: ACTOR,
    ...at,
    kind: "text",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

test("a group authored for one field is refused by another as foreignField", async () => {
  const host = new Host();
  const own: Address = { table: "documents", rowId: "documents:own", field: "body" };
  const other: Address = { table: "documents", rowId: "documents:other", field: "body" };
  expect((await host.push([await first(own, "own:1")])).result.outcome).toBe("applied");

  await expect(host.push([await first(other, "other:1")])).rejects.toMatchObject({
    data: { code: "EMBEDDED_INADMISSIBLE", refusal: "foreignField" },
  });
  expect((await host.push([await first(own, "own:1")])).result.outcome).toBe("applied");
});

test("a group delivered to another field before its own is refused as foreignField", async () => {
  const host = new Host();
  const own: Address = { table: "documents", rowId: "documents:own", field: "body" };
  const other: Address = { table: "documents", rowId: "documents:other", field: "body" };
  const authored = await first(own, "own:1");
  await expect(host.push([{ ...authored, ...other }])).rejects.toMatchObject({
    data: { code: "EMBEDDED_INADMISSIBLE", refusal: "foreignField" },
  });
  expect((await host.push([authored])).result.outcome).toBe("applied");
});

test("a field's canonical lineage is the provisional key its creating push recorded, else its final key", async () => {
  const host = new Host();
  const created: Address = { table: "documents", rowId: "documents:created", field: "body" };
  const pulled: Address = { table: "documents", rowId: "documents:pulled", field: "body" };
  const request = await host.request([]);
  if (request.kind !== "apply") throw new Error("expected an apply request");
  const lineage = await insertedLineage(request.settlement.mutationId, created);
  const inserted: typeof request = {
    ...request,
    merge: [await first(created, "created:1", lineage)],
    settlement: {
      ...request.settlement,
      inserts: [{ table: created.table, id: created.rowId, ordinal: 0 }],
    },
  };
  await host.measure((ctx) => ctx.runMutation(api.protocol.commit, { request: inserted }));

  const identity = await identityKeyOf(null);
  const provisional = await provisionalKey(
    unhex(identity.slice(3)),
    request.settlement.mutationId,
    0,
    created.table,
    created.field,
  );
  const canonical = (at: Address) =>
    host.convex.run(async (ctx) => await new Fields(ctx).canonical(at));
  expect(await canonical(created)).toBe(
    await lineageKey({ kind: "provisional", digest: unhex(provisional.slice(3)) }),
  );
  expect(await canonical(pulled)).toBe(await lineageKey({ kind: "final", ...pulled }));
});

test("an offline creator's provisional key stays canonical when its insert push did not write the field", async () => {
  const host = new Host();
  const created: Address = { table: "documents", rowId: "documents:later", field: "body" };
  const insert = await host.request([]);
  if (insert.kind !== "apply") throw new Error("expected an apply request");
  await host.measure((ctx) =>
    ctx.runMutation(api.protocol.commit, {
      request: {
        ...insert,
        settlement: {
          ...insert.settlement,
          inserts: [{ table: created.table, id: created.rowId, ordinal: 0 }],
        },
      },
    }),
  );
  const lineage = await insertedLineage(insert.settlement.mutationId, created);
  expect((await host.push([await first(created, "later:1", lineage)])).result.outcome).toBe(
    "applied",
  );

  const identity = await identityKeyOf(null);
  const provisional = await provisionalKey(
    unhex(identity.slice(3)),
    insert.settlement.mutationId,
    0,
    created.table,
    created.field,
  );
  expect(await host.convex.run(async (ctx) => await new Fields(ctx).canonical(created))).toBe(
    await lineageKey({ kind: "provisional", digest: unhex(provisional.slice(3)) }),
  );
});

test("a pull discloses a replica-inserted row's canonical key for a field with no history", async () => {
  const host = new Host();
  const created: Address = { table: "documents", rowId: "documents:fresh", field: "body" };
  const other: Address = { table: "documents", rowId: "documents:server", field: "body" };
  const insert = await host.request([]);
  if (insert.kind !== "apply") throw new Error("expected an apply request");
  await host.measure((ctx) =>
    ctx.runMutation(api.protocol.commit, {
      request: {
        ...insert,
        settlement: {
          ...insert.settlement,
          inserts: [{ table: created.table, id: created.rowId, ordinal: 0 }],
        },
      },
    }),
  );
  const pulled = await host.convex.query(api.protocol.pull, {
    runtime: {
      schemaHash: "schema",
      moduleGraphHash: "modules",
      contractId: CURRENT_WIRE_CONTRACT_ID,
    },
    rows: [created, other].map(({ table, rowId }) => ({
      table,
      rowId,
      fields: {},
      mergeFields: ["body"],
      mergeKinds: ["text" as const],
    })),
  });
  const identity = await identityKeyOf(null);
  const provisional = await provisionalKey(
    unhex(identity.slice(3)),
    insert.settlement.mutationId,
    0,
    created.table,
    created.field,
  );
  expect(pulled.merge).toEqual([
    {
      ...created,
      kind: "text",
      epoch: 0,
      lineage: await lineageKey({ kind: "provisional", digest: unhex(provisional.slice(3)) }),
    },
  ]);
});
