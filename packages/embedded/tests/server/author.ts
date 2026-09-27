import { ConvexError } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Admission } from "../../src/component/merge/admission";
import { FieldEngine, rootKind } from "../../src/component/merge/engine";
import { Rows } from "../../src/component/merge/rows";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import { Frame } from "../../src/merge/frame";
import { hex, unhex, hostedWriter, hostedActor } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { ACTOR, frame } from "../testkit/merge/requirement";

vi.setConfig({ testTimeout: 300_000 });

const counter: Address = { table: "documents", rowId: "documents:job", field: "views" };
const tags: Address = { table: "documents", rowId: "documents:job", field: "tags" };
const title: Address = { table: "documents", rowId: "documents:job", field: "title" };

type Intent =
  | { op: "splice"; index: number; delete: number; insert: string }
  | { op: "add"; delta: number }
  | { op: "add" | "delete"; value: unknown };

async function author(
  host: Host,
  at: Address,
  kind: "count" | "set" | "text",
  action: string,
  intent: Intent,
) {
  return await host.convex.mutation(api.protocol.author, { ...at, kind, action, intent });
}

/** One device group under `actor` carrying exactly what a count or set intent authors. */
async function device(
  at: Address,
  kind: "count" | "set",
  intent: Intent,
  id: string,
  actor = ACTOR,
  counter = 0n,
): Promise<MergeEffect> {
  const operations = FieldEngine.stateless(kind, intent);
  if (!operations) throw new Error("not a stateless intent");
  const authored = frame(actor, counter, [], operations);
  const payload = authored.bytes.slice().buffer;
  return {
    effectId: id,
    actorId: hex(actor),
    ...at,
    kind,
    paged: false,
    payload,
    hash: await bytesHash(payload),
    intent,
  };
}

async function value(host: Host, at: Address, kind: "count" | "set" | "text"): Promise<unknown> {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
    if (field === null) throw new Error("field missing");
    const folded = await new Fields(ctx).fold(field);
    return folded.engine.materialize(kind);
  });
}

async function groups(host: Host, at: Address): Promise<string[]> {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, at);
    const rows = await ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) => q.eq("fieldId", fieldId).eq("epoch", 0))
      .collect();
    return rows.map((row) => row.groupId);
  });
}

const inadmissible = (refusal: string) => (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === refusal;

describe("a hosted job authors merge groups under the field's hosted writer", () => {
  test("a job and an offline device adding to one count converge in either order", async () => {
    const jobFirst = new Host();
    await author(jobFirst, counter, "count", "digest:1", { op: "add", delta: 5 });
    await jobFirst.push([await device(counter, "count", { op: "add", delta: 3 }, "d1")]);

    const deviceFirst = new Host();
    await deviceFirst.push([await device(counter, "count", { op: "add", delta: 3 }, "d1")]);
    await author(deviceFirst, counter, "count", "digest:1", { op: "add", delta: 5 });

    expect(await value(jobFirst, counter, "count")).toEqual(
      await value(deviceFirst, counter, "count"),
    );
    expect(Number(await value(jobFirst, counter, "count"))).toBe(8);
  });

  test("a job and a device adding set members converge in either order", async () => {
    const jobFirst = new Host();
    await author(jobFirst, tags, "set", "tag:bot", { op: "add", value: "bot" });
    await jobFirst.push([await device(tags, "set", { op: "add", value: "human" }, "d1")]);

    const deviceFirst = new Host();
    await deviceFirst.push([await device(tags, "set", { op: "add", value: "human" }, "d1")]);
    await author(deviceFirst, tags, "set", "tag:bot", { op: "add", value: "bot" });

    const settled = await value(jobFirst, tags, "set");
    expect(settled).toEqual(await value(deviceFirst, tags, "set"));
    expect(JSON.stringify(settled)).toContain("bot");
    expect(JSON.stringify(settled)).toContain("human");
  });

  test("a job's text splice stands on everything the field holds", async () => {
    const host = new Host();
    await author(host, title, "text", "title:1", {
      op: "splice",
      index: 0,
      delete: 0,
      insert: "ab",
    });
    await author(host, title, "text", "title:2", {
      op: "splice",
      index: 1,
      delete: 0,
      insert: "X",
    });
    expect(await value(host, title, "text")).toBe("aXb");
  });

  test("a job retry with the same action applies one group, even after the field moved on", async () => {
    const host = new Host();
    const intent = { op: "add", delta: 5 } as const;
    const first = await author(host, counter, "count", "digest:1", intent);
    expect(first.applied).toBe(true);
    await host.push([await device(counter, "count", { op: "add", delta: 3 }, "d1")]);
    const retry = await author(host, counter, "count", "digest:1", intent);
    expect(retry).toEqual({ ...first, applied: false });
    expect(await groups(host, counter)).toHaveLength(2);
    expect(Number(await value(host, counter, "count"))).toBe(8);
  });

  test("the same action with another intent is refused and authors nothing", async () => {
    const host = new Host();
    await author(host, counter, "count", "digest:1", { op: "add", delta: 5 });
    await expect(
      author(host, counter, "count", "digest:1", { op: "add", delta: 6 }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError && error.data.code === "EMBEDDED_MUTATION_ID_REUSE",
    );
    expect(await groups(host, counter)).toHaveLength(1);
  });

  test("a refused job group spends no counter", async () => {
    const host = new Host();
    await expect(
      author(host, title, "text", "title:bad", { op: "splice", index: 4, delete: 0, insert: "x" }),
    ).rejects.toSatisfy(inadmissible("intentMismatch"));
    const next = await author(host, title, "text", "title:good", {
      op: "splice",
      index: 0,
      delete: 0,
      insert: "x",
    });
    expect(next.counter).toBe("0");
    const after = await author(host, title, "text", "title:bad", {
      op: "splice",
      index: 9,
      delete: 0,
      insert: "x",
    }).catch(() => undefined);
    expect(after).toBeUndefined();
    const last = await author(host, title, "text", "title:end", {
      op: "splice",
      index: 1,
      delete: 0,
      insert: "y",
    });
    expect(last.counter).toBe("1");
    expect(last.actorId).toBe(next.actorId);
  });

  test("a job authors only as its field's hosted writer, which no device can claim", async () => {
    const host = new Host();
    const authored = await author(host, counter, "count", "digest:1", { op: "add", delta: 5 });
    const hosted = await hostedWriter(counter, 0);
    expect(authored.actorId).toBe(hosted);
    expect(hostedActor(authored.actorId)).toBe(hosted);
    expect(hostedActor(hex(ACTOR))).toBeUndefined();
    expect(authored.actorId).not.toBe(hex(ACTOR));
    // A UUIDv4 device draw has version nibble 4 where a hosted writer has 0.
    expect(authored.actorId[12]).toBe("0");

    const forged = await device(
      counter,
      "count",
      { op: "add", delta: 1 },
      "forged",
      Uint8Array.from(Buffer.from(hosted, "hex")),
      1n,
    );
    await expect(host.push([forged])).rejects.toSatisfy(inadmissible("actorMismatch"));
    expect(await groups(host, counter)).toHaveLength(1);

    await expect(
      host.convex.mutation(api.protocol.author, {
        ...counter,
        kind: "count",
        action: "digest:2",
        intent: { op: "add", delta: 1 },
        actorId: hex(ACTOR),
      } as never),
    ).rejects.toThrow();
    expect(await groups(host, counter)).toHaveLength(1);
  });

  test("the hosted writer is one actor per field epoch, however many jobs write", async () => {
    const host = new Host();
    const actors = new Set<string>();
    for (let run = 0; run < 5; run += 1) {
      const authored = await author(host, counter, "count", `run:${run}`, { op: "add", delta: 1 });
      actors.add(authored.actorId);
      expect(authored.counter).toBe(String(run));
    }
    expect(actors.size).toBe(1);
    expect(await hostedWriter(tags, 0)).not.toBe([...actors][0]);
  });

  test("of two jobs authored from one snapshot, the later placement is refused and its retry lands next", async () => {
    // Convex serializes the two transactions under OCC, and convex-test runs them one at a time,
    // so the race is staged by hand: job B derives its group from the snapshot job A also read,
    // A commits first, and B's stale group then reaches placement.
    const host = new Host();
    await author(host, counter, "count", "seed", { op: "add", delta: 1 });
    const hosted = unhex(await hostedWriter(counter, 0));
    const stale = await host.convex.run(async (ctx) => {
      const field = await ctx.db.get(await host.fieldIdIn(ctx, counter));
      if (field === null) throw new Error("field missing");
      const snapshot = (await new Fields(ctx).fold(field)).engine;
      return (await snapshot.author("count", hosted, { op: "add", delta: 7 }))?.bytes.slice()
        .buffer;
    });
    if (stale === undefined) throw new Error("job B authored nothing");
    await author(host, counter, "count", "job:a", { op: "add", delta: 2 });
    const judged = await host.convex.run(async (ctx) => {
      const field = await ctx.db.get(await host.fieldIdIn(ctx, counter));
      if (field === null) throw new Error("field missing");
      const frames = [Frame.decode(new Uint8Array(stale))];
      return new Admission(
        await Rows.open(ctx, field, await new Fields(ctx).canonical(field), frames),
        rootKind("count"),
      ).judge(frames, new Set());
    });
    expect(judged).toEqual({ refused: "duplicateIdentity" });
    const retried = await author(host, counter, "count", "job:b", { op: "add", delta: 7 });
    expect(retried.counter).toBe("2");
    expect(Number(await value(host, counter, "count"))).toBe(10);
  });

  test.each([
    ["count", counter, { op: "add", delta: 1 }],
    ["set", tags, { op: "add", value: "tag" }],
  ] as const)(
    "a %s job authors from the checkpoint's clock and the tail, in the same reads at 1x and 10x history, as the folded field would",
    async (kind, at, intent) => {
      const job = async (history: number) => {
        const host = new Host();
        for (let run = 0; run < history; run += 1) {
          await author(host, at, kind, `history:${run}`, {
            ...intent,
            ...("value" in intent ? { value: `v${run}` } : {}),
          });
        }
        await host.folds();
        const hosted = unhex(await hostedWriter(at, 0));
        const expected = await host.convex.run(async (ctx) => {
          const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
          if (field === null) throw new Error("field missing");
          const engine = (await new Fields(ctx).fold(field)).engine;
          return hex((await engine.author(kind, hosted, intent))?.bytes ?? new Uint8Array());
        });
        const authored = await host.measure((ctx) =>
          ctx.runMutation(api.protocol.author, { ...at, kind, action: "measured", intent }),
        );
        expect(authored.result.applied).toBe(true);
        const bytes = await host.convex.run(async (ctx) => {
          const effect = await ctx.db
            .query("effects")
            .withIndex("by_actorid", (q) => q.eq("actorId", hex(hosted)))
            .order("desc")
            .first();
          return hex(new Uint8Array(effect?.bytes ?? new ArrayBuffer(0)));
        });
        expect(bytes).toBe(expected);
        return authored.cost;
      };
      const small = await job(64);
      const large = await job(640);
      console.log(JSON.stringify({ kind, small, large }));
      expect(large.documentsRead).toBeLessThanOrEqual(small.documentsRead + 4);
      expect(large.bytesRead).toBeLessThanOrEqual(small.bytesRead + small.bytesRead / 4 + 4_096);
    },
  );
});
