import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { Arena } from "../../src/component/merge/arena";
import { RANGES } from "../../src/component/merge/tree";
import { FOLD_OPERATIONS } from "../../src/component/merge/field";
import { Clock } from "../../src/merge/clock";
import { Frame, UNSCOPED_LINEAGE, Update } from "../../src/merge/frame";
import type { AuthoredOperation } from "../../src/merge/operation";
import type { MergeKind } from "../../src/component/merge/engine";
import { unhex } from "../../src/merge/identity";
import { bytesHash } from "../../src/lib/hash";
import { Host, type Address, type Cost, type MergeEffect } from "./hosted";
import { hostedOf } from "./merge/lineage";
import { settings } from "./merge/history";

export const BUCKETS = 64;
const OPS = 250;
export const encoder = new TextEncoder();
/**
 * The index ranges any one fold or rebuild execution may read, whatever the field holds: the
 * field, checkpoint, tail and blob reads, and each tree's leaves in at most `RANGES` a round (a
 * second round only to merge leaves a retraction emptied).
 */
const FLAT_RANGES = 4 * RANGES + 32;
/** Bytes one execution may read: its tail, a blob chunk, the directories and the touched leaves. */
const FLAT_BYTES = 8 * 1024 * 1024;
/** Where each container kind sits in the wire's kind table. */
export const KINDS = ["cell", "count", "set", "map", "sequence", "text", "tree"] as const;
export type Kind = (typeof KINDS)[number];

/** One device writing a field: groups of operations, each standing on everything it wrote. */
export class Writer {
  readonly #actor: Uint8Array;
  readonly #clock = new Clock(0n, UNSCOPED_LINEAGE);
  #counter = 0n;

  constructor(
    readonly at: Address,
    readonly kind: MergeKind,
    readonly actorId = "07070707070707070707070707070707",
  ) {
    this.#actor = unhex(actorId);
  }

  /** The identity the operation at `ordinal` of the next group takes. */
  id(ordinal: number): Uint8Array {
    const id = new Uint8Array(26);
    id.set(this.#actor);
    new DataView(id.buffer).setBigUint64(16, this.#counter, false);
    new DataView(id.buffer).setUint16(24, ordinal);
    return id;
  }

  async #effect(operations: readonly AuthoredOperation[]): Promise<MergeEffect> {
    const frame = new Frame(
      {
        groupId: this.id(0).subarray(0, 24),
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        authorContext: this.#clock.context.leaves,
      },
      operations,
    );
    this.#clock.advance(frame.group, frame.root, frame.witness);
    this.#counter += 1n;
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    return {
      effectId: `${this.at.rowId}/${this.at.field}:${this.actorId}:${this.#counter}`,
      actorId: this.actorId,
      ...this.at,
      kind: this.kind,
      payload,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
  }

  /** One group of the operations `build` authors against the identities it is handed. */
  async push(
    host: Host,
    build: (id: (ordinal: number) => Uint8Array) => AuthoredOperation[],
  ): Promise<void> {
    const effect = await this.#effect(build((ordinal) => this.id(ordinal)));
    expect((await host.push([effect])).result.outcome).toBe("applied");
  }
}

const scalarOf = (operation: Uint8Array): Uint8Array => {
  const scalar = new Uint8Array(28);
  scalar.set(operation);
  return scalar;
};

/**
 * A field holding `state` entries of one kind — past the projection's bounds only through nested
 * containers — and a drawn tail of edits to what it holds: `map` is a workflow board of bucket
 * maps, `cell` and `count` containers published in those buckets, `set`, `sequence` and `tree`
 * `BUCKETS` containers under the root, and `text` one chain of typed scalars.
 */
export class Workload {
  readonly writer: Writer;
  /** The containers the root publishes. */
  readonly containers: Uint8Array[] = [];
  /** Per container, what it holds that the tail edits: keys, members, elements, nodes, scalars. */
  readonly held: Uint8Array[][] = [];

  constructor(
    readonly at: Address,
    readonly kind: Kind,
  ) {
    this.writer = new Writer(at, kind === "text" ? "text" : "doc");
  }

  get #bucket(): Kind {
    return this.kind === "cell" || this.kind === "count" ? "map" : this.kind;
  }

  async open(host: Host): Promise<void> {
    if (this.kind === "text") {
      this.containers.push(new Uint8Array(0));
      this.held.push([]);
      return;
    }
    const kind = KINDS.indexOf(this.#bucket);
    await this.writer.push(host, (id) =>
      Array.from({ length: BUCKETS }, (_, index): AuthoredOperation[] => {
        const created = id(2 * index);
        this.containers.push(created);
        this.held.push([]);
        return [
          { type: "containerCreate", kind },
          {
            type: "mapAssign",
            address: null,
            key: encoder.encode(`b${index}`),
            value: { kind: "container", operationId: created },
          },
        ];
      }).flat(),
    );
  }

  #address(bucket: number): Uint8Array | null {
    return this.kind === "text" ? null : (this.containers[bucket] ?? null);
  }

  /** The operations that write item `item` into the field for the first time. */
  #write(item: number, id: (ordinal: number) => Uint8Array, at: number): AuthoredOperation[] {
    const bucket = this.kind === "text" ? 0 : item % BUCKETS;
    const address = this.#address(bucket);
    const held = this.held[bucket] ?? [];
    const last = held.at(-1) ?? null;
    switch (this.kind) {
      case "map":
        held.push(encoder.encode(`t${item}`));
        return [
          {
            type: "mapAssign",
            address,
            key: encoder.encode(`t${item}`),
            value: { kind: "string", value: "todo" },
          },
        ];
      case "cell":
      case "count": {
        const created = id(at);
        held.push(created);
        return [
          { type: "containerCreate", kind: KINDS.indexOf(this.kind) },
          {
            type: "mapAssign",
            address,
            key: encoder.encode(`t${item}`),
            value: { kind: "container", operationId: created },
          },
          this.kind === "cell"
            ? { type: "cellAssign", address: created, value: { kind: "string", value: "todo" } }
            : { type: "countAdd", address: created, delta: 1n },
        ];
      }
      case "set":
        held.push(encoder.encode(`m${item}`));
        return [{ type: "setAdd", address, value: { kind: "string", value: `m${item}` } }];
      case "sequence":
        held.push(id(at));
        return [
          { type: "sequenceInsert", address, after: last, value: { kind: "bigint", value: 1n } },
        ];
      case "tree":
        held.push(id(at));
        return [
          { type: "treeInsert", address, parent: null, after: last, value: { kind: "null" } },
        ];
      case "text":
        held.push(scalarOf(id(at)));
        return [{ type: "textInsert", address, after: last, text: encoder.encode("x") }];
    }
  }

  /** A field of `state` entries of this kind, pushed `OPS` operations a group. */
  async seed(host: Host, state: number): Promise<void> {
    await this.open(host);
    // A tree's projection holds half its entries: the rest are moves of the nodes it placed.
    const writes = this.kind === "tree" ? state / 2 : state;
    const per = this.kind === "cell" || this.kind === "count" ? 3 : 1;
    for (let start = 0; start < writes; start += Math.floor(OPS / per)) {
      const end = Math.min(writes, start + Math.floor(OPS / per));
      await this.writer.push(host, (id) =>
        Array.from({ length: end - start }, (_, index) =>
          this.#write(start + index, id, index * per),
        ).flat(),
      );
    }
    if (this.kind !== "tree") return;
    for (let start = 0; start < writes; start += OPS) {
      const end = Math.min(writes, start + OPS);
      await this.writer.push(host, () =>
        Array.from({ length: end - start }, (_, index) => {
          const bucket = (start + index) % BUCKETS;
          const nodes = this.held[bucket] ?? [];
          const node = nodes[Math.floor((start + index) / BUCKETS) % nodes.length];
          const after = nodes[(Math.floor((start + index) / BUCKETS) * 7 + 3) % nodes.length];
          if (node === undefined) throw new Error("a tree holds no node");
          return {
            type: "treeMove",
            address: this.containers[bucket] ?? null,
            nodeId: node,
            parent: null,
            after: after === node ? null : (after ?? null),
          };
        }),
      );
    }
  }

  /** One edit of what bucket `bucket` holds at `pick`, drawn by `choice`. */
  #edit(bucket: number, pick: number, choice: number, value: string): AuthoredOperation {
    const address = this.#address(bucket);
    const held = this.held[bucket] ?? [];
    const target = held[pick % held.length];
    const other = held[(pick * 31 + 17) % held.length];
    if (target === undefined || other === undefined) throw new Error("a bucket holds nothing");
    switch (this.kind) {
      case "map":
        return { type: "mapAssign", address, key: target, value: { kind: "string", value } };
      case "cell":
        return { type: "cellAssign", address: target, value: { kind: "string", value } };
      case "count":
        return { type: "countAdd", address: target, delta: BigInt(choice % 7) - 3n };
      case "set": {
        const member = { kind: "string", value: new TextDecoder().decode(target) } as const;
        return choice % 16 === 0
          ? { type: "setRetract", address, value: member }
          : { type: "setAdd", address, value: { kind: "string", value } };
      }
      case "sequence":
        return choice % 4 === 0
          ? { type: "sequenceRetract", address, elementId: target }
          : choice % 4 === 1 && target !== other
            ? { type: "sequenceMove", address, elementId: target, after: other }
            : { type: "sequenceInsert", address, after: target, value: { kind: "string", value } };
      case "tree":
        return choice % 4 === 0
          ? { type: "treeRetract", address, nodeId: target }
          : choice % 4 === 1 && target !== other
            ? { type: "treeMove", address, nodeId: target, parent: null, after: other }
            : {
                type: "treeInsert",
                address,
                parent: null,
                after: target,
                value: { kind: "string", value },
              };
      case "text":
        return choice % 64 === 0
          ? {
              type: "textMarkAssign",
              address,
              scalarIds: [target],
              key: encoder.encode("bold"),
              value: { kind: "boolean", value: true },
              affinity: choice % 4,
            }
          : choice % 4 === 1
            ? { type: "textRetract", address, scalarIds: [target] }
            : { type: "textInsert", address, after: target, text: encoder.encode(value) };
    }
  }

  /** A drawn tail of `tail` edits over `groups` groups, strided through what the field holds. */
  async tail(host: Host, tc: hegel.TestCase, tail: number, groups: number): Promise<void> {
    const stride = tc.draw(gs.integers({ minValue: 1, maxValue: 16_000 }));
    const offset = tc.draw(gs.integers({ minValue: 0, maxValue: 15_999 }));
    const value = tc.draw(gs.text({ minSize: 1, maxSize: 8 }));
    const per = Math.ceil(tail / groups);
    for (let start = 0; start < tail; start += per) {
      const count = Math.min(per, tail - start);
      const edits = new Map<string, AuthoredOperation>();
      for (let index = 0; index < count; index += 1) {
        const at = offset + (start + index) * stride;
        const bucket = this.kind === "text" ? 0 : at % BUCKETS;
        const edit = this.#edit(bucket, Math.floor(at / BUCKETS), at, value);
        // One group edits a slot once, as a device's group would.
        const slot = JSON.stringify(Object.values(edit).map((each) => String(each)));
        edits.set(slot, edit);
      }
      await this.writer.push(host, () => [...edits.values()]);
    }
  }
}

/** What the field's unfolded tail would spend of a fold's budget. */
export async function unfolded(host: Host, at: Address): Promise<number> {
  const fieldId = await host.fieldId(at);
  return await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    const tail = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
        const range = q.eq("fieldId", fieldId).eq("epoch", 0);
        const after = checkpoint?.throughCursor;
        return after === undefined ? range : range.gt("appendCursor", after);
      })
      .collect();
    return tail
      .flatMap((effect) => Update.decode(new Uint8Array(effect.bytes)).frames)
      .reduce((total, frame) => total + Arena.weight(frame), 0);
  });
}

/** Every execution stays flat in index ranges; the host refuses any past Convex's other limits. */
export function flat(executions: readonly Cost[]): void {
  for (const cost of executions) {
    expect(cost.queries).toBeLessThanOrEqual(FLAT_RANGES);
    expect(cost.bytesRead).toBeLessThanOrEqual(FLAT_BYTES);
    expect(cost.bytesWritten).toBeLessThanOrEqual(FLAT_BYTES);
  }
}

/** The arena the field's checkpoint names reads as the engine materializes the log it folded. */
export async function equivalent(host: Host, at: Address, kind: MergeKind = "doc"): Promise<void> {
  const arena = await host.arena(at);
  const fieldId = await host.fieldId(at);
  const effects = await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    const through = checkpoint?.throughCursor;
    if (through === undefined) return [];
    return (
      await ctx.db
        .query("effects")
        .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
          q.eq("fieldId", fieldId).eq("epoch", 0).lte("appendCursor", through),
        )
        .collect()
    ).map((effect) => effect.bytes);
  });
  if (effects.length === 0) return expect(arena.root).toBeUndefined();
  const engine = hostedOf(effects);
  for (const effect of effects) engine.replay(effect);
  expect(arena.values).toEqual(engine.materialized(kind).table);
  expect(arena.pages).toBe(arena.live);
}

/** The widest of `executions` in each counted dimension. */
const widest = (executions: readonly Cost[]) =>
  executions.reduce<Partial<Cost>>(
    (top, cost) => ({
      queries: Math.max(top.queries ?? 0, cost.queries),
      documentsRead: Math.max(top.documentsRead ?? 0, cost.documentsRead),
      bytesRead: Math.max(top.bytesRead ?? 0, cost.bytesRead),
      documentsWritten: Math.max(top.documentsWritten ?? 0, cost.documentsWritten),
      bytesWritten: Math.max(top.bytesWritten ?? 0, cost.bytesWritten),
    }),
    {},
  );

/** Drop the arena the field's newest checkpoint names and schedule its rebuild. */
export async function drop(host: Host, at: Address): Promise<void> {
  const fieldId = await host.fieldId(at);
  await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    const field = await ctx.db.get("fields", fieldId);
    if (checkpoint === undefined || field === null) throw new Error("checkpoint missing");
    await ctx.db.patch("checkpoints", checkpoint._id, { arena: undefined });
    await new Arena(ctx).schedule(field);
  });
}

/** Drop the arena the field's newest checkpoint names and run its rebuild to the end. */
async function rebuild(host: Host, at: Address): Promise<Cost[]> {
  await drop(host, at);
  return await host.rebuild(at);
}

/**
 * The limits certification folds 16k entries, which takes minutes; the development loop
 * (`tool validate --dev`, `EMBEDDED_CERTIFY=0`) runs the same checks at a tenth of that.
 */
const ENTRIES = process.env.EMBEDDED_CERTIFY === "0" ? 1_600 : 16_000;

/**
 * Register one kind's limits certification: at `ENTRIES` entries every fold and rebuild execution
 * stays under Convex's limits and flat, and the rebuild publishes the root the folds built. One
 * file per kind, so the kinds certify in parallel.
 */
export function certify(kind: Kind): void {
  test(`at ${ENTRIES} ${kind} entries every fold and rebuild execution stays under Convex's limits and flat, and the rebuild publishes the root the folds built`, async () => {
    vi.useFakeTimers();
    await hegel.testAsync(async (tc) => {
      const at: Address = { table: "projects", rowId: `projects:${kind}`, field: "board" };
      const host = new Host();
      const workload = new Workload(at, kind);
      await workload.seed(host, ENTRIES);
      const seeded = await host.fold(at);
      const tail = tc.draw(
        gs.integers({ minValue: 2 * FOLD_OPERATIONS, maxValue: 8 * FOLD_OPERATIONS }),
      );
      // A group carries at most 256 operations.
      const groups = tc.draw(gs.integers({ minValue: Math.ceil(tail / 256), maxValue: 64 }));
      await workload.tail(host, tc, tail, groups);
      const folded = await host.fold(at);
      for (const execution of [...seeded, ...folded]) flat([execution.read, execution.write]);
      const built = await host.arena(at);
      await equivalent(host, at, workload.writer.kind);
      const steps = await rebuild(host, at);
      flat(steps);
      console.log(
        JSON.stringify({
          kind,
          tail,
          groups,
          pages: built.live,
          read: widest([...seeded, ...folded].map((each) => each.read)),
          write: widest([...seeded, ...folded].map((each) => each.write)),
          rebuild: { steps: steps.length, step: widest(steps) },
        }),
      );
      expect(steps.length).toBeGreaterThan(1);
      const rebuilt = await host.arena(at);
      if (built.root === undefined || !("build" in built.root)) throw new Error("arena missing");
      const { groups: records, values, causal, count } = built.root;
      expect(values).toBeDefined();
      expect(rebuilt.root).toMatchObject({ groups: records, values, causal, count });
      expect(rebuilt.values).toEqual(built.values);
    }, settings(1));
    vi.useRealTimers();
  }, 3_600_000); // observations alike; the harness's reads are indexed. // State materializes 16k text scalars in minutes, in the equivalence check and the arena's
}
