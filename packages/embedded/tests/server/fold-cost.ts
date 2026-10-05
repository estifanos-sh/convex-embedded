import { afterEach, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { WIRE_BLOB_CHUNK_BYTES } from "../../src/contract/generated";
import { Clock, ClockTrie } from "../../src/merge/clock";
import { Checkpoint, Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { record } from "../../src/lib/record";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { finalLineage } from "../testkit/merge/lineage";
import { placement } from "../testkit/merge/placement";
import { bytesHash } from "../../src/lib/hash";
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
    const clock = (this.#clock ??= new Clock(lineage));
    const frame = new Frame(
      {
        groupId,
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
        ctx.runQuery(internal.protocol.foldRead, { fieldId }),
      );
      folds += 1;
      bytesRead += read.cost.bytesRead;
      decoded += decode.mock.calls.length;
      const pages = read.result?.arena.pages ?? [];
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

/** The summary of the clock trie whose leaves the engine's exported clock lists. */
function paged(clock: ArrayBuffer): Uint8Array {
  const parsed: unknown = JSON.parse(new TextDecoder().decode(clock));
  const leaves: unknown = record(parsed)?.["leaves"];
  if (!Array.isArray(leaves)) throw new Error("an exported clock lists its leaves");
  return ClockTrie.of(
    leaves.map((leaf: unknown) => {
      const [actor, counter, height]: unknown[] = Array.isArray(leaf) ? leaf : [];
      if (typeof actor !== "string" || typeof counter !== "string" || typeof height !== "string")
        throw new Error("an exported clock leaf is three strings");
      return { actor: unhex(actor), counter: BigInt(counter), height: BigInt(height) };
    }),
  ).summary;
}

/** The field's newest checkpoint as stored, and the canonical replay of its whole log. */
async function stored(host: Host, at: Address) {
  const fieldId = await host.fieldId(at);
  const arena = await host.arena(at);
  const held = await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
      .order("desc")
      .take(1);
    if (checkpoint === undefined) throw new Error("checkpoint missing");
    const last = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) => q.eq("fieldId", fieldId))
      .order("desc")
      .first();
    return { checkpoint, last: last ?? undefined };
  });
  const canonical = host.logged(fieldId);
  return {
    ...held,
    arena,
    canonical: {
      clock: hex(paged(canonical.exportClock())),
      table: canonical.materialized("doc").table,
    },
  };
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
    }
    // A tail short of a fold, then the fold that lands it.
    const [, , last] = authors;
    if (last === undefined) throw new Error("author missing");
    for (let index = 0; index < 8; index += 1) {
      expect((await host.push([await last.next()])).result.outcome).toBe("applied");
    }
    await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at) });
    const folded = await stored(host, at);
    expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
    expect(hex(new Uint8Array(folded.checkpoint.clock))).toBe(folded.canonical.clock);
    // The arena: named by the checkpoint, counting exactly the canonical history's groups.
    const expected = placement(authors.flatMap((author) => author.frames));
    expect(folded.arena.root).toMatchObject({ count: expected.length });
    // The values index reads as State materializes the field.
    expect(folded.arena.values).toEqual(folded.canonical.table);
    // Rewritten in place: the field holds only the pages its arena names.
    expect(folded.arena.pages).toBe(folded.arena.live);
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
  await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at) });
  const cut = await stored(host, at);
  expect(cut.arena.values).toEqual(cut.canonical.table);
  expect((await host.push([late])).result.outcome).toBe("applied");
  expect((await host.push([pending])).result.outcome).toBe("applied");
  for (let index = 0; index < 4; index += 1) {
    expect((await host.push([await other.next()])).result.outcome).toBe("applied");
  }
  await host.convex.action(internal.protocol.fold, { fieldId: await host.fieldId(at) });
  const folded = await stored(host, at);
  expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
  expect(folded.arena.values).toEqual(folded.canonical.table);
  expect(hex(new Uint8Array(folded.checkpoint.clock))).toBe(folded.canonical.clock);
});

/** A tail due to fold, then each stored clock or index corrupted in turn. */
test("a fold refuses a corrupt clock or index", async () => {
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
  const fold = () => host.convex.action(internal.protocol.fold, { fieldId });
  const group = await host.convex.run(async (ctx) => {
    const row = await ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_appendcursor", (q) =>
        q.eq("fieldId", fieldId).gt("appendCursor", base.checkpoint.throughCursor ?? 0n),
      )
      .first();
    if (row === null) throw new Error("group missing");
    return row;
  });
  const cases: Array<
    [string, (ctx: MutationRun) => Promise<void>, (ctx: MutationRun) => Promise<void>, RegExp]
  > = [
    [
      "the clock",
      (ctx) =>
        ctx.db.patch("checkpoints", base.checkpoint._id, {
          clock: (() => {
            const bytes = new Uint8Array(base.checkpoint.clock.slice(0));
            bytes[bytes.length - 1] = (bytes.at(-1) ?? 0) ^ 1;
            return bytes.buffer;
          })(),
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
  await fold();
  const folded = await stored(host, at);
  expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
  expect(folded.arena.values).toEqual(folded.canonical.table);
});

test("a corrupt arena page is a typed invariant, and the fold it stops writes nothing", async () => {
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
  await grow(96);
  await host.fold(at);
  const folded = await stored(host, at);
  expect(folded.arena.root).toMatchObject({
    count: placement(authors.flatMap((author) => author.frames)).length,
  });

  // Nothing rebuilds the arena from history: a corrupt leaf on the next fold's path stops that
  // fold with an invariant, and the field keeps the checkpoint and arena it stood on.
  await host.convex.run(async (ctx) => {
    const pages = await ctx.db
      .query("arenaPages")
      .withIndex("by_fieldid_and_tree_and_until_and_position", (q) =>
        q.eq("fieldId", folded.checkpoint.fieldId).eq("tree", "values").eq("until", undefined),
      )
      .collect();
    for (const page of pages) {
      const bytes = new Uint8Array(page.bytes.slice(0));
      bytes[3] = (bytes[3] ?? 0) ^ 1;
      await ctx.db.patch("arenaPages", page._id, { bytes: bytes.buffer });
    }
  });
  await grow(32);
  await expect(host.fold(at)).rejects.toMatchObject({ data: { code: "EMBEDDED_INVARIANT" } });
  const after = await host.convex.run(async (ctx) =>
    ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", folded.checkpoint.fieldId))
      .collect(),
  );
  expect(after.map(({ _id, arena }) => ({ _id, arena }))).toEqual([
    { _id: folded.checkpoint._id, arena: folded.checkpoint.arena },
  ]);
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
  // Eight more pages on the deeper tree's paths, each written as a new version beside the patch
  // that supersedes the one it replaces.
  expect(large).toBeLessThanOrEqual(small + 2 * 8);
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
      new Author(at, "07070707070707070707070707070707", "v", 8n),
      new Author(at, "08080808080808080808080808080808", "w", 8n),
    ];
    for (let group = 0; group < groups; group += 1) {
      const author = authors[group % 2];
      if (author === undefined) throw new Error("author missing");
      expect((await host.push([await author.next()])).result.outcome).toBe("applied");
    }
    await host.fold(at);
    await host.folds();
    const { root } = await host.arena(at);
    if (root === undefined) throw new Error("the fold published no arena");
    return await host.convex.run(async (ctx) => {
      const fieldId = await host.fieldIdIn(ctx, at);
      const tree = async (name: "values" | "order" | "root") => {
        const pages = await ctx.db
          .query("arenaPages")
          .withIndex("by_fieldid_and_tree_and_until_and_position", (q) =>
            q.eq("fieldId", fieldId).eq("tree", name).eq("until", undefined),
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
