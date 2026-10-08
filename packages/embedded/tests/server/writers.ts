import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Editor } from "../../src/merge/editor";

import { bytesHash } from "../../src/lib/hash";
import { Admission } from "../../src/component/merge/admission";
import { Clock, ClockTrie, MAX_CHANGES } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { finalLineage } from "../testkit/merge/lineage";
import { Scaling } from "../testkit/scaling";
import { groupId } from "../testkit/typist";

vi.setConfig({ testTimeout: 600_000 });

const at: Address = { table: "documents", rowId: "documents:writers", field: "body" };
const encoder = new TextEncoder();

const actor = (index: number): Uint8Array => {
  const bytes = new Uint8Array(16);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, Math.imul(index + 1, 0x9e3779b1) >>> 0, false);
  bytes[0] = (bytes[0] ?? 0) | 1;
  view.setUint32(12, index + 1, false);
  return bytes;
};

/** Every device of the field as one clock: each authors on everything written before it. */
class Devices {
  readonly #clock: Clock;
  readonly #lineage: Uint8Array;

  constructor(lineage: Uint8Array) {
    this.#lineage = lineage;
    this.#clock = new Clock(lineage);
  }

  /** Learn a group another device pushed. */
  adopt(effect: MergeEffect): void {
    const frame = Frame.decode(new Uint8Array(effect.payload));
    this.#clock.advance(frame.group, frame.root, frame.witness);
  }

  async author(who: Uint8Array, counter: bigint): Promise<MergeEffect> {
    const frame = new Frame(
      {
        groupId: groupId(who, counter),
        authorContextRoot: unhex(this.#clock.root),
        lineage: this.#lineage,
        witness: this.#clock.witness(hex(who)),
      },
      [{ type: "mapAssign", address: null, key: encoder.encode("k"), value: { kind: "null" } }],
    );
    this.#clock.advance(frame.group, frame.root, frame.witness);
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    return {
      effectId: `writers:${hex(who)}:${counter}`,
      actorId: hex(who),
      ...at,
      kind: "doc",
      payload,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
  }
}

/**
 * `writers` devices each push once, each having seen every push before it, then one more pushes
 * `run` groups. Returns what one of those pushes costs the deployment, on average.
 */
async function churn(writers: number, run: number): Promise<Cost> {
  const host = new Host();
  const devices = new Devices(await finalLineage(at.table, at.rowId, at.field));
  for (let index = 0; index < writers; index += 1) {
    const pushed = await host.push([await devices.author(actor(index), 0n)]);
    expect(pushed.result.outcome).toBe("applied");
  }
  const active = actor(writers);
  const total: Cost = {
    queries: 0,
    documentsRead: 0,
    bytesRead: 0,
    documentsWritten: 0,
    bytesWritten: 0,
  };
  for (let counter = 0n; counter < BigInt(run); counter += 1n) {
    const { result, cost } = await host.push([await devices.author(active, counter)]);
    expect(result.outcome).toBe("applied");
    for (const key of Object.keys(total) as (keyof Cost)[]) total[key] += cost[key];
  }
  const each = Object.fromEntries(
    Object.entries(total).map(([key, value]) => [key, Math.round(value / run)]),
  ) as Cost;
  return each;
}

/**
 * A push's cost to the deployment is what its witness names: its context's changes and their
 * paths. It does not grow with the field's writers, nor with its history.
 */
test("a push costs the deployment what its witness names, not the field's writers or history, as it scales", async () => {
  // A trie path grows with log2 of the writers; nothing else may.
  const scaling = new Scaling([Scaling.flat("writers", 15, 30), Scaling.flat("run", 5, 10)], {
    slack: { documentsRead: 8, bytesRead: 8, documentsWritten: 8, bytesWritten: 8 },
  });
  await scaling.run(3, async (shape) => {
    const { documentsRead, bytesRead, documentsWritten, bytesWritten } = await churn(
      shape["writers"] ?? 0,
      shape["run"] ?? 0,
    );
    return { documentsRead, bytesRead, documentsWritten, bytesWritten };
  });
});

/**
 * The widest witness a frame carries: every one of `MAX_CHANGES` concurrent writers named past its
 * base. Admitting it reads a group row per change and writes the context's branches once, inside
 * one transaction's limits, so verifying a witness never needs a second transaction.
 */
test("a witness at its change bound is admitted within one transaction", async () => {
  const host = new Host();
  const lineage = await finalLineage(at.table, at.rowId, at.field);
  const concurrent: Devices[] = [];
  const effects: MergeEffect[] = [];
  const devices = new Devices(lineage);
  for (let index = 0; index < MAX_CHANGES; index += 1) {
    // Each writer authors on nothing, so the field holds an antichain as wide as a witness names.
    const alone = new Devices(lineage);
    concurrent.push(alone);
    effects.push(await alone.author(actor(index), 0n));
  }
  // A commit carries at most 128 actors' effects.
  for (let start = 0; start < effects.length; start += 128) {
    const batch = effects.slice(start, start + 128);
    expect((await host.push(batch)).result.outcome).toBe("applied");
  }
  // Folded whole, so the field's clock is read back from its stored pages alone.
  for (const effect of effects) devices.adopt(effect);
  const { result, cost } = await host.push([await devices.author(actor(MAX_CHANGES), 0n)]);
  console.info(`a ${MAX_CHANGES}-change witness: ${JSON.stringify(cost)}`);
  expect(result.outcome).toBe("applied");
  expect(cost.documentsRead).toBeLessThanOrEqual(3 * MAX_CHANGES);
  expect(cost.documentsWritten).toBeLessThanOrEqual(2 * MAX_CHANGES);
  within(cost);
});

/** Convex's per-transaction limits, as convex-test enforces them. */
const LIMITS: Cost = {
  queries: 4_096,
  documentsRead: 32_000,
  bytesRead: 16 * 1024 * 1024,
  documentsWritten: 16_000,
  bytesWritten: 16 * 1024 * 1024,
};

/**
 * A transaction at the change bound fits every limit with a quarter of it to spare: beside the
 * witness's 1,024 changes, its group applies against a slot those 1,024 heads each contribute to.
 */
function within(cost: Cost): void {
  for (const key of Object.keys(LIMITS) as (keyof Cost)[])
    expect(cost[key], key).toBeLessThanOrEqual((3 * LIMITS[key]) / 4);
}

/**
 * A hosted edit on a field whose clock is a folded antichain at the change bound authors on the
 * highest group within one transaction, every limit to spare: its witness walks the clock's pages,
 * never its branches one at a time.
 */
test("a hosted edit at the change bound fits a transaction", async () => {
  const { host } = await antichain(MAX_CHANGES + 1);
  const { cost } = await host.measure(async (ctx) => {
    const request = { ...at, kind: "doc" as const };
    const writer = await ctx.runQuery(api.protocol.writer, request);
    const editor = new Editor("doc", {
      open: async () => ({
        group: new Uint8Array(writer.group),
        scope: { lineage: new Uint8Array(writer.lineage) },
      }),
      read: () => Promise.reject(new Error("this edit reads nothing")),
    });
    await editor.assign({ key: "k", value: 1 });
    return await ctx.runMutation(api.protocol.edit, {
      ...request,
      plan: editor.plan().slice().buffer,
      group: writer.group,
    });
  });
  console.info(`a hosted edit at the change bound: ${JSON.stringify(cost)}`);
  within(cost);
});

/**
 * `heads` writers each push once on nothing, so the field holds an antichain that wide, and a
 * device has seen every one of them.
 */
async function antichain(heads: number) {
  const host = new Host();
  const lineage = await finalLineage(at.table, at.rowId, at.field);
  const devices = new Devices(lineage);
  const effects: MergeEffect[] = [];
  for (let index = 0; index < heads; index += 1)
    effects.push(await new Devices(lineage).author(actor(index), 0n));
  for (let start = 0; start < effects.length; start += 128) {
    const batch = effects.slice(start, start + 128);
    expect((await host.push(batch)).result.outcome).toBe("applied");
  }
  // Folded whole, so the field's clock is read back from its stored pages alone.
  for (const effect of effects) devices.adopt(effect);
  return { host, devices };
}

/**
 * A witness names a base and at most `MAX_CHANGES` actors past it. A writer that has seen more
 * concurrent heads than that past every base it can name — its own previous group, or the group
 * placed highest — is refused `limitExceeded`, on a device and in a hosted edit alike; one at the
 * bound authors on the highest group.
 */
test("a writer past a witness's change bound is refused limitExceeded, on a device and hosted", async () => {
  const at_bound = await antichain(MAX_CHANGES + 1);
  await expect(at_bound.devices.author(actor(MAX_CHANGES + 1), 0n)).resolves.toBeDefined();
  await expect(
    at_bound.host.edit(at, "doc", async (editor) => editor.assign({ key: "k", value: 1 })),
  ).resolves.toBeDefined();

  const past = await antichain(MAX_CHANGES + 2);
  await expect(past.devices.author(actor(MAX_CHANGES + 2), 0n)).rejects.toMatchObject({
    code: "limitExceeded",
  });
  await expect(
    past.host.edit(at, "doc", async (editor) => editor.assign({ key: "k", value: 1 })),
  ).rejects.toMatchObject({ data: { code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded" } });
});

/**
 * Every clock branch a judgement or a witness opens is loaded a level at a time before it runs, so
 * neither runs again for a branch it found missing: admitting the widest witness judges its push
 * once, and a hosted edit at the bound reads each base it weighs once.
 */
test("admission and a hosted witness run once over branches loaded beforehand", async () => {
  const { host, devices } = await antichain(MAX_CHANGES);
  const judged = vi.spyOn(Admission.prototype, "judge");
  expect((await host.push([await devices.author(actor(MAX_CHANGES), 0n)])).result.outcome).toBe(
    "applied",
  );
  expect(judged).toHaveBeenCalledTimes(1);
  judged.mockRestore();
  const bound = await antichain(MAX_CHANGES + 1);
  const weighed = vi.spyOn(ClockTrie.prototype, "changes");
  await bound.host.edit(at, "doc", async (editor) => editor.assign({ key: "k", value: 1 }));
  expect(weighed).toHaveBeenCalledTimes(1);
  weighed.mockRestore();
});
