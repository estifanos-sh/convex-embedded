import { ConvexError } from "convex/values";
import { describe, expect, test } from "vitest";

import { api } from "../../src/component/_generated/api";
import { bytesHash } from "../../src/lib/hash";
import type { Frame } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import type { Requirement } from "../../src/merge/requirement";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { ACTOR, OTHER, THIRD, frame, operationId } from "../testkit/merge/requirement";

const encoder = new TextEncoder();
const title: Address = { table: "documents", rowId: "documents:transaction", field: "title" };
const outline: Address = { table: "documents", rowId: "documents:transaction", field: "outline" };

const assign = (key: string, value: string) =>
  ({
    type: "mapAssign",
    address: null,
    key: encoder.encode(key),
    value: { kind: "string", value },
  }) as const;

const onKey = (key: string, operation: Uint8Array | null): Requirement => ({
  address: null,
  selector: { kind: "map", key },
  holds: "operation",
  operation,
});

async function effect(
  at: Address,
  actor: Uint8Array,
  authored: Frame,
  id: string,
): Promise<MergeEffect> {
  const payload = authored.bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId: id,
    actorId: hex(actor),
    ...at,
    kind: "doc",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

async function groups(host: Host, at: Address): Promise<number> {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
      )
      .unique();
    if (field === null) return 0;
    const rows = await ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .collect();
    return rows.length;
  });
}

const refused = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "requirementNotHeld";

/** Field `outline` already holds `k`, written by another device the transaction's author has seen. */
async function seeded(host: Host) {
  const seed = frame(OTHER, 0n, [], [assign("k", "theirs")]);
  expect((await host.push([await effect(outline, OTHER, seed, "seed")])).result.outcome).toBe(
    "applied",
  );
}

const seen = [{ actor: OTHER, counter: 0n, height: 1n }];

describe("one commit carries an transaction's groups on several fields all-or-none", () => {
  test("a requirement refused on one field publishes no group on any field", async () => {
    const host = new Host();
    await seeded(host);
    const titled = frame(THIRD, 0n, [], [assign("text", "new")]);
    const outlined = frame(ACTOR, 0n, seen, [assign("k", "mine")], [onKey("k", null)]);
    const pushed = host.push([
      await effect(title, THIRD, titled, "transaction:title"),
      await effect(outline, ACTOR, outlined, "transaction:outline"),
    ]);
    await expect(pushed).rejects.toSatisfy(refused);
    expect(await groups(host, title)).toBe(0);
    expect(await groups(host, outline)).toBe(1);
  });

  test("a transaction whose requirements hold publishes every field, and its replay publishes nothing more", async () => {
    const host = new Host();
    await seeded(host);
    const titled = frame(THIRD, 0n, [], [assign("text", "new")]);
    const outlined = frame(
      ACTOR,
      0n,
      seen,
      [assign("k", "mine")],
      [onKey("k", operationId(OTHER, 0n, 0))],
    );
    const request = await host.request([
      await effect(title, THIRD, titled, "transaction:title"),
      await effect(outline, ACTOR, outlined, "transaction:outline"),
    ]);
    const first = await host.measure((ctx) => ctx.runMutation(api.protocol.commit, { request }));
    expect(first.result.outcome).toBe("applied");
    expect(await groups(host, title)).toBe(1);
    expect(await groups(host, outline)).toBe(2);
    const again = host.measure((ctx) => ctx.runMutation(api.protocol.commit, { request }));
    await expect(again).rejects.toSatisfy(
      (error: unknown) => error instanceof ConvexError && error.data.code === "EMBEDDED_DUPLICATE",
    );
    expect(await groups(host, title)).toBe(1);
    expect(await groups(host, outline)).toBe(2);
  });

  test("a structural refusal on the second field unwinds the first", async () => {
    const host = new Host();
    const titled = frame(THIRD, 0n, [], [assign("text", "new")]);
    const skipped = frame(ACTOR, 1n, [], [assign("k", "gap")]);
    const pushed = host.push([
      await effect(title, THIRD, titled, "transaction:title"),
      await effect(outline, ACTOR, skipped, "transaction:outline"),
    ]);
    await expect(pushed).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError && error.data.code === "EMBEDDED_INADMISSIBLE",
    );
    expect(await groups(host, title)).toBe(0);
    expect(await groups(host, outline)).toBe(0);
  });
});
