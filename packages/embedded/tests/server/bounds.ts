import * as hegel from "@hegeldev/hegel";
import { transactionMetrics } from "../testkit/context";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError, v } from "convex/values";
import { expect, test } from "vitest";

import { bytesHash } from "../../src/lib/hash";
import { concat, hex } from "../../src/merge/identity";
import { MAX_PROJECTION_BYTES, fits } from "../../src/merge/limits";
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
