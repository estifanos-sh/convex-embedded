import * as hegel from "@hegeldev/hegel";
import { transactionMetrics } from "../testkit/context";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError, v } from "convex/values";
import { expect, test } from "vitest";

import { bytesHash } from "../../src/lib/hash";
import { concat, hex } from "../../src/merge/identity";
import { LEAF_BYTES } from "../../src/component/merge/tree";
import {
  MAX_ARRAY_ITEMS,
  MAX_OBJECT_FIELDS,
  MAX_PROJECTION_BYTES,
  fits,
} from "../../src/merge/limits";
import type { AuthoredOperation } from "../../src/merge/operation";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { defineEmbedded } from "../../src/server/define";
import { component as componentApi, reference } from "../testkit/component";
import { branded } from "../testkit/id";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { ACTOR, frame, operationId } from "../testkit/merge/group";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";
import { Scaling } from "../testkit/scaling";

const schema = defineEmbeddedSchema({
  notes: replicatedTable({ body: v.string(), n: v.number() }),
});

const component = componentApi({
  protocol: { installation: {}, pull: reference("embedded") },
  rows: { changed: reference("embedded/rows:changed") },
});

const limitExceeded = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "limitExceeded";

/**
 * A hosted replicated mutation refuses a row past Convex's 1 MiB document bound as the device
 * does, by the same measure, before the deployment's own commit would fail it untyped.
 */
test("a hosted row that would cross a Convex document's 1 MiB bound is refused typed and written nowhere", async () => {
  const embedded = defineEmbedded({ component, schema });
  const seeded = branded("notes", "notes:1");
  const write = embedded.replicated.mutation({
    args: { step: v.string(), size: v.number() },
    handler: async (ctx, args) => {
      if (args.step === "insert") {
        await ctx.db.insert("notes", { body: "x".repeat(args.size), n: 0 });
      } else if (args.step === "patch") {
        await ctx.db.patch("notes", seeded, { body: "y".repeat(args.size), n: 1 });
      } else {
        await ctx.db.replace("notes", seeded, { body: "z".repeat(args.size), n: 2 });
      }
    },
  });
  await hegel.testAsync(async (tc) => {
    const size = tc.draw(
      gs.integers({ minValue: MAX_PROJECTION_BYTES - 64, maxValue: MAX_PROJECTION_BYTES }),
    );
    const step = tc.draw(gs.sampledFrom(["insert", "patch", "replace"] as const));
    const written: unknown[] = [];
    const call = fn.invoke(
      write,
      {
        auth: { getUserIdentity: async () => null },
        db: {
          get: async () => ({ _id: "notes:1", _creationTime: 1, body: "", n: 0 }),
          normalizeId: () => "notes:1",
          insert: async (_table: string, value: unknown) => {
            written.push(value);
            return "notes:2";
          },
          patch: async (_table: string, _id: string, value: unknown) => {
            written.push(value);
          },
          replace: async (_table: string, _id: string, value: unknown) => {
            written.push(value);
          },
        },
        meta: {
          getFunctionMetadata: async () => ({ name: "notes:write", visibility: "public" }),
          getRequestMetadata: async () => ({ requestId: "request" }),
          getTransactionMetrics: transactionMetrics,
        },
        runMutation: async () => null,
      },
      { step, size },
    );
    if (fits({ body: "x".repeat(size), n: 0 })) {
      await call;
      expect(written).toHaveLength(1);
      return;
    }
    await expect(call).rejects.toSatisfy(limitExceeded);
    expect(written).toEqual([]);
  }, settings(40));
});

/**
 * `rounds` groups each insert `scalars` control characters (six JSON bytes apiece) into a text
 * and the next retracts them, so the field's slot-row bound passes the projection limit while its
 * value stays empty; once every fold has run, one small insertion lands. What that push reads.
 */
async function measured(rounds: number, scalars: number): Promise<{ cost: Cost; outcome: string }> {
  const host = new Host();
  const at: Address = { table: "notes", rowId: "notes:limits", field: "body" };
  const pushed = async (counter: bigint, operations: readonly AuthoredOperation[]) => {
    const seen = counter === 0n ? [] : [{ actor: ACTOR, counter: counter - 1n, height: counter }];
    const authored = frame(ACTOR, counter, seen, operations);
    const payload = authored.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    return await host.push([
      {
        effectId: `limits:${counter}`,
        actorId: hex(ACTOR),
        ...at,
        kind: "text",
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
    ]);
  };
  const chunk = 30_000;
  let counter = 0n;
  for (let round = 0; round < rounds; round += 1) {
    const inserts: AuthoredOperation[] = [];
    for (let written = 0; written < scalars; written += chunk) {
      inserts.push({
        type: "textInsert",
        address: null,
        after: null,
        text: new TextEncoder().encode("\u0001".repeat(Math.min(chunk, scalars - written))),
      });
    }
    await pushed(counter, inserts);
    const inserted = counter;
    counter += 1n;
    await pushed(
      counter,
      inserts.map((insert, ordinal) => ({
        type: "textRetract",
        address: null,
        scalarIds: Array.from(
          { length: insert.type === "textInsert" ? insert.text.length : 0 },
          (_, offset) =>
            concat(
              operationId(ACTOR, inserted, ordinal),
              Uint8Array.of(offset >> 8, offset & 0xff),
            ),
        ),
      })),
    );
    counter += 1n;
  }
  await host.scheduled();
  const last = await pushed(counter, [
    { type: "textInsert", address: null, after: null, text: new TextEncoder().encode("ok") },
  ]);
  return { cost: last.cost, outcome: last.result.outcome };
}

/**
 * A push to a field whose slot rows cannot clear the projection limit is measured against what
 * the field renders, not its history: the bytes it reads do not grow with the retracted text
 * behind it, but for a logarithm.
 */
test("measuring a field past its slot-row bound reads what renders, never its history, as it scales", async () => {
  // Each insertion fits alone; two of them pass the bound.
  const scalars = Math.floor((0.6 * MAX_PROJECTION_BYTES) / 6);
  await new Scaling([Scaling.flat("rounds", 2, 2)]).run(1, async (shape) => {
    const { cost, outcome } = await measured(shape["rounds"] ?? 0, scalars);
    expect(outcome).toBe("applied");
    return { bytesRead: cost.bytesRead };
  });
}, 1_200_000);

/** One author's pushes to one field, each a group standing on the one before. */
function author(at: Address, kind: "doc" | "text") {
  const host = new Host();
  let counter = 0n;
  const push = async (operations: readonly AuthoredOperation[]) => {
    const seen = counter === 0n ? [] : [{ actor: ACTOR, counter: counter - 1n, height: counter }];
    const authored = frame(ACTOR, counter, seen, operations);
    const placed = counter;
    counter += 1n;
    const payload = authored.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    const pushed = await host.push([
      {
        effectId: `${at.rowId}:${placed}`,
        actorId: hex(ACTOR),
        ...at,
        kind,
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
    ]);
    return { ...pushed, counter: placed };
  };
  return { host, push };
}

const groups = <T>(items: readonly T[]) =>
  Array.from({ length: Math.ceil(items.length / 256) }, (_, at) =>
    items.slice(at * 256, at * 256 + 256),
  );

/**
 * A map whose history assigned and retracted more keys than an object holds, then `live` keys and
 * one more: what that last push reads.
 */
async function crossed(live: number): Promise<{ cost: Cost; outcome: string }> {
  const { host, push } = author({ table: "notes", rowId: "notes:crossed", field: "body" }, "doc");
  const key = (name: string) => new TextEncoder().encode(name);
  const keys = (prefix: string, count: number) =>
    Array.from({ length: count }, (_, at) => `${prefix}${at}`);
  const assign = (names: readonly string[]): AuthoredOperation[] =>
    names.map((name) => ({
      type: "mapAssign",
      address: null,
      key: key(name),
      value: { kind: "string", value: "v" },
    }));
  // Two rounds of more than half an object's keys, each assigned and retracted: the map held more
  // keys than an object holds over its history, and holds none.
  for (const round of ["a", "b"]) {
    const gone = keys(round, MAX_OBJECT_FIELDS / 2 + 1);
    for (const group of groups(gone)) await push(assign(group));
    for (const group of groups(gone))
      await push(group.map((name) => ({ type: "mapRetract", address: null, key: key(name) })));
  }
  for (const group of groups(keys("live", live))) await push(assign(group));
  await host.scheduled();
  const last = await push(assign(["ok"]));
  return { cost: last.cost, outcome: last.result.outcome };
}

/**
 * A map whose history once held more keys than an object holds is bounded by the keys it holds,
 * so a push that assigns one key reads what it changes, not the whole value again: what it reads
 * does not grow with the keys the field holds, but for a logarithm.
 */
test("a push to a map once past its key bound reads what it changes, not what renders, as it scales", async () => {
  await new Scaling([Scaling.flat("live", 60, 90)], {
    slack: { documentsRead: 8, bytesRead: 2 * LEAF_BYTES },
  }).run(1, async (shape) => {
    const { cost, outcome } = await crossed(shape["live"] ?? 0);
    expect(outcome).toBe("applied");
    return { documentsRead: cost.documentsRead, bytesRead: cost.bytesRead };
  });
}, 1_200_000);

/**
 * A list whose history inserted and retracted more items than an array holds, then `live` items
 * and one more: what that last push reads.
 */
async function listed(live: number): Promise<{ cost: Cost; outcome: string }> {
  const { host, push } = author({ table: "notes", rowId: "notes:listed", field: "body" }, "doc");
  const created = await push([
    { type: "containerCreate", kind: 4 },
    {
      type: "mapAssign",
      address: null,
      key: new TextEncoder().encode("list"),
      value: { kind: "container", operationId: operationId(ACTOR, 0n, 0) },
    },
  ]);
  const list = operationId(ACTOR, created.counter, 0);
  const insert = (count: number, value = "v"): AuthoredOperation[] =>
    Array.from({ length: count }, () => ({
      type: "sequenceInsert",
      address: list,
      after: null,
      value: { kind: "string", value },
    }));
  const inserted = async (count: number, value?: string) => {
    const ids: Uint8Array[] = [];
    for (const group of groups(Array.from({ length: count }))) {
      const { counter } = await push(insert(group.length, value));
      ids.push(...group.map((_, ordinal) => operationId(ACTOR, counter, ordinal)));
    }
    return ids;
  };
  // Two rounds of more than half an array's items, each inserted and retracted.
  for (let round = 0; round < 2; round += 1) {
    const ids = await inserted(MAX_ARRAY_ITEMS / 2 + 1);
    for (const group of groups(ids))
      await push(group.map((elementId) => ({ type: "sequenceRetract", address: list, elementId })));
  }
  await inserted(live, "v".repeat(200));
  await host.scheduled();
  const last = await push(insert(1));
  return { cost: last.cost, outcome: last.result.outcome };
}

/**
 * A list whose history once held more items than an array holds is bounded by the items it
 * renders, so a push inserting one reads what it changes, not the list again: what it reads does
 * not grow with the items the list renders, but for a logarithm.
 */
test("a push to a list once past its item bound reads what it changes, not what renders, as it scales", async () => {
  await new Scaling([Scaling.flat("live", 60, 90)], {
    slack: { documentsRead: 8, bytesRead: 2 * LEAF_BYTES },
  }).run(1, async (shape) => {
    const { cost, outcome } = await listed(shape["live"] ?? 0);
    expect(outcome).toBe("applied");
    return { documentsRead: cost.documentsRead, bytesRead: cost.bytesRead };
  });
}, 1_200_000);

/**
 * A text whose history inserted and retracted more JSON bytes than a document holds, then `live`
 * scalars and one more: what that last push reads.
 */
async function written(live: number): Promise<{ cost: Cost; outcome: string }> {
  const { host, push } = author({ table: "notes", rowId: "notes:written", field: "body" }, "text");
  const chunk = 30_000;
  const scalars = Math.floor((0.6 * MAX_PROJECTION_BYTES) / 6);
  for (let round = 0; round < 2; round += 1) {
    const inserts: AuthoredOperation[] = [];
    for (let at = 0; at < scalars; at += chunk)
      inserts.push({
        type: "textInsert",
        address: null,
        after: null,
        text: new TextEncoder().encode("\u0001".repeat(Math.min(chunk, scalars - at))),
      });
    const { counter } = await push(inserts);
    await push(
      inserts.map((insert, ordinal) => ({
        type: "textRetract",
        address: null,
        scalarIds: Array.from(
          { length: insert.type === "textInsert" ? insert.text.length : 0 },
          (_, offset) =>
            concat(operationId(ACTOR, counter, ordinal), Uint8Array.of(offset >> 8, offset & 0xff)),
        ),
      })),
    );
  }
  for (let at = 0; at < live; at += chunk)
    await push([
      {
        type: "textInsert",
        address: null,
        after: null,
        text: new TextEncoder().encode("x".repeat(Math.min(chunk, live - at))),
      },
    ]);
  await host.scheduled();
  const last = await push([
    { type: "textInsert", address: null, after: null, text: new TextEncoder().encode("ok") },
  ]);
  return { cost: last.cost, outcome: last.result.outcome };
}

/**
 * A text whose history once added more JSON bytes than a document holds is bounded by the bytes
 * it renders, so a push inserting two scalars reads what it changes, never the text it renders:
 * what it reads does not grow with the rendered text, but for a logarithm.
 */
test("a push to a text once past its byte bound reads what it changes, not what renders, as it scales", async () => {
  await new Scaling([Scaling.flat("live", 20_000, 30_000)], {
    slack: { documentsRead: 8, bytesRead: 2 * LEAF_BYTES },
  }).run(1, async (shape) => {
    const { cost, outcome } = await written(shape["live"] ?? 0);
    expect(outcome).toBe("applied");
    return { documentsRead: cost.documentsRead, bytesRead: cost.bytesRead };
  });
}, 1_200_000);
