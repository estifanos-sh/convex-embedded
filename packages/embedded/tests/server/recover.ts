import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError, v } from "convex/values";
import { describe, expect, test } from "vitest";

import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { bytesHash } from "../../src/lib/hash";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { component as componentApi, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { ACTOR, frame } from "../testkit/merge/requirement";
import * as fn from "../testkit/registered";
import { at, fields } from "../testkit/value";

/**
 * A conflict keeps the device's version on the deployment: for every row the deployment's own run
 * of the handler wrote or whose field it edited, one revision holding the row's after-image and the
 * bytes of each group it authored there, except a version the deployment's row already holds. A
 * write the application's handler, admission or a divergence refused keeps nothing there: it stays
 * on its device, since the deployment denied it.
 */

const schema = defineEmbeddedSchema({
  docs: replicatedTable({ owner: v.string(), body: e.text(), votes: e.count() }),
});
const commit = protocol("commit");
const embedded = defineEmbedded({
  component: componentApi({ protocol: { commit, installation: {} } }),
  schema,
});

async function effect(rowId: string, field: "body" | "votes", counter: bigint) {
  const payload = frame(
    ACTOR,
    counter,
    [],
    [
      field === "body"
        ? { type: "textInsert", address: null, after: null, text: new TextEncoder().encode("x") }
        : { type: "countAdd", address: null, delta: 1n },
    ],
  ).bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: `effect:${rowId}:${field}`,
    actorId: "00".repeat(16),
    table: "docs",
    rowId,
    field,
    kind: field === "body" ? "text" : "count",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

const REFUSALS = ["targetNotLive", "actorChain", "contextMismatch", "limitExceeded"] as const;

type Row = {
  rowId: string;
  image: "value" | "deleted";
  fields: Array<"body" | "votes">;
  held: "missing" | "same" | "other";
};

/** A drawn refusal naming `written`, the rows the deployment's own run of the handler wrote. */
function failure(tc: hegel.TestCase, written: readonly string[]) {
  const kind = tc.draw(
    gs.sampledFrom(["conflict", "rejected", "inadmissible", "divergence"] as const),
  );
  const error =
    kind === "rejected"
      ? new Error("refused by the application")
      : new ConvexError({
          kind: "embeddedReplayFailure",
          code:
            kind === "conflict"
              ? "EMBEDDED_CONFLICT"
              : kind === "divergence"
                ? "EMBEDDED_DIVERGENCE"
                : "EMBEDDED_INADMISSIBLE",
          message: "refused",
          targets: written.map((rowId) => ({ table: "docs", rowId })),
          ...(kind === "inadmissible" ? { refusal: tc.draw(gs.sampledFrom(REFUSALS)) } : {}),
        });
  return { error, wrote: new Set(kind === "conflict" ? written : []) };
}

describe("a conflict keeps the device's version on the deployment", () => {
  test("every row a conflict's run wrote keeps its after-image but a version the deployment holds; any other refusal keeps nothing", async () => {
    await hegel.testAsync(async (tc) => {
      const rows: Row[] = [];
      const count = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      for (let index = 0; index < count; index += 1) {
        const fields = tc.draw(
          gs.arrays(gs.sampledFrom(["body", "votes"] as const), { maxSize: 2, unique: true }),
        );
        const image = tc.draw(gs.sampledFrom(["value", "deleted"] as const));
        const held = tc.draw(gs.sampledFrom(["missing", "same", "other"] as const));
        rows.push({ rowId: `docs:r${index}`, image, fields, held });
      }
      const { error, wrote } = failure(
        tc,
        rows.filter(() => tc.draw(gs.booleans())).map((row) => row.rowId),
      );
      const effects: Array<Awaited<ReturnType<typeof effect>>> = [];
      let counter = 0n;
      for (const row of rows)
        for (const field of row.fields) effects.push(await effect(row.rowId, field, counter++));
      const value = (row: Row) => ({ owner: `device:${row.rowId}` });
      // The collaborative values the write left ride beside its plain value, and the kept
      // revision holds both.
      const collaborative = (row: Row) =>
        Object.fromEntries(row.fields.map((field) => [field, field === "body" ? "device" : 1]));
      const kept = (row: Row) => ({ ...value(row), ...collaborative(row) });
      let committed: Record<string, unknown> | undefined;
      const ctx = {
        auth: { getUserIdentity: async () => null },
        meta: { getRequestMetadata: async () => ({ requestId: "request-1" }) },
        db: {
          normalizeId: (_table: string, id: string) => id,
          get: async (_table: string, id: string) => {
            const row = rows.find((each) => each.rowId === id);
            if (row === undefined || row.held === "missing") return null;
            const owner = row.held === "same" ? value(row).owner : "deployment";
            return { _id: id, _creationTime: 1, owner, body: "", votes: 0 };
          },
        },
        runMutation: async (reference: unknown, args: Record<string, unknown>) => {
          if (reference !== commit) throw error;
          committed = args;
          return at(args, "request", "settlement");
        },
      };
      await fn.invoke(embedded.push, ctx, {
        request: {
          kind: "mutation",
          functionName: "docs:write",
          args: {},
          afterImages: rows.map((row) =>
            row.image === "deleted"
              ? { content: "deleted", table: "docs", rowId: row.rowId }
              : {
                  content: "value",
                  table: "docs",
                  rowId: row.rowId,
                  value: value(row),
                  ...(row.fields.length === 0 ? {} : { collaborative: collaborative(row) }),
                },
          ),
          runtime: { schemaHash: "s", moduleGraphHash: "m", contractId: CURRENT_WIRE_CONTRACT_ID },
          replicaId: "0123456789abcdef0123456789abcdef",
          commitSeq: 1n,
          consumedSeq: 0n,
          mutationId: "mutation-1",
          replayId: "replay-1",
          logicalFingerprint: "l",
          resultHash: "r",
          mutationTime: 1,
          randomSeed: "seed",
          inserts: [],
          reads: [],
          schedules: [],
          uploads: [],
          merge: effects,
          revisionCheckpoints: [],
        },
      });
      const request = fields(at(committed, "request"));
      expect(request.kind).toBe("failure");
      const retained = (row: Row) =>
        wrote.has(row.rowId) &&
        (row.fields.length > 0 ||
          (row.image === "deleted" ? row.held !== "missing" : row.held !== "same"));
      expect(request.revisions).toEqual(
        rows
          .filter(retained)
          .map((row) =>
            row.image === "deleted"
              ? { content: "deleted", table: "docs", rowId: row.rowId }
              : { content: "value", table: "docs", rowId: row.rowId, value: kept(row) },
          ),
      );
    }, settings(100));
  });
});
