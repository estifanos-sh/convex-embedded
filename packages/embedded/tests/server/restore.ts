import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { concat, hex, unhex } from "../../src/merge/identity";
import type { AuthoredOperation } from "../../src/merge/operation";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { groupId } from "../testkit/typist";

vi.setConfig({ testTimeout: 600_000 });

const body: Address = { table: "documents", rowId: "documents:restored", field: "body" };
const row = { table: body.table, rowId: body.rowId };

const RICH = { kind: "text", marks: true } as const;
const encoder = new TextEncoder();
const WRITERS = [unhex("ab".repeat(16)), unhex("cd".repeat(16))];

/** A scalar of the insertion `operation`, at `offset`. */
const scalar = (operation: Uint8Array, offset: number) =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));

/**
 * Device writers of one text, each group seeing everything placed before it, pushed as written:
 * the field's root text, or a document's block text (`seed` writes the block).
 */
class Writers {
  readonly #clock = new Clock(0n, new Uint8Array(32));
  readonly #counters = WRITERS.map(() => 0n);
  /** Every scalar written, in text order. */
  readonly scalars: Uint8Array[] = [];
  /** The text the writers edit: the root, or the block's. */
  #address: Uint8Array | null = null;

  constructor(
    private readonly host: Host,
    private readonly at: Address,
    private readonly kind: "text" | "doc",
  ) {}

  /**
   * One block of a document as the demo writes its body: a tree under `blocks` whose node is a
   * map with a `type` and a rich `content` text, which the writers then edit.
   */
  async seed() {
    await this.#push(0, (operation) => {
      const tree = operation(0);
      const block = operation(2);
      const content = operation(4);
      this.#address = content;
      return [
        { type: "containerCreate", kind: 6 },
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode("blocks"),
          value: { kind: "container", operationId: tree },
        },
        { type: "containerCreate", kind: 3 },
        {
          type: "treeInsert",
          address: tree,
          parent: null,
          after: null,
          value: { kind: "container", operationId: block },
        },
        { type: "containerCreate", kind: 5 },
        {
          type: "mapAssign",
          address: block,
          key: encoder.encode("content"),
          value: { kind: "container", operationId: content },
        },
        {
          type: "mapAssign",
          address: block,
          key: encoder.encode("type"),
          value: { kind: "string", value: "paragraph" },
        },
      ];
    });
  }

  async #push(
    writer: number,
    build: (operation: (ordinal: number) => Uint8Array) => AuthoredOperation[],
  ) {
    const actor = WRITERS[writer] ?? new Uint8Array(16);
    const counter = this.#counters[writer] ?? 0n;
    this.#counters[writer] = counter + 1n;
    const id = groupId(actor, counter);
    const frame = new Frame(
      {
        groupId: id,
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        witness: this.#clock.witness(hex(actor)),
      },
      build((ordinal) => concat(id, Uint8Array.of(0, ordinal))),
    );
    const placed = this.#clock.advance(frame.group, frame.root, frame.witness);
    if (placed === undefined || "refused" in placed) throw new Error("the group did not place");
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    await this.host.push([
      {
        effectId: `restore:${hex(actor)}:${counter}`,
        actorId: hex(actor),
        ...this.at,
        kind: this.kind,
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
    ]);
  }

  /** `writer` appends `text` at the end. */
  async insert(writer: number, text: string) {
    const after = this.scalars.at(-1) ?? null;
    let inserted: Uint8Array = new Uint8Array(0);
    await this.#push(writer, (operation) => {
      inserted = operation(0);
      return [{ type: "textInsert", address: this.#address, after, text: encoder.encode(text) }];
    });
    this.scalars.push(...Array.from(text, (_, offset) => scalar(inserted, offset)));
  }

  /** `writer` marks the scalars from `from` up to `to` with `key`. */
  async mark(writer: number, from: number, to: number, key: string) {
    const named = this.scalars.slice(from, Math.max(from + 1, to));
    if (named.length === 0) return;
    await this.#push(writer, () => [
      {
        type: "textMarkAssign",
        address: this.#address,
        scalarIds: named,
        key: encoder.encode(key),
        value: { kind: "boolean", value: true },
        affinity: 0b11,
      },
    ]);
  }
}

/** A document whose `blocks` tree holds maps with a `type` and a rich `content`. */
const DOCUMENT = {
  kind: "map",
  keys: {
    blocks: {
      kind: "tree",
      item: {
        kind: "map",
        keys: { type: { kind: "value" }, content: { kind: "text", marks: true } },
      },
    },
  },
} as const;

/** The field as a hosted read takes it, by `shape`, and as its folded history reads it. */
async function read(host: Host, at: Address, kind: "text" | "doc", shape: unknown) {
  const [viewed] = await host.convex.query(api.protocol.materialize, {
    rows: [{ table: at.table, rowId: at.rowId, fields: [at.field], shapes: { [at.field]: shape } }],
  });
  const folded = await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
    if (field === null) return undefined;
    return (await new Fields(ctx).fold(field)).engine.materialize(kind, shape);
  });
  return { viewed: viewed?.values[at.field], folded };
}

/** Drawn insertions and marks by two writers. */
async function written(tc: hegel.TestCase, writers: Writers) {
  const word = gs.text({ alphabet: "abc ", minSize: 1, maxSize: 4 });
  for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 6 })); step > 0; step -= 1) {
    const writer = tc.draw(gs.integers({ minValue: 0, maxValue: 1 }));
    if (tc.draw(gs.booleans()) && writers.scalars.length > 0) {
      const from = tc.draw(gs.integers({ minValue: 0, maxValue: writers.scalars.length - 1 }));
      const to = tc.draw(gs.integers({ minValue: from, maxValue: writers.scalars.length }));
      await writers.mark(writer, from, to, tc.draw(gs.sampledFrom(["b", "i"])));
    } else await writers.insert(writer, tc.draw(word));
  }
}

/**
 * The demo's restore at the component: a text written and marked by two devices — the field's
 * root, or a rich text in a document's block as the demo's body holds one — saved, written again,
 * and restored, which opens an epoch on a checkpoint without an arena that a rebuild then
 * derives. Every scheduled pass succeeds, the field reads through its arena exactly as its folded
 * history does before and after, and the restored one holds the saved text and marks, nothing
 * written after the savepoint.
 */
test("a restored text rebuilds its arena and reads as its restored history does", async () => {
  await hegel.testAsync(async (tc) => {
    const document = tc.draw(gs.booleans());
    const host = new Host();
    const kind = document ? "doc" : "text";
    const shape = document ? DOCUMENT : RICH;
    const writers = new Writers(host, body, kind);
    if (document) await writers.seed();
    await written(tc, writers);
    await host.folds();
    const saved = await read(host, body, kind, shape);
    expect(saved.viewed).toEqual(saved.folded);
    const { revId } = await host.convex.mutation(api.rev.create, { ...row, deleted: false });
    await writers.insert(0, "lost");
    await host.folds();
    const restored = await host.convex.mutation(api.rev.restore, { ...row, revId });
    expect(restored.status).toBe("active");
    await host.folds();
    expect(await host.failed()).toEqual([]);
    const after = await read(host, body, kind, shape);
    expect(after.folded).toEqual(saved.folded);
    expect(after.viewed).toEqual(after.folded);
  }, settings(30));
});

/**
 * `keys` keystrokes into a text by one device, each its own group, a savepoint, a restore, every
 * scheduled pass when `rebuilt`, then one more group a device authors on the restored field: what
 * admitting that group reads.
 */
async function restoredPush(keys: number, rebuilt: boolean, kind: "text" | "doc") {
  const host = new Host();
  const writers = new Writers(host, body, kind);
  if (kind === "doc") await writers.seed();
  for (let key = 0; key < keys; key += 1) await writers.insert(0, "k");
  await host.folds();
  const { revId } = await host.convex.mutation(api.rev.create, { ...row, deleted: false });
  await writers.insert(0, "lost");
  await host.folds();
  expect((await host.convex.mutation(api.rev.restore, { ...row, revId })).status).toBe("active");
  if (rebuilt) await host.folds();
  // Two devices author on the restored field as it stands; the second's push races the first's.
  const actors = [unhex("5a".repeat(16)), unhex("5b".repeat(16))];
  // Each anchors on the last character the restored text holds, an operation the restore placed;
  // in a document, each also writes the block's type, into a map the restore placed.
  const anchor = writers.scalars[keys - 1] ?? null;
  const block = concat(groupId(WRITERS[0] ?? new Uint8Array(16), 0n), Uint8Array.of(0, 2));
  const payloads = await host.convex.run(async (ctx) => {
    const field = await new Fields(ctx).read(body);
    if (field === null) throw new Error("the restore left no field");
    const engine = (await new Fields(ctx).fold(field)).engine;
    return actors.map(
      (actor) =>
        engine
          .authored(actor, [
            kind === "doc"
              ? {
                  type: "mapAssign",
                  address: block,
                  key: encoder.encode("type"),
                  value: { kind: "string", value: "heading" },
                }
              : { type: "textInsert", address: null, after: anchor, text: encoder.encode("x") },
          ])
          .bytes.slice().buffer,
    );
  });
  const costs = [];
  for (const [index, payload] of payloads.entries()) {
    const actor = actors[index] ?? new Uint8Array(16);
    const hash = await bytesHash(payload);
    const pushed = await host.push([
      {
        effectId: `restore:after:${index}`,
        actorId: hex(actor),
        ...body,
        kind,
        payload,
        hash,
        intent: { op: "merge", updateHash: hash },
      },
    ]);
    expect(pushed.result.outcome).toBe("applied");
    costs.push(pushed.cost);
  }
  return costs.at(-1) ?? costs[0];
}

/**
 * A group pushed onto a restored epoch is admitted from the rows it names, as on any epoch: the
 * documents and bytes its push reads do not grow with the history the restore carried, before
 * the restore's arena is rebuilt and after. Counted at 1x and 10x of that history.
 */
test("a push onto a restored epoch reads what it names, flat at 1x and 10x the restored history", async () => {
  for (const [kind, rebuilt] of [
    ["text", false],
    ["text", true],
    ["doc", false],
    ["doc", true],
  ] as const) {
    const base = await restoredPush(40, rebuilt, kind);
    const history = await restoredPush(400, rebuilt, kind);
    console.info(JSON.stringify({ kind, rebuilt, base, history }));
    expect(history.documentsRead, `documents, ${kind} rebuilt ${rebuilt}`).toBeLessThanOrEqual(
      base.documentsRead + 8,
    );
    expect(history.bytesRead, `bytes, ${kind} rebuilt ${rebuilt}`).toBeLessThanOrEqual(
      2 * base.bytesRead,
    );
  }
});
