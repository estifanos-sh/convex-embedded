import { afterEach, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { WIRE_BLOB_CHUNK_BYTES } from "../../src/contract/generated";
import { Clock } from "../../src/merge/clock";
import { Checkpoint, Frame } from "../../src/merge/frame";
import { unhex } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { bytesHash } from "../../src/lib/hash";
import { sha256Bytes } from "../../src/lib/sha";
import { FieldEngine } from "../../src/component/merge/engine";

const FOLD_EVERY_HEIGHT = 32;
// 16k groups spends ~20 minutes in convex-test's in-memory store, so it runs beside 100k on demand.
const sizes = [
  1_024,
  4_096,
  ...(process.env.EMBEDDED_FOLD_COST_LARGE === "1" ? [16_384] : []),
  ...(process.env.EMBEDDED_FOLD_COST_100K === "1" ? [100_000] : []),
];
vi.setConfig({ testTimeout: 1_800_000 });
afterEach(() => vi.restoreAllMocks());

/** One device appending a map key per group, as the product fold cost bench authors it. */
class Author {
  readonly #actor: Uint8Array;
  readonly #clock = new Clock(0n);
  readonly frames: Frame[] = [];
  #counter = 0n;

  constructor(
    readonly at: Address,
    readonly actorId = "07070707070707070707070707070707",
    readonly value = "v",
  ) {
    this.#actor = unhex(actorId);
  }

  async next(): Promise<MergeEffect> {
    const groupId = new Uint8Array(24);
    groupId.set(this.#actor);
    new DataView(groupId.buffer).setBigUint64(16, this.#counter, false);
    const frame = new Frame(
      {
        groupId,
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        authorContext: this.#clock.context.leaves,
      },
      [
        {
          type: "mapAssign",
          address: null,
          key: new TextEncoder().encode(`key-${this.#counter}`),
          value: { kind: "string", value: this.value },
        },
      ],
    );
    this.#clock.advance(frame.group, frame.root, frame.context);
    this.#counter += 1n;
    this.frames.push(frame);
    return await this.effect(frame.bytes.slice().buffer, `${this.#counter}`);
  }

  /** The update carrying these bytes, as this author's merge intent. */
  async effect(payload: ArrayBuffer, name: string): Promise<MergeEffect> {
    const hash = await bytesHash(payload);
    return {
      effectId: `${this.at.rowId}/${this.at.field}:${this.actorId}:${name}`,
      actorId: this.actorId,
      ...this.at,
      kind: "doc",
      payload,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
  }
}

test.each(sizes)(
  "scheduled folds at %i groups read and decode the bounded tail, never the history",
  async (groups) => {
    const at: Address = { table: "documents", rowId: "documents:fold", field: "body" };
    const host = new Host();
    const author = new Author(at);
    const decode = vi.spyOn(Frame, "decode");
    let folds = 0;
    let bytesRead = 0;
    let decoded = 0;
    let widest = { bytesRead: 0, decoded: 0 };
    for (let placed = 0; placed < groups; placed += 16) {
      const effects = [];
      for (let index = 0; index < 16; index += 1) effects.push(await author.next());
      expect((await host.push(effects)).result.outcome).toBe("applied");
      if ((placed + 16) % FOLD_EVERY_HEIGHT !== 0) continue;
      const fieldId = await host.fieldId(at);
      decode.mockClear();
      const read = await host.measure((ctx) =>
        ctx.runQuery(internal.protocol.foldRead, { fieldId, epoch: 0 }),
      );
      folds += 1;
      bytesRead += read.cost.bytesRead;
      decoded += decode.mock.calls.length;
      widest = {
        bytesRead: Math.max(widest.bytesRead, read.cost.bytesRead),
        decoded: Math.max(widest.decoded, decode.mock.calls.length),
      };
      await host.folds();
    }
    console.log(JSON.stringify({ groups, folds, bytesRead, decoded, widest }));
    expect(widest.decoded).toBeLessThanOrEqual(2 * FOLD_EVERY_HEIGHT);
    expect(decoded).toBeLessThanOrEqual(2 * groups);
    expect(widest.bytesRead).toBeLessThanOrEqual(WIRE_BLOB_CHUNK_BYTES + 64 * 1024);
    expect(bytesRead).toBeLessThanOrEqual(folds * (WIRE_BLOB_CHUNK_BYTES + 64 * 1024));
  },
);

/** The field's newest checkpoint as stored, and the canonical replay of its whole log. */
async function stored(host: Host, at: Address) {
  const fieldId = await host.fieldId(at);
  return await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    if (checkpoint === undefined) throw new Error("checkpoint missing");
    const blob = await ctx.db.get("blobs", checkpoint.blobId);
    const chunks = await ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) => q.eq("blobId", checkpoint.blobId))
      .collect();
    const bytes = new Uint8Array(
      chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0),
    );
    let offset = 0;
    for (const chunk of chunks) {
      expect(sha256Bytes(new Uint8Array(chunk.bytes))).toBe(chunk.hash);
      bytes.set(new Uint8Array(chunk.bytes), offset);
      offset += chunk.bytes.byteLength;
    }
    const effects = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .collect();
    const canonical = new FieldEngine();
    for (const effect of effects) canonical.replay(effect.bytes);
    return {
      checkpoint,
      blob,
      chunks: chunks.length,
      bytes: bytes.buffer,
      last: effects.at(-1),
      canonical: {
        bytes: canonical.snapshot()?.buffer,
        clock: new TextDecoder().decode(canonical.exportClock()),
      },
    };
  });
}

/** A deterministic interleaving of each author's groups, each author's own order kept. */
function interleave(lengths: readonly number[], seed: number): number[] {
  const left = [...lengths];
  const order: number[] = [];
  let state = seed;
  while (left.some((count) => count > 0)) {
    state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
    const live = left.flatMap((count, index) => (count > 0 ? [index] : []));
    const pick = live[state % live.length] ?? 0;
    order.push(pick);
    left[pick] = (left[pick] ?? 0) - 1;
  }
  return order;
}

test.each([1, 2, 3])(
  "folded checkpoints equal the canonical replay of the log, delivery order %i",
  async (seed) => {
    const at: Address = { table: "documents", rowId: "documents:equal", field: "body" };
    const host = new Host();
    const authors = [
      new Author(at, "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a", "x".repeat(200)),
      new Author(at, "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b", "y".repeat(120)),
      new Author(at, "0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c", "z"),
    ];
    const order = interleave([500, 400, 300], seed);
    const blobs = new Set<string>();
    for (let start = 0; start < order.length; start += 16) {
      const effects: MergeEffect[] = [];
      for (const pick of order.slice(start, start + 16)) {
        const author = authors[pick];
        if (author === undefined) throw new Error("author missing");
        effects.push(await author.next());
      }
      if (start % 160 === 0) {
        // A re-offer carrying a group the field already holds beside one it does not.
        const [author] = authors;
        if (author === undefined) throw new Error("author missing");
        const held = author.frames.at(-1);
        const next = await author.next();
        const fresh = author.frames.at(-1);
        if (held === undefined || fresh === undefined) throw new Error("frames missing");
        effects.push(
          await author.effect(
            new Checkpoint([held, fresh]).encode().slice().buffer,
            `${next.effectId}:reoffer`,
          ),
        );
      }
      expect((await host.push(effects)).result.outcome).toBe("applied");
      await host.folds();
      blobs.add((await stored(host, at).catch(() => undefined))?.blob?._id ?? "");
    }
    // A tail short of a fold, then the fold that lands it.
    const [, , last] = authors;
    if (last === undefined) throw new Error("author missing");
    for (let index = 0; index < 8; index += 1) {
      expect((await host.push([await last.next()])).result.outcome).toBe("applied");
    }
    await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at), epoch: 0 });
    const folded = await stored(host, at);
    expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
    expect(folded.chunks).toBeGreaterThan(1);
    expect(new Uint8Array(folded.bytes)).toEqual(
      new Uint8Array(folded.canonical.bytes ?? new ArrayBuffer(0)),
    );
    expect(sha256Bytes(new Uint8Array(folded.bytes))).toBe(folded.checkpoint.hash);
    expect(folded.blob?.hash).toBe(folded.checkpoint.hash);
    expect(new TextDecoder().decode(folded.checkpoint.clock)).toBe(folded.canonical.clock);
    // Every fold after the first rewrote one blob in place.
    expect(blobs.size).toBeLessThanOrEqual(3);
  },
);

/**
 * What one push-path read costs against a field of `groups` groups, folded as scheduled. A merge
 * push and a revision's snapshot read the tail; materializing renders the value, which needs every
 * group's operations, and so decodes the field once.
 */
async function pushPath(groups: number) {
  const at: Address = { table: "documents", rowId: "documents:push", field: "body" };
  const host = new Host();
  const author = new Author(at);
  for (let placed = 0; placed < groups; placed += 16) {
    const effects = [];
    for (let index = 0; index < 16; index += 1) effects.push(await author.next());
    expect((await host.push(effects)).result.outcome).toBe("applied");
    await host.folds();
  }
  const decode = vi.spyOn(Frame, "decode");
  const counted = async <T>(run: () => Promise<{ cost: { bytesRead: number } } & T>) => {
    decode.mockClear();
    const sample = await run();
    return { bytesRead: sample.cost.bytesRead, decoded: decode.mock.calls.length };
  };
  const push = await counted(async () => await host.push([await author.next()]));
  const revision = await counted(() =>
    host.measure((ctx) =>
      ctx.runMutation(api.rev.create, { table: at.table, rowId: at.rowId, deleted: false }),
    ),
  );
  const materialize = await counted(() =>
    host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    ),
  );
  const { checkpoint } = await stored(host, at);
  return { groups, checkpointBytes: checkpoint.bytes, push, revision, materialize };
}

test("push-path reads decode the tail; only materializing decodes the field", async () => {
  const small = await pushPath(1_024);
  const large = await pushPath(4_096);
  console.log(JSON.stringify({ small, large }));
  for (const sample of [small, large]) {
    expect(sample.push.decoded).toBeLessThanOrEqual(2 * FOLD_EVERY_HEIGHT);
    expect(sample.revision.decoded).toBeLessThanOrEqual(2 * FOLD_EVERY_HEIGHT);
    // A revision's output is the field's whole checkpoint; it reads that once and the tail.
    expect(sample.revision.bytesRead).toBeLessThanOrEqual(2 * sample.checkpointBytes + 64 * 1024);
    expect(sample.materialize.decoded).toBeLessThanOrEqual(sample.groups + 2 * FOLD_EVERY_HEIGHT);
  }
  expect(large.push.bytesRead).toBeLessThanOrEqual(small.push.bytesRead + 4 * 1024);
});

test("a group pushed before its dependency is deferred across a fold, then folds canonically", async () => {
  const at: Address = { table: "documents", rowId: "documents:pending", field: "body" };
  const host = new Host();
  const author = new Author(at);
  const other = new Author(at, "0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0d");
  for (let index = 0; index < 31; index += 1) {
    expect((await host.push([await author.next()])).result.outcome).toBe("applied");
  }
  const late = await author.next();
  const pending = await author.next();
  await expect(host.push([pending])).rejects.toThrow(/EMBEDDED_REBASE|causal history/);
  for (let index = 0; index < 8; index += 1) {
    expect((await host.push([await other.next()])).result.outcome).toBe("applied");
  }
  await host.folds();
  await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at), epoch: 0 });
  const cut = await stored(host, at);
  expect(new Uint8Array(cut.bytes)).toEqual(
    new Uint8Array(cut.canonical.bytes ?? new ArrayBuffer(0)),
  );
  expect(JSON.parse(new TextDecoder().decode(cut.checkpoint.clock)).withheld).toEqual([]);
  expect((await host.push([late])).result.outcome).toBe("applied");
  expect((await host.push([pending])).result.outcome).toBe("applied");
  for (let index = 0; index < 4; index += 1) {
    expect((await host.push([await other.next()])).result.outcome).toBe("applied");
  }
  await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at), epoch: 0 });
  const folded = await stored(host, at);
  expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
  expect(new Uint8Array(folded.bytes)).toEqual(
    new Uint8Array(folded.canonical.bytes ?? new ArrayBuffer(0)),
  );
  expect(new TextDecoder().decode(folded.checkpoint.clock)).toBe(folded.canonical.clock);
  // A fresh process restores the stored checkpoint to the same field.
  const restored = new FieldEngine();
  restored.importCheckpoint(folded.bytes, folded.checkpoint.clock);
  expect(new Uint8Array(restored.snapshot() ?? new ArrayBuffer(0))).toEqual(
    new Uint8Array(folded.bytes),
  );
  expect(new TextDecoder().decode(restored.exportClock())).toBe(folded.canonical.clock);
});
