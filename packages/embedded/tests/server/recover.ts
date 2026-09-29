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
 * A refused replay keeps the device's version on the deployment: for every row the deployment's own
 * run of the handler wrote or whose field it edited, one revision holding the row's after-image and
 * the bytes of each group it authored there, whether it was a conflict, an admission refusal or a
 * divergence. A conflict keeps no version the deployment's row already holds, and a write the
 * application's handler refused keeps nothing there: the handler may be denying access.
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
  image: "none" | "value" | "deleted";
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
  return {
    conflict: kind === "conflict",
    error,
    wrote: new Set(kind === "rejected" ? [] : written),
  };
}

describe("a refused replay keeps the device's version on the deployment", () => {
  test("every row the deployment's run wrote keeps its after-image and every group; a denial keeps nothing, a conflict no version the deployment holds", async () => {
    await hegel.testAsync(async (tc) => {
      const rows: Row[] = [];
      const count = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      for (let index = 0; index < count; index += 1) {
        const fields = tc.draw(
          gs.arrays(gs.sampledFrom(["body", "votes"] as const), { maxSize: 2, unique: true }),
        );
        const image = tc.draw(
          gs.sampledFrom(
            fields.length === 0
              ? (["value", "deleted"] as const)
              : (["none", "value", "deleted"] as const),
          ),
        );
        const held = tc.draw(gs.sampledFrom(["missing", "same", "other"] as const));
        rows.push({ rowId: `docs:r${index}`, image, fields, held });
      }
      const { conflict, error, wrote } = failure(
        tc,
        rows.filter(() => tc.draw(gs.booleans())).map((row) => row.rowId),
      );
      const effects: Array<Awaited<ReturnType<typeof effect>>> = [];
      let counter = 0n;
      for (const row of rows)
        for (const field of row.fields) effects.push(await effect(row.rowId, field, counter++));
      const snapshots = (row: Row) =>
        effects
          .filter((each) => each.rowId === row.rowId)
          .map((each) => ({
            field: each.field,
            kind: each.kind,
            bytes: each.payload,
            hash: each.hash,
          }));
      const value = (row: Row) => ({ owner: `device:${row.rowId}` });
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
          afterImages: rows.flatMap((row) =>
            row.image === "none"
              ? []
              : row.image === "deleted"
                ? [{ content: "deleted", table: "docs", rowId: row.rowId }]
                : [{ content: "value", table: "docs", rowId: row.rowId, value: value(row) }],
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
      const kept = (row: Row) =>
        wrote.has(row.rowId) &&
        (!conflict ||
          row.fields.length > 0 ||
          (row.image === "deleted" ? row.held !== "missing" : row.held !== "same"));
      expect(request.revisions).toEqual([
        ...rows
          .filter((row) => row.image !== "none" && kept(row))
          .map((row) =>
            row.image === "deleted"
              ? { content: "deleted", table: "docs", rowId: row.rowId }
              : {
                  content: "value",
                  table: "docs",
                  rowId: row.rowId,
                  value: value(row),
                  snapshots: snapshots(row),
                },
          ),
        ...rows
          .filter((row) => row.image === "none" && wrote.has(row.rowId))
          .map((row) => ({
            content: "fields",
            table: "docs",
            rowId: row.rowId,
            snapshots: snapshots(row),
          })),
      ]);
    }, settings(100));
  });
});
