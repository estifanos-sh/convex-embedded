import { afterEach, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { WIRE_BLOB_CHUNK_BYTES } from "../../src/contract/generated";
import { Clock } from "../../src/merge/clock";
import { Checkpoint, Frame } from "../../src/merge/frame";
import { unhex } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { finalLineage, hostedOf } from "../testkit/merge/lineage";
import { placement } from "../testkit/merge/placement";
import { bytesHash } from "../../src/lib/hash";
import { Blobs } from "../../src/component/blob";
import { sha256Bytes } from "../../src/lib/sha";
import { Arena } from "../../src/component/merge/arena";
import { LEAF_BYTES } from "../../src/component/merge/tree";

const FOLD_EVERY_HEIGHT = 32;
type MutationRun = Parameters<Parameters<Host["convex"]["run"]>[0]>[0];
// A decade apart, so a cost that grows with the history shows tenfold. 16k groups adds over a
// minute to the lane (80 s against 4096's 19 s), so it runs beside 100k on demand.
const sizes = [
  512,
  5_120,
  ...(process.env.EMBEDDED_FOLD_COST_LARGE === "1" ? [16_384] : []),
  ...(process.env.EMBEDDED_FOLD_COST_100K === "1" ? [100_000] : []),
];
vi.setConfig({ testTimeout: 1_800_000 });
afterEach(() => vi.restoreAllMocks());

/** One device assigning a map key per group, as the product fold cost bench authors it. */
class Author {
  readonly #actor: Uint8Array;
  #clock: Clock | undefined;
  readonly frames: Frame[] = [];
  #counter = 0n;

  constructor(
    readonly at: Address,
    readonly actorId = "07070707070707070707070707070707",
    readonly value = "v",
    readonly epoch = 0n,
    /** How many keys it writes in turn: a field projects into its row, at most 1024 keys. */
    readonly keys = 1_000n,
  ) {
    this.#actor = unhex(actorId);
  }

  async next(value = this.value): Promise<MergeEffect> {
    const groupId = new Uint8Array(24);
    groupId.set(this.#actor);
    new DataView(groupId.buffer).setBigUint64(16, this.#counter, false);
    const lineage = await finalLineage(this.at.table, this.at.rowId, this.at.field);
    const clock = (this.#clock ??= new Clock(this.epoch, lineage));
    const frame = new Frame(
      {
        groupId,
        epoch: this.epoch,
        authorContextRoot: unhex(clock.root),
        lineage,
        authorContext: clock.context.leaves,
      },
      [
        {
          type: "mapAssign",
          address: null,
          key: new TextEncoder().encode(`key-${this.#counter % this.keys}`),
          value: { kind: "string", value },
        },
      ],
    );
    clock.advance(frame.group, frame.root, frame.witness);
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
    let widest = { bytesRead: 0, decoded: 0, pages: 0, pageBytes: 0 };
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
      const arena = read.result?.arena;
      if (arena !== undefined && "finding" in arena) throw new Error(arena.finding);
      const pages = arena !== undefined && "root" in arena ? arena.pages : [];
      widest = {
        bytesRead: Math.max(widest.bytesRead, read.cost.bytesRead),
        decoded: Math.max(widest.decoded, decode.mock.calls.length),
        pages: Math.max(widest.pages, pages.length),
        pageBytes: Math.max(
          widest.pageBytes,
          pages.reduce((total, page) => total + page.bytes.byteLength, 0),
        ),
      };
      await host.folds();
    }
    console.log(JSON.stringify({ groups, folds, bytesRead, decoded, widest }));
    expect(widest.decoded).toBeLessThanOrEqual(2 * FOLD_EVERY_HEIGHT);
    // The arena rewrites at most one leaf per touched key in each tree, its two directories and
    // the causal page: a fold's arena work is bounded by its tail, not by the history.
    const leaves = 2 * 2 * FOLD_EVERY_HEIGHT;
    expect(widest.pages).toBeLessThanOrEqual(leaves + 3);
    expect(widest.pageBytes).toBeLessThanOrEqual(leaves * LEAF_BYTES + 128 * 1024);
    expect(decoded).toBeLessThanOrEqual(2 * groups);
    // One blob chunk, the tail, the directories, and the leaves the tail touches.
    const bound = WIRE_BLOB_CHUNK_BYTES + 256 * 1024 + leaves * LEAF_BYTES;
    expect(widest.bytesRead).toBeLessThanOrEqual(bound);
    expect(bytesRead).toBeLessThanOrEqual(folds * bound);
  },
);

/** The field's newest checkpoint as stored, and the canonical replay of its whole log. */
async function stored(host: Host, at: Address, epoch = 0) {
  const fieldId = await host.fieldId(at);
  const arena = await host.arena(at, epoch);
  const held = await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", epoch),
      )
      .order("desc")
      .take(1);
    if (checkpoint === undefined) throw new Error("checkpoint missing");
    const blob = await ctx.db.get("blobs", checkpoint.blobId);
    const chunks = (await new Blobs(ctx).chunks(checkpoint.blobId, 64)) ?? [];
    const bytes = new Uint8Array(
      chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0),
    );
    let offset = 0;
    let pages = true;
    for (const chunk of chunks) {
      pages &&= sha256Bytes(new Uint8Array(chunk.bytes)) === chunk.hash;
      bytes.set(new Uint8Array(chunk.bytes), offset);
      offset += chunk.bytes.byteLength;
    }
    const effects = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", epoch),
      )
      .collect();
    const canonical = hostedOf(
      effects.map((effect) => effect.bytes),
      BigInt(epoch),
    );
    for (const effect of effects) canonical.replay(effect.bytes);
    return {
      checkpoint,
      blob,
      chunks: chunks.length,
      pages,
      bytes: bytes.buffer,
      last: effects.at(-1),
      canonical: {
        bytes: canonical.snapshot()?.buffer,
        clock: new TextDecoder().decode(canonical.exportClock()),
        table: canonical.materialized("doc").table,
      },
    };
  });
  return { ...held, arena };
}

/** The blob the field's newest checkpoint names, or `""` before its first fold. */
async function blobOf(host: Host, at: Address): Promise<string> {
  const fieldId = await host.fieldId(at);
  return await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    return checkpoint?.blobId ?? "";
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
      blobs.add(await blobOf(host, at));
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
    expect(folded.pages).toBe(true);
    expect(new Uint8Array(folded.bytes)).toEqual(
      new Uint8Array(folded.canonical.bytes ?? new ArrayBuffer(0)),
    );
    expect(sha256Bytes(new Uint8Array(folded.bytes))).toBe(folded.checkpoint.hash);
    expect(folded.blob?.hash).toBe(folded.checkpoint.hash);
    expect(new TextDecoder().decode(folded.checkpoint.clock)).toBe(folded.canonical.clock);
    // The arena: named by the checkpoint, counting exactly the canonical history's groups.
    const expected = placement(authors.flatMap((author) => author.frames));
    expect(folded.arena.root).toMatchObject({ count: expected.length });
    // The values index reads as State materializes the field.
    expect(folded.arena.values).toEqual(folded.canonical.table);
    // Rewritten in place: the field holds only the pages its arena names.
    expect(folded.arena.pages).toBe(folded.arena.live);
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
  const samples = [];
  for (const groups of sizes) samples.push(await pushPath(groups));
  console.log(JSON.stringify(samples));
  for (const sample of samples) {
    expect(sample.push.decoded).toBeLessThanOrEqual(2 * FOLD_EVERY_HEIGHT);
    expect(sample.revision.decoded).toBeLessThanOrEqual(2 * FOLD_EVERY_HEIGHT);
    // A revision's output is the field's whole checkpoint; it reads that once and the tail.
    expect(sample.revision.bytesRead).toBeLessThanOrEqual(2 * sample.checkpointBytes + 64 * 1024);
    expect(sample.materialize.decoded).toBeLessThanOrEqual(sample.groups + 2 * FOLD_EVERY_HEIGHT);
  }
  const [small] = samples;
  for (const sample of samples) {
    expect(sample.push.bytesRead).toBeLessThanOrEqual((small?.push.bytesRead ?? 0) + 4 * 1024);
  }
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
  const restored = hostedOf([folded.bytes]);
  restored.importCheckpoint(folded.bytes, folded.checkpoint.clock);
  expect(new Uint8Array(restored.snapshot() ?? new ArrayBuffer(0))).toEqual(
    new Uint8Array(folded.bytes),
  );
  expect(new TextDecoder().decode(restored.exportClock())).toBe(folded.canonical.clock);
});

/** Two chunks of checkpoint and a tail due to fold, then each stored index or page corrupted in turn. */
test("a fold refuses a corrupt page or index; one it cannot see fails the published digest", async () => {
  const at: Address = { table: "documents", rowId: "documents:corrupt", field: "body" };
  const host = new Host();
  const author = new Author(at, "0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e", "x".repeat(400));
  for (let placed = 0; placed < 640; placed += 16) {
    const effects = [];
    for (let index = 0; index < 16; index += 1) effects.push(await author.next());
    expect((await host.push(effects)).result.outcome).toBe("applied");
    await host.folds();
  }
  for (let index = 0; index < 8; index += 1) {
    expect((await host.push([await author.next()])).result.outcome).toBe("applied");
  }
  const fieldId = await host.fieldId(at);
  const base = await stored(host, at);
  expect(base.chunks).toBeGreaterThan(1);
  const fold = () => host.convex.action(internal.protocol.fold, { fieldId, epoch: 0 });
  const flip = (bytes: ArrayBuffer, at = 0) => {
    const out = new Uint8Array(bytes.slice(0));
    out[at] = (out[at] ?? 0) ^ 1;
    return out.buffer;
  };

  const chunk = async (ordinal: number) =>
    await host.convex.run(async (ctx) => {
      const row = await ctx.db
        .query("chunks")
        .withIndex("by_blobid_and_ordinal", (q) =>
          q.eq("blobId", base.checkpoint.blobId).eq("ordinal", ordinal),
        )
        .unique();
      if (row === null) throw new Error("chunk missing");
      return row;
    });
  const last = await chunk(base.chunks - 1);
  const group = await host.convex.run(async (ctx) => {
    const row = await ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q
          .eq("fieldId", fieldId)
          .eq("epoch", 0)
          .gt("appendCursor", base.checkpoint.throughCursor ?? 0n),
      )
      .first();
    if (row === null) throw new Error("group missing");
    return row;
  });
  const cases: Array<
    [string, (ctx: MutationRun) => Promise<void>, (ctx: MutationRun) => Promise<void>, RegExp]
  > = [
    [
      "the last page",
      (ctx) => ctx.db.patch("chunks", last._id, { bytes: flip(last.bytes, 5) }),
      (ctx) => ctx.db.patch("chunks", last._id, { bytes: last.bytes }),
      /does not match its digest/,
    ],
    [
      "the digest state",
      (ctx) =>
        ctx.db.patch("blobs", base.checkpoint.blobId, {
          state: flip(base.blob?.state ?? new ArrayBuffer(32)),
        }),
      (ctx) =>
        ctx.db.patch("blobs", base.checkpoint.blobId, {
          state: base.blob?.state ?? new ArrayBuffer(32),
        }),
      /does not match its digest/,
    ],
    [
      "the clock",
      (ctx) =>
        ctx.db.patch("checkpoints", base.checkpoint._id, {
          clock: new TextEncoder()
            .encode(
              new TextDecoder()
                .decode(base.checkpoint.clock)
                .replace(/"(\d+)"\]/, (_, n: string) => `"${BigInt(n) + 1n}"]`),
            )
            .slice().buffer,
        }),
      (ctx) => ctx.db.patch("checkpoints", base.checkpoint._id, { clock: base.checkpoint.clock }),
      /clock is malformed/,
    ],
    [
      "a group's effect",
      (ctx) => ctx.db.patch("groups", group._id, { effectId: "another" }),
      (ctx) => ctx.db.patch("groups", group._id, { effectId: group.effectId }),
      /index|log/,
    ],
    [
      "a group's row",
      (ctx) => ctx.db.delete("groups", group._id),
      async (ctx) => {
        const { _id, _creationTime, ...row } = group;
        void _id;
        void _creationTime;
        await ctx.db.insert("groups", row);
      },
      /index|log/,
    ],
  ];
  for (const [name, corrupt, repair, message] of cases) {
    await host.convex.run(async (ctx) => await corrupt(ctx));
    await expect(fold(), name).rejects.toThrow(message);
    await host.convex.run(async (ctx) => await repair(ctx));
  }
  // An earlier page the fold never reads: the fold extends it, and the digest it publishes, the one
  // every replica checks its bytes against, no longer matches them; a revision refuses it outright.
  const early = await chunk(0);
  await host.convex.run(
    async (ctx) => await ctx.db.patch("chunks", early._id, { bytes: flip(early.bytes, 9) }),
  );
  await expect(
    host.convex.mutation(api.rev.create, { table: at.table, rowId: at.rowId, deleted: false }),
  ).rejects.toThrow(/does not match its digest/);
  await fold();
  const folded = await stored(host, at);
  expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
  expect(sha256Bytes(new Uint8Array(folded.bytes))).not.toBe(folded.checkpoint.hash);
  expect(folded.pages).toBe(false);
  await host.convex.run(
    async (ctx) => await ctx.db.patch("chunks", early._id, { bytes: early.bytes }),
  );
  const repaired = await stored(host, at);
  expect(new Uint8Array(repaired.bytes)).toEqual(
    new Uint8Array(repaired.canonical.bytes ?? new ArrayBuffer(0)),
  );
  expect(sha256Bytes(new Uint8Array(repaired.bytes))).toBe(repaired.checkpoint.hash);
  expect(repaired.pages).toBe(true);
});

test("a blob stored without its digest state has it derived once by the fold that extends it", async () => {
  const at: Address = { table: "documents", rowId: "documents:stateless", field: "body" };
  const host = new Host();
  const author = new Author(at, "0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f", "x".repeat(400));
  for (let placed = 0; placed < 640; placed += 16) {
    const effects = [];
    for (let index = 0; index < 16; index += 1) effects.push(await author.next());
    expect((await host.push(effects)).result.outcome).toBe("applied");
    await host.folds();
  }
  for (let index = 0; index < 8; index += 1) {
    expect((await host.push([await author.next()])).result.outcome).toBe("applied");
  }
  const fieldId = await host.fieldId(at);
  const base = await stored(host, at);
  expect(base.chunks).toBeGreaterThan(1);
  const fold = () => host.convex.action(internal.protocol.fold, { fieldId, epoch: 0 });
  const early = await host.convex.run(async (ctx) => {
    await ctx.db.patch("blobs", base.checkpoint.blobId, { state: undefined });
    const row = await ctx.db
      .query("chunks")
      .withIndex("by_blobid_and_ordinal", (q) =>
        q.eq("blobId", base.checkpoint.blobId).eq("ordinal", 0),
      )
      .unique();
    if (row === null) throw new Error("chunk missing");
    const bytes = new Uint8Array(row.bytes.slice(0));
    bytes[9] = (bytes[9] ?? 0) ^ 1;
    await ctx.db.patch("chunks", row._id, { bytes: bytes.buffer });
    return row;
  });
  // A state derived from a corrupt page does not resume to the published digest.
  await expect(fold()).rejects.toThrow(/does not match its digest/);
  await host.convex.run(
    async (ctx) => await ctx.db.patch("chunks", early._id, { bytes: early.bytes }),
  );
  await fold();
  const folded = await stored(host, at);
  expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
  expect(new Uint8Array(folded.bytes)).toEqual(
    new Uint8Array(folded.canonical.bytes ?? new ArrayBuffer(0)),
  );
  expect(sha256Bytes(new Uint8Array(folded.bytes))).toBe(folded.checkpoint.hash);
  expect(folded.blob?.state).toBeInstanceOf(ArrayBuffer);
  expect(folded.pages).toBe(true);
});

test("an arena is rebuilt where it is missing, and a corrupt page is a finding the rebuild repairs", async () => {
  const at: Address = { table: "documents", rowId: "documents:arena", field: "body" };
  const host = new Host();
  const authors = [
    new Author(at, "1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a"),
    new Author(at, "1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b"),
  ];
  const grow = async (count: number) => {
    for (let index = 0; index < count; index += 1) {
      const author = authors[index % 2];
      if (author === undefined) throw new Error("author missing");
      expect((await host.push([await author.next()])).result.outcome).toBe("applied");
    }
  };
  const fold = async () =>
    await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at), epoch: 0 });
  const canonical = () => ({
    count: placement(authors.flatMap((author) => author.frames)).length,
  });
  await grow(96);
  await fold();
  let folded = await stored(host, at);
  expect(folded.arena.root).toMatchObject(canonical());

  // A checkpoint without an arena (a restore's, or one whose arena was lost) has its next fold
  // schedule a rebuild, which publishes onto the checkpoint it catches up with.
  await host.convex.run(async (ctx) => {
    await ctx.db.patch("checkpoints", folded.checkpoint._id, { arena: undefined });
  });
  await grow(8);
  await fold();
  expect((await stored(host, at)).arena.root).toBeUndefined();
  await host.folds();
  folded = await stored(host, at);
  expect(folded.arena.root).toMatchObject(canonical());
  expect(folded.arena.values).toEqual(folded.canonical.table);
  expect(await host.failed()).toEqual([]);

  // A corrupt leaf on the next fold's path is a finding: recorded, never trusted, and the fold's
  // history checkpoint is unaffected; the rebuild it schedules repairs the arena.
  await host.convex.run(async (ctx) => {
    const root = folded.arena.root;
    if (root === undefined || "finding" in root) throw new Error("arena missing");
    const pages = await ctx.db
      .query("arenaPages")
      .withIndex("by_fieldid_and_build_and_tree_and_position", (q) =>
        q.eq("fieldId", folded.checkpoint.fieldId).eq("build", root.build).eq("tree", "values"),
      )
      .collect();
    for (const page of pages) {
      const bytes = new Uint8Array(page.bytes.slice(0));
      bytes[3] = (bytes[3] ?? 0) ^ 1;
      await ctx.db.patch("arenaPages", page._id, { bytes: bytes.buffer });
    }
  });
  await grow(8);
  await fold();
  folded = await stored(host, at);
  expect(folded.arena.root).toMatchObject({ finding: expect.stringMatching(/corrupt/) });
  expect(new Uint8Array(folded.bytes)).toEqual(
    new Uint8Array(folded.canonical.bytes ?? new ArrayBuffer(0)),
  );
  await host.folds();
  folded = await stored(host, at);
  expect(folded.arena.root).toMatchObject(canonical());
  await grow(8);
  await fold();
  folded = await stored(host, at);
  expect(folded.arena.root).toMatchObject(canonical());
  // Collection takes every build but the live one.
  await host.folds();
  expect((await stored(host, at)).arena.pages).toBe(folded.arena.live);
});

test("a restore opens an epoch whose arena is rebuilt; collection takes the old epoch's", async () => {
  const at: Address = { table: "documents", rowId: "documents:restored", field: "body" };
  const host = new Host();
  const authors = [
    new Author(at, "2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a"),
    new Author(at, "2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b"),
  ];
  const grow = async (count: number, from: readonly Author[]) => {
    for (let index = 0; index < count; index += 1) {
      const author = from[index % from.length];
      if (author === undefined) throw new Error("author missing");
      expect((await host.push([await author.next()])).result.outcome).toBe("applied");
    }
  };
  const fold = async (epoch: number) =>
    await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at), epoch });
  await grow(64, authors);
  await fold(0);
  const revision = await host.convex.mutation(api.rev.create, {
    table: at.table,
    rowId: at.rowId,
    deleted: false,
  });
  await grow(8, authors);
  await fold(0);
  const before = await stored(host, at);
  expect(before.arena.root).toMatchObject({ build: "0" });
  await host.convex.mutation(api.rev.restore, {
    table: at.table,
    rowId: at.rowId,
    revId: revision.revId,
  });
  const opened = await stored(host, at, 1);
  expect(opened.arena.root).toBeUndefined();
  const restored = Checkpoint.decode(new Uint8Array(opened.bytes)).frames;
  expect(restored.every((frame) => frame.epoch === 1n)).toBe(true);

  const later = new Author(at, "2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c", "w", 1n);
  await grow(8, [later]);
  await fold(1);
  await host.folds();
  expect(await host.failed()).toEqual([]);
  const folded = await stored(host, at, 1);
  expect(folded.arena.root).toMatchObject({
    count: placement([...restored, ...later.frames]).length,
  });
  const all = new Checkpoint([...restored, ...later.frames]).encode().slice().buffer;
  const engine = hostedOf([all], 1n);
  engine.import(all);
  expect(folded.arena.values).toEqual(engine.materialized("doc").table);

  // The epoch-0 arena is dead: collection deletes its pages in bounded steps, then finds nothing
  // more, and the live arena is untouched.
  const fieldId = await host.fieldId(at);
  const collect = () =>
    host.convex.run(async (ctx) => {
      const field = await ctx.db.get("fields", fieldId);
      if (field === null) throw new Error("field missing");
      return await new Arena(ctx).collect(field, folded.checkpoint, 4);
    });
  let total = 0;
  for (let step = await collect(); ; step = await collect()) {
    total += step.deleted;
    expect(step.deleted).toBeLessThanOrEqual(4);
    if (step.isDone) break;
  }
  expect(total).toBe(folded.arena.pages - folded.arena.live);
  expect(await collect()).toEqual({ deleted: 0, isDone: true });
  const after = await stored(host, at, 1);
  expect(after.arena.root).toEqual(folded.arena.root);
  expect(after.arena.pages).toBe(folded.arena.live);
});

test("a fold keeps an operation past one entry in pieces, writing what it folds", async () => {
  const keep = async (keys: number) => {
    const at: Address = { table: "documents", rowId: "documents:keep", field: "body" };
    const host = new Host();
    const author = new Author(at, "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a", "x".repeat(400));
    for (let placed = 0; placed < keys; placed += 16) {
      const effects = [];
      for (let index = 0; index < 16; index += 1) effects.push(await author.next());
      expect((await host.push(effects)).result.outcome).toBe("applied");
      await host.folds();
    }
    // An operation past what one values entry keeps inline.
    expect((await host.push([await author.next("y".repeat(140_000))])).result.outcome).toBe(
      "applied",
    );
    for (let index = 0; index < 4; index += 1) {
      expect((await host.push([await author.next()])).result.outcome).toBe("applied");
    }
    const executions = await host.fold(at);
    expect(executions.length).toBeGreaterThan(0);
    expect((await host.arena(at)).root).toHaveProperty("values");
    return Math.max(...executions.map(({ write }) => write.documentsWritten));
  };
  const small = await keep(96);
  const large = await keep(960);
  console.log(JSON.stringify({ small, large }));
  expect(large).toBeLessThanOrEqual(small + 8);
});

test("a fold extending a checkpoint a snapshot shares writes what it changes, and both still read whole", async () => {
  const shared = async (groups: number) => {
    const at: Address = { table: "documents", rowId: "documents:shared", field: "body" };
    const host = new Host();
    const author = new Author(at, "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b", "x".repeat(400));
    for (let placed = 0; placed < groups; placed += 16) {
      const effects = [];
      for (let index = 0; index < 16; index += 1) effects.push(await author.next());
      expect((await host.push(effects)).result.outcome).toBe("applied");
      await host.folds();
    }
    const before = await stored(host, at);
    const revision = await host.convex.mutation(api.rev.create, {
      table: at.table,
      rowId: at.rowId,
      deleted: false,
    });
    const snapshot = await host.convex.run(async (ctx) =>
      ctx.db
        .query("snapshots")
        .withIndex("by_revid", (q) => q.eq("revId", revision.revId))
        .unique(),
    );
    expect(snapshot?.blobId).toBe(before.checkpoint.blobId);
    for (let placed = 0; placed < 32; placed += 16) {
      const effects = [];
      for (let index = 0; index < 16; index += 1) effects.push(await author.next());
      expect((await host.push(effects)).result.outcome).toBe("applied");
    }
    const [execution] = await host.fold(at);
    if (execution === undefined) throw new Error("no fold was due");
    const after = await stored(host, at);
    expect(after.pages).toBe(true);
    expect(new Uint8Array(after.bytes)).toEqual(
      new Uint8Array(after.canonical.bytes ?? new ArrayBuffer(0)),
    );
    expect(sha256Bytes(new Uint8Array(after.bytes))).toBe(after.checkpoint.hash);
    const kept = await host.convex.run(async (ctx) =>
      new Blobs(ctx).read(snapshot?.blobId ?? before.checkpoint.blobId),
    );
    expect(new Uint8Array(kept)).toEqual(new Uint8Array(before.bytes));
    return { chunks: before.chunks, written: execution.write.bytesWritten };
  };
  const small = await shared(512);
  const large = await shared(5_120);
  console.log(JSON.stringify({ small, large }));
  // A decade of groups is several times the chunks: the smaller checkpoint's last one is partial.
  expect(large.chunks).toBeGreaterThanOrEqual(5 * small.chunks);
  expect(large.written).toBeLessThanOrEqual(small.written + WIRE_BLOB_CHUNK_BYTES);
});

/**
 * Every structure a folded field's arena keeps costs the state it holds, never its history: two
 * writers overwriting the same eight keys ten times as often fold to the same values, order and
 * root pages, of the same bytes. Counted at 1x and 10x of the history at a fixed state.
 */
test("a folded arena keeps the state, flat at 1x and 10x the history behind it", async () => {
  const kept = async (groups: number) => {
    const at: Address = { table: "documents", rowId: "documents:kept", field: "body" };
    const host = new Host();
    const authors = [
      new Author(at, "07070707070707070707070707070707", "v", 0n, 8n),
      new Author(at, "08080808080808080808080808080808", "w", 0n, 8n),
    ];
    for (let group = 0; group < groups; group += 1) {
      const author = authors[group % 2];
      if (author === undefined) throw new Error("author missing");
      expect((await host.push([await author.next()])).result.outcome).toBe("applied");
    }
    await host.fold(at);
    await host.folds();
    const { root } = await host.arena(at);
    if (root === undefined || !("build" in root)) throw new Error("the fold published no arena");
    return await host.convex.run(async (ctx) => {
      const fieldId = await host.fieldIdIn(ctx, at);
      const tree = async (name: "values" | "order" | "root") => {
        const pages = await ctx.db
          .query("arenaPages")
          .withIndex("by_fieldid_and_build_and_tree_and_position", (q) =>
            q.eq("fieldId", fieldId).eq("build", root.build).eq("tree", name),
          )
          .collect();
        return {
          pages: pages.length,
          bytes: pages.reduce((total, page) => total + page.bytes.byteLength, 0),
        };
      };
      return { values: await tree("values"), order: await tree("order"), root: await tree("root") };
    });
  };
  const base = await kept(64);
  const history = await kept(640);
  console.log(JSON.stringify({ base, history }));
  for (const name of ["values", "order", "root"] as const) {
    expect(history[name].pages, name).toBe(base[name].pages);
    expect(history[name].bytes, name).toBeLessThanOrEqual(base[name].bytes + 256);
  }
});
