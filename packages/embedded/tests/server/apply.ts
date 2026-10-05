import { afterEach, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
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

/**
 * What one push decodes, whatever the history: its own frames, each a few times over admission and
 * the apply, and never another group's.
 */
const DECODED = 64;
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

/**
 * Every push applies its groups to the arena in its own transaction: what it reads, decodes and
 * writes is bounded by its groups and the leaves they touch, never the history, at each size.
 */
test.each(sizes)(
  "a push at %i groups reads and decodes its own groups, never the history",
  async (groups) => {
    const at: Address = { table: "documents", rowId: "documents:fold", field: "body" };
    const host = new Host();
    const author = new Author(at);
    const decode = vi.spyOn(Frame, "decode");
    let widest = { bytesRead: 0, decoded: 0, documentsWritten: 0, bytesWritten: 0 };
    for (let placed = 0; placed < groups; placed += 16) {
      const effects = [];
      for (let index = 0; index < 16; index += 1) effects.push(await author.next());
      decode.mockClear();
      const pushed = await host.push(effects);
      expect(pushed.result.outcome).toBe("applied");
      widest = {
        bytesRead: Math.max(widest.bytesRead, pushed.cost.bytesRead),
        decoded: Math.max(widest.decoded, decode.mock.calls.length),
        documentsWritten: Math.max(widest.documentsWritten, pushed.cost.documentsWritten),
        bytesWritten: Math.max(widest.bytesWritten, pushed.cost.bytesWritten),
      };
    }
    console.log(JSON.stringify({ groups, widest }));
    expect(widest.decoded).toBeLessThanOrEqual(16 * DECODED);
    // A push rewrites at most one leaf per touched key in each tree, a version superseding each,
    // its two directories and the causal page: bounded by its groups, not by the history.
    const leaves = 2 * 2 * 16;
    expect(widest.documentsWritten).toBeLessThanOrEqual(2 * leaves + 64);
    expect(widest.bytesWritten).toBeLessThanOrEqual(2 * leaves * LEAF_BYTES + 256 * 1024);
    // One blob chunk, its groups, the directories, and the leaves they touch.
    expect(widest.bytesRead).toBeLessThanOrEqual(
      WIRE_BLOB_CHUNK_BYTES + 256 * 1024 + leaves * LEAF_BYTES,
    );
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
  "every push leaves the checkpoint equal to the canonical replay of the log, delivery order %i",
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
      await host.scheduled();
    }
    const [, , last] = authors;
    if (last === undefined) throw new Error("author missing");
    for (let index = 0; index < 8; index += 1) {
      expect((await host.push([await last.next()])).result.outcome).toBe("applied");
    }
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
 * What one push-path read costs against a field of `groups` groups. A merge push decodes its own
 * group and a revision's snapshot none past the checkpoint; materializing renders the value from
 * the arena, decoding no group's frame.
 */
async function pushPath(groups: number) {
  const at: Address = { table: "documents", rowId: "documents:push", field: "body" };
  const host = new Host();
  const author = new Author(at);
  for (let placed = 0; placed < groups; placed += 16) {
    const effects = [];
    for (let index = 0; index < 16; index += 1) effects.push(await author.next());
    expect((await host.push(effects)).result.outcome).toBe("applied");
    await host.scheduled();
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

test("push-path reads decode the groups they carry, never the field's", async () => {
  const samples = [];
  for (const groups of sizes) samples.push(await pushPath(groups));
  console.log(JSON.stringify(samples));
  for (const sample of samples) {
    expect(sample.push.decoded).toBeLessThanOrEqual(DECODED);
    expect(sample.revision.decoded).toBeLessThanOrEqual(DECODED);
    // A revision's output is the field's whole checkpoint; it reads that once.
    expect(sample.revision.bytesRead).toBeLessThanOrEqual(2 * sample.checkpointBytes + 64 * 1024);
    expect(sample.materialize.decoded).toBeLessThanOrEqual(DECODED);
  }
  const [small] = samples;
  for (const sample of samples) {
    expect(sample.push.bytesRead).toBeLessThanOrEqual((small?.push.bytesRead ?? 0) + 4 * 1024);
  }
});

test("a group pushed before its dependency is deferred, then applies canonically", async () => {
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
  await host.scheduled();
  const cut = await stored(host, at);
  expect(cut.arena.values).toEqual(cut.canonical.table);
  expect((await host.push([late])).result.outcome).toBe("applied");
  expect((await host.push([pending])).result.outcome).toBe("applied");
  for (let index = 0; index < 4; index += 1) {
    expect((await host.push([await other.next()])).result.outcome).toBe("applied");
  }
  const folded = await stored(host, at);
  expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
  expect(folded.arena.values).toEqual(folded.canonical.table);
  expect(hex(new Uint8Array(folded.checkpoint.clock))).toBe(folded.canonical.clock);
});

/** A push onto a field whose stored clock is corrupt is refused; repaired, it applies. */
test("a push refuses a corrupt clock", async () => {
  const at: Address = { table: "documents", rowId: "documents:corrupt", field: "body" };
  const host = new Host();
  const author = new Author(at, "0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e", "x".repeat(400));
  for (let placed = 0; placed < 640; placed += 16) {
    const effects = [];
    for (let index = 0; index < 16; index += 1) effects.push(await author.next());
    expect((await host.push(effects)).result.outcome).toBe("applied");
  }
  const base = await stored(host, at);
  const clock = (bytes: ArrayBuffer) =>
    host.convex.run(async (ctx: MutationRun) => {
      await ctx.db.patch("checkpoints", base.checkpoint._id, { clock: bytes });
    });
  const corrupt = new Uint8Array(base.checkpoint.clock.slice(0));
  corrupt[corrupt.length - 1] = (corrupt.at(-1) ?? 0) ^ 1;
  await clock(corrupt.buffer);
  const next = await author.next();
  await expect(host.push([next])).rejects.toThrow(/clock is malformed/);
  await clock(base.checkpoint.clock);
  expect((await host.push([next])).result.outcome).toBe("applied");
  const folded = await stored(host, at);
  expect(folded.checkpoint.throughCursor).toBe(folded.last?.appendCursor);
  expect(folded.arena.values).toEqual(folded.canonical.table);
});

test("a corrupt arena page is a typed invariant, and the push it stops writes nothing", async () => {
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
  const folded = await stored(host, at);
  expect(folded.arena.root).toMatchObject({
    count: placement(authors.flatMap((author) => author.frames)).length,
  });

  // Nothing rebuilds the arena from history: a corrupt leaf on the next push's path stops that
  // push with an invariant, and the field keeps the checkpoint and arena it stood on.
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
  const [author] = authors;
  if (author === undefined) throw new Error("author missing");
  await expect(host.push([await author.next()])).rejects.toMatchObject({
    data: { code: "EMBEDDED_INVARIANT" },
  });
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

test("a push keeps an operation past one entry in pieces, writing what it applies", async () => {
  const keep = async (keys: number) => {
    const at: Address = { table: "documents", rowId: "documents:keep", field: "body" };
    const host = new Host();
    const author = new Author(at, "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a", "x".repeat(400));
    for (let placed = 0; placed < keys; placed += 16) {
      const effects = [];
      for (let index = 0; index < 16; index += 1) effects.push(await author.next());
      expect((await host.push(effects)).result.outcome).toBe("applied");
      await host.scheduled();
    }
    // An operation past what one values entry keeps inline.
    const pushed = await host.push([await author.next("y".repeat(140_000))]);
    expect(pushed.result.outcome).toBe("applied");
    expect((await host.arena(at)).root).toHaveProperty("values");
    return pushed.cost.documentsWritten;
  };
  const small = await keep(96);
  const large = await keep(960);
  console.log(JSON.stringify({ small, large }));
  // Eight more pages on the deeper tree's paths, each written as a new version beside the patch
  // that supersedes the one it replaces.
  expect(large).toBeLessThanOrEqual(small + 2 * 8);
});

/**
 * Every structure a field's arena keeps costs the state it holds, never its history: two writers
 * overwriting the same eight keys ten times as often leave the same values, order and root pages,
 * of the same bytes. Counted at 1x and 10x of the history at a fixed state.
 */
test("an arena keeps the state, flat at 1x and 10x the history behind it", async () => {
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
    await host.scheduled();
    const { root } = await host.arena(at);
    if (root === undefined) throw new Error("no push published an arena");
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
