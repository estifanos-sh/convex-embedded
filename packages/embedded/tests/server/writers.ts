import { expect, test, vi } from "vitest";

import { bytesHash } from "../../src/lib/hash";
import { Clock, MAX_CHANGES } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { finalLineage } from "../testkit/merge/lineage";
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
    this.#clock = new Clock(0n, lineage);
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
        epoch: 0n,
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
test("a push costs the deployment what its witness names, not the field's writers or history", async () => {
  const narrow = await churn(30, 10);
  const wide = await churn(300, 10);
  const long = await churn(30, 100);
  console.info(
    `per push: 30 writers ${JSON.stringify(narrow)}; 300 writers ${JSON.stringify(wide)}; ` +
      `30 writers, 100 pushes ${JSON.stringify(long)}`,
  );
  for (const key of ["documentsRead", "bytesRead", "documentsWritten", "bytesWritten"] as const) {
    // A trie path grows with log2 of the writers; nothing else may.
    expect(wide[key], `${key} at 10x writers`).toBeLessThanOrEqual(narrow[key] * 2 + 8);
    expect(long[key], `${key} at 10x history`).toBeLessThanOrEqual(narrow[key] * 2 + 8);
  }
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
  for (const effect of effects) devices.adopt(effect);
  const { result, cost } = await host.push([await devices.author(actor(MAX_CHANGES), 0n)]);
  console.info(`a ${MAX_CHANGES}-change witness: ${JSON.stringify(cost)}`);
  expect(result.outcome).toBe("applied");
  expect(cost.documentsRead).toBeLessThanOrEqual(3 * MAX_CHANGES);
  expect(cost.documentsWritten).toBeLessThanOrEqual(2 * MAX_CHANGES);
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
