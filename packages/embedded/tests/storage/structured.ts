import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import { describe, expect, onTestFinished, test } from "vitest";

import { hostedOf } from "../testkit/merge/lineage";
import { bytesHash } from "../../src/lib/hash";
import type { FieldValue, GroupId, TextRun, TreeEntry } from "../../src/merge/binding";
import { Update } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import type { PlanGroup, PlanScalarRun } from "../../src/merge/plan";
import { tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Field } from "../../src/runtime/field";
import { Transaction, type TransactionClient } from "../../src/runtime/transact";
import { Staged } from "../../src/runtime/transaction";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { Host, type Cost, type MergeEffect } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { ref } from "../testkit/merge/container";
import { native, nativeModule, openNativeStore, seedActors } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";
import { forged } from "../testkit/value";

/**
 * The structured-editor workload. The document's outline is a tree whose nodes are blocks; a list
 * or table is a block whose children are its items or cells. Each block's data is a map, sharded
 * over the root, holding its kind, its heading title, and its own text container. A move changes
 * a block's place in the tree, never its node, map, or text. A split moves the tail of a block's
 * text into a new block; a merge appends a block's whole text to another, standing on the text it
 * read, and retires it. A text container is the scope of its marks.
 */
const schema: StoreSchema = {
  hash: "b".repeat(64),
  tables: [
    {
      name: "documents",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "doc", kind: "doc", projection: { type: "any" } },
        { field: "tables", kind: "doc", projection: { type: "any" } },
      ],
    },
  ],
};
const rowId = "documents|00000000000040008000000000000001";
const hosted = "documents:d1";
const row = branded("documents", rowId);
const FIELDS = ["doc", "tables"] as const;
type FieldName = (typeof FIELDS)[number];
type Forwarded = Partial<Record<FieldName, ArrayBuffer>>;
const action = makeFunctionReference<"mutation", Forwarded, null>("documents:action");

/** An editor may change anything; a viewer nothing. The rule authorizes each whole field update. */
type Role = "editor" | "viewer";
function authorize(role: Role, updates: Forwarded): void {
  for (const field of FIELDS) {
    const update = updates[field];
    if (update === undefined) continue;
    if (role === "viewer") throw new Error(`a viewer may not change ${field}`);
  }
}

/** The application mutation: every forwarded update is authorized, then all land or none does. */
class Mutations implements TransactionClient {
  constructor(
    private readonly device: Device,
    private readonly role: Role,
  ) {}

  async mutation<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result> {
    expect(getFunctionName(mutation)).toBe(getFunctionName(action));
    const updates = forged<Forwarded>(args);
    authorize(this.role, updates);
    await this.device.world.publish(this.device, updates);
    await this.device.land(updates);
    return forged<Result>(null);
  }
}
/**
 * Blocks per seed group: seven operations each, under the 256-operation group bound. It divides
 * both measured sizes, so every seed group is the same size: an operation's host reads include
 * its actor's previous group and the groups it names, and the cost compared is the document's.
 */
const CHUNK = 25;
const SHARDS = 64;
const block = (index: number) => `b${index}`;
const shard = (id: string) => `m${Number(id.slice(1)) % SHARDS}`;
type Group = PlanGroup<"map", FieldValue<unknown>>;
type Node = TreeEntry<unknown, FieldValue<unknown>>;

class World {
  readonly host = new Host();
  readonly log: Array<{ field: FieldName; update: ArrayBuffer; origin: Device }> = [];
  cost: Cost | undefined;
  #effects = 0;

  async publish(origin: Device, updates: Forwarded): Promise<void> {
    const entries = FIELDS.flatMap((field) => {
      const update = updates[field];
      return update === undefined ? [] : [{ field, update: update.slice(0), origin }];
    });
    const pushed = await this.host.push(
      await Promise.all(
        entries.map(({ field, update }) => effect(field, update, `effect:${(this.#effects += 1)}`)),
      ),
    );
    expect(pushed.result.outcome).toBe("applied");
    this.cost = pushed.cost;
    this.log.push(...entries);
  }

  component(field: FieldName = "doc"): unknown {
    const log = this.log.filter((entry) => entry.field === field).map(({ update }) => update);
    const engine = hostedOf(log);
    for (const update of log) engine.replay(update);
    return engine.materialize("doc");
  }

  async groups(): Promise<number> {
    return await this.host.convex.run(async (ctx) => {
      let total = 0;
      for (const field of FIELDS) {
        const held = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", "documents").eq("rowId", hosted).eq("field", field),
          )
          .unique();
        if (held === null) continue;
        total += (
          await ctx.db
            .query("groups")
            .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
              q.eq("fieldId", held._id).eq("epoch", held.epoch),
            )
            .collect()
        ).length;
      }
      return total;
    });
  }
}

class Device {
  #delivered = 0;

  private constructor(
    readonly path: string,
    readonly store: Store<NativeStore>,
    readonly world: World,
    readonly doc: Field<unknown, "map">,
    readonly tables: Field<unknown, "map">,
  ) {}

  /** Open device `name`, or reopen the store `closed` left, delivered as far as it was. */
  static async open(name: string, world: World, closed?: Device): Promise<Device> {
    const path = closed?.path ?? tmp(`structured_${name}.db`);
    const store = await openNativeStore(nativeModule().Store, path);
    await store.setup(schema);
    if (closed === undefined)
      await store.commit({
        deletes: [],
        docWrites: [
          {
            table: "documents",
            id: rowId,
            data: { doc: {}, tables: {} },
            cols: {},
            creationTime: 1,
          },
        ],
        freshIds: [{ table: "documents", id: rowId }],
        idMappings: [
          {
            table: "documents",
            localId: rowId,
            convexId: hosted,
            mapping: "mapped",
            createdTime: 1,
            updatedTime: 1,
          },
        ],
      });
    const holder: { device?: Device } = {};
    const open = (field: FieldName) =>
      Field.open<unknown, "map">(
        native(store),
        { table: "documents", rowId, field, kind: "doc" },
        async (update) => {
          const device = holder.device ?? fail();
          await world.publish(device, { [field]: update });
          await device.land({ [field]: update });
        },
      );
    const device = new Device(path, store, world, await open("doc"), await open("tables"));
    if (closed !== undefined) device.#delivered = closed.#delivered;
    holder.device = device;
    return device;
  }

  async land(updates: Forwarded): Promise<void> {
    const staged = new Staged();
    const writer = new Writer(this.store, tables(schema), new Ids(), staged);
    for (const field of FIELDS) {
      const update = updates[field];
      if (update !== undefined) await writer.field.merge("documents", row, field, { update });
    }
    await this.store.commit(staged.batch());
  }

  async sync(): Promise<void> {
    for (; this.#delivered < this.world.log.length; this.#delivered += 1) {
      const entry = this.world.log[this.#delivered];
      if (entry === undefined || entry.origin === this) continue;
      await this.land({ [entry.field]: entry.update });
    }
  }

  async value(field: FieldName = "doc"): Promise<unknown> {
    return await this.store.merge.value.read({ table: "documents", rowId, field });
  }

  async outline() {
    const target = ref((await this.doc.root.get({ key: "outline" }))?.value, "tree");
    const held = await this.doc.container.get({ ref: target });
    if (!held || held.state !== "active") throw new Error("outline is not active");
    return { target, handle: held.handle };
  }

  async children(parent: Node | null): Promise<Node[]> {
    const { handle } = await this.outline();
    const nodes: Node[] = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await handle.list({
        parentNodeId: parent?.id ?? null,
        paginationOpts: { numItems: 64, cursor },
      });
      nodes.push(...page.page);
      if (page.isDone) return nodes;
      cursor = page.continueCursor;
    }
  }

  /** The block's node, searched from the root through `depth` levels. */
  async node(id: string, depth = 2): Promise<Node> {
    let level: Node[] = await this.children(null);
    for (let step = 0; step <= depth; step += 1) {
      const found = level.find(({ value }) => value === id);
      if (found !== undefined) return found;
      const next: Node[] = [];
      for (const parent of level) next.push(...(await this.children(parent)));
      level = next;
    }
    return fail();
  }

  async data(id: string) {
    const shardRef = ref((await this.doc.root.get({ key: shard(id) }))?.value, "map");
    const held = await this.doc.container.get({ ref: shardRef });
    if (!held || held.state !== "active") throw new Error("shard is not active");
    const entry = await held.handle.get({ key: id });
    if (entry === null) return undefined;
    const target = ref(entry.value, "map");
    const map = await this.doc.container.get({ ref: target });
    if (!map || map.state !== "active") return undefined;
    return { shard: shardRef, target, handle: map.handle };
  }

  async text(id: string) {
    const data = (await this.data(id)) ?? fail();
    const target = ref((await data.handle.get({ key: "t" }))?.value, "text");
    const held = await this.doc.container.get({ ref: target });
    if (!held || held.state !== "active") throw new Error("text is not active");
    const runs: Array<TextRun<unknown>> = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await held.handle.list({ paginationOpts: { numItems: 64, cursor } });
      runs.push(...page.page);
      if (page.isDone) break;
      cursor = page.continueCursor;
    }
    return { target, handle: held.handle, runs, content: runs.map(({ text }) => text).join("") };
  }

  async close(): Promise<void> {
    await this.doc.close();
    await this.tables.close();
    await this.store.close();
  }
}

/** Blocks `b0…` in order at the outline's root: every fifth a heading, the rest paragraphs. */
async function seed(device: Device, count: number): Promise<void> {
  await device.doc.author((group: Group) => {
    group.map.assign({ target: group.root, key: "outline", value: group.tree() });
    for (let index = 0; index < SHARDS; index += 1)
      group.map.assign({ target: group.root, key: `m${index}`, value: group.map() });
    return null;
  });
  const outline = (await device.outline()).target;
  const shards = await Promise.all(
    Array.from({ length: SHARDS }, async (_, index) =>
      ref((await device.doc.root.get({ key: `m${index}` }))?.value, "map"),
    ),
  );
  for (let start = 0; start < count; start += CHUNK) {
    const end = Math.min(count, start + CHUNK);
    await device.doc.author((group: Group) => {
      for (let index = start; index < end; index += 1) {
        const id = block(index);
        const data = group.map();
        const text = group.text();
        group.map.assign({ target: (shards[index % SHARDS] ?? fail()).id, key: id, value: data });
        group.map.assign({ target: data, key: "k", value: index % 5 === 0 ? "h" : "p" });
        group.map.assign({ target: data, key: "t", value: text });
        group.text.insert({ target: text, at: { type: "start" }, text: `${id} text` });
        group.tree.insert({ target: outline.id, parent: null, at: { type: "end" }, value: id });
      }
      return null;
    });
  }
}

const runs = (read: Array<TextRun<unknown>>, from: number): PlanScalarRun[] => {
  const out: PlanScalarRun[] = [];
  let offset = 0;
  for (const run of read) {
    for (const scalars of run.scalars) {
      const skip = Math.max(0, from - offset);
      if (skip < scalars.count)
        out.push({
          operationId: forged(scalars.operationId),
          scalarOffset: scalars.scalarOffset + skip,
          count: scalars.count - skip,
        });
      offset += scalars.count;
    }
  }
  return out;
};

async function type(device: Device, id: string, text: string) {
  const { target } = await device.text(id);
  return (group: Group) => {
    group.text.insert({ target: target.id, at: { type: "end" }, text });
    return null;
  };
}

/** Move a block under `parent` (or to the root), keeping its node, data, and text. */
async function move(device: Device, id: string, parent: string | null) {
  const { target } = await device.outline();
  const [node, into] = [await device.node(id), parent === null ? null : await device.node(parent)];
  return (group: Group) => {
    group.tree.move({
      target: target.id,
      node: node.id,
      parent: into?.id ?? null,
      at: { type: "end" },
    });
    return null;
  };
}

/** Split `id` at `at`: the tail of its text moves into a new block `into` right after it. */
async function split(device: Device, id: string, at: number, into: string) {
  const { target: outline } = await device.outline();
  const node = await device.node(id);
  const { target, runs: read, content } = await device.text(id);
  const tail = runs(read, at);
  const shardRef = (await device.data(id))?.shard ?? fail();
  const intoShard = ref((await device.doc.root.get({ key: shard(into) }))?.value, "map");
  expect(shardRef).toBeDefined();
  return (group: Group) => {
    const data = group.map();
    const text = group.text();
    group.map.assign({ target: intoShard.id, key: into, value: data });
    group.map.assign({ target: data, key: "k", value: "p" });
    group.map.assign({ target: data, key: "t", value: text });
    group.text.insert({ target: text, at: { type: "start" }, text: content.slice(at) });
    group.text.retract({ target: target.id, scalars: tail });
    group.tree.insert({
      target: outline.id,
      parent: node.parentNodeId,
      at: { type: "after", anchor: node.positionId },
      value: into,
    });
    return null;
  };
}

/**
 * Merge `from` into `into`: its whole text is appended, then it is retired. The merge stands on
 * the text it read, so an edit to `from` it has not seen refuses it rather than being dropped.
 */
async function merge(device: Device, into: string, from: string) {
  const target = (await device.text(into)).target;
  const retire = await retirement(device, from);
  return (group: Group) => {
    retire.plan(group);
    group.text.insert({ target: target.id, at: { type: "end" }, text: retire.content });
    return null;
  };
}

/**
 * Take block `id` out of the document, standing on the whole text it read: its node and its data
 * retire, and an edit to its text unseen here refuses the group rather than being dropped.
 */
async function retirement(device: Device, id: string) {
  const { target: outline } = await device.outline();
  const node = await device.node(id);
  const source = await device.text(id);
  const range = {
    from: await source.handle.position.capture({ index: 0n, affinity: "left" }),
    to: await source.handle.position.capture({
      index: BigInt(Array.from(source.content).length),
      affinity: "right",
    }),
  };
  const seen = await device.doc.observation.get({ text: source.target, range });
  const data = (await device.data(id)) ?? fail();
  return {
    content: source.content,
    plan: (group: Group) => {
      group.require(seen, "members");
      group.tree.retract({ target: outline.id, node: node.id });
      group.map.retract({ target: data.shard.id, key: id });
    },
  };
}

async function retitle(device: Device, id: string, title: string, basis?: string) {
  const data = (await device.data(id)) ?? fail();
  return (group: Group) => {
    group.map.assign({
      target: data.target.id,
      key: "h",
      value: title,
      ...(basis === undefined ? {} : { basis }),
    });
    return null;
  };
}

async function titles(device: Device, id: string) {
  const data = (await device.data(id)) ?? fail();
  return await data.handle.operation.list({
    key: "h",
    maximal: true,
    paginationOpts: { numItems: 64, cursor: null },
  });
}

/**
 * Comment `cid` on block `id`: an entry beside the block's own in its shard, naming the block by its
 * stable label and standing on the block's data entry, so a comment on a block retired unseen is
 * refused rather than landing on nothing.
 */
async function comment(device: Device, id: string, cid: string, text: string) {
  const data = (await device.data(id)) ?? fail();
  const seen = await device.doc.observation.get({ map: data.shard, key: id });
  return (group: Group) => {
    group.require(seen, "operation");
    group.map.assign({ target: data.shard.id, key: `c:${cid}`, value: { on: id, text } });
    return null;
  };
}

async function undo(device: Device, targetGroupId: GroupId<unknown>) {
  await device.doc.group.visibility.assign({ targetGroupId, visible: false });
}

const refused = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "requirementNotHeld";

type Json = Record<string, unknown>;
type Outline = { id: string; value: unknown; children: Outline[] };
const blocksOf = (value: unknown): Record<string, Json> =>
  Object.assign(
    {},
    ...Array.from(
      { length: SHARDS },
      (_, index) => ((value as Json)[`m${index}`] ?? {}) as Record<string, Json>,
    ),
  );
const outlineOf = (value: unknown): Outline[] => ((value as Json).outline ?? []) as Outline[];
const flat = (nodes: Outline[]): string[] =>
  nodes.flatMap((node) => [String(node.value), ...flat(node.children)]);
/** The document's text in outline order. */
const prose = (value: unknown) => {
  const blocks = blocksOf(value);
  return flat(outlineOf(value))
    .map((id) => {
      const text = blocks[id]?.t;
      return typeof text === "string" ? text : "";
    })
    .join("|");
};

describe("structured-editor workload", () => {
  test("concurrent edits, nesting moves, and inserts converge, and blocks keep their identity", async () => {
    const world = new World();
    const a = await Device.open("converge_a", world);
    const b = await Device.open("converge_b", world);
    const job = await Device.open("converge_job", world);
    await seed(a, 12);
    await b.sync();
    await job.sync();
    const before = await a.node("b5");

    await a.doc.author(await move(a, "b5", "b2"));
    await a.doc.author(await type(a, "b3", " A"));
    await b.doc.author(await type(b, "b5", " edited"));
    await b.doc.author(await type(b, "b3", " B"));
    await job.doc.author(await move(job, "b6", "b2"));

    for (const device of [a, b, job]) await device.sync();
    const values = await Promise.all([a, b, job].map((device) => device.value()));
    for (const value of values) expect(value).toEqual(world.component());
    const [value] = values;
    const blocks = blocksOf(value);
    expect(blocks.b5?.t).toBe("b5 text edited");
    expect(String(blocks.b3?.t)).toMatch(/^b3 text( A B| B A)$/);
    const list = outlineOf(value).find((node) => node.value === "b2") ?? fail();
    expect(new Set(list.children.map((node) => node.value))).toEqual(new Set(["b5", "b6"]));
    for (const device of [a, b, job]) {
      const after = await device.node("b5");
      expect(after.id).toEqual(before.id);
      expect(after.positionId).not.toEqual(before.positionId);
    }
    for (const device of [a, b, job]) await device.close();
  });

  test("split and merge lose no text, even against concurrent edits; undo restores exactly", async () => {
    const world = new World();
    const a = await Device.open("split_a", world);
    const b = await Device.open("split_b", world);
    await seed(a, 6);
    await b.sync();
    const start = await a.value();

    // A split concurrent with typing into the tail: every character survives, in one of the two.
    const splitting = await split(a, "b1", 2, "b100");
    await b.doc.author(await type(b, "b1", "!"));
    const split1 = await a.doc.author(splitting);
    await a.sync();
    await b.sync();
    const afterSplit = await a.value();
    expect(await b.value()).toEqual(afterSplit);
    const joined = `${String(blocksOf(afterSplit).b1?.t)}${String(blocksOf(afterSplit).b100?.t)}`;
    expect(Array.from(joined).sort()).toEqual(Array.from("b1 text!").sort());
    expect(flat(outlineOf(afterSplit)).slice(0, 3)).toEqual(["b0", "b1", "b100"]);

    // A merge standing on the text it read is refused by an unseen edit, and lands nothing.
    const merging = await merge(a, "b3", "b4");
    await b.doc.author(await type(b, "b4", " late"));
    const groups = await world.groups();
    const held = await a.value();
    await expect(a.doc.author(merging)).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await a.value()).toEqual(held);
    await a.sync();
    await a.doc.author(await merge(a, "b3", "b4"));
    await b.sync();
    const merged = await b.value();
    expect(merged).toEqual(await a.value());
    expect(blocksOf(merged).b3?.t).toBe("b3 textb4 text late");
    expect(blocksOf(merged).b4).toBeUndefined();
    expect(flat(outlineOf(merged))).not.toContain("b4");

    // Undo of the split restores b1 exactly and removes the block it made.
    await undo(a, split1.id);
    await b.sync();
    const undone = await a.value();
    expect(await b.value()).toEqual(undone);
    expect(blocksOf(undone).b1?.t).toBe("b1 text!");
    expect(blocksOf(undone).b100).toBeUndefined();
    expect(prose(undone)).toBe(
      prose(start).replace("b1 text", "b1 text!").replace("b3 text|b4 text", "b3 textb4 text late"),
    );
    expect(undone).toEqual(world.component());
    await a.close();
    await b.close();
  });

  test("a concurrent retitle is a conflict fact with both contributions until a basis-checked resolve", async () => {
    const world = new World();
    const a = await Device.open("title_a", world);
    const b = await Device.open("title_b", world);
    await seed(a, 6);
    await b.sync();
    await a.doc.author(await retitle(a, "b0", "Overview"));
    await b.doc.author(await retitle(b, "b0", "Summary"));
    await a.sync();
    await b.sync();
    for (const device of [a, b]) {
      const conflict = await titles(device, "b0");
      expect(conflict.total).toBe(2n);
      expect(new Set(conflict.page.map(({ value }) => value))).toEqual(
        new Set(["Overview", "Summary"]),
      );
    }
    const read = (await titles(a, "b0")).basis;
    await a.doc.author(await retitle(a, "b0", "Overview and summary", read));
    await b.sync();
    for (const device of [a, b]) {
      const resolved = await titles(device, "b0");
      expect(resolved.total).toBe(1n);
      expect(resolved.page[0]?.value).toBe("Overview and summary");
    }
    await expect(b.doc.author(await retitle(b, "b0", "stale", read))).rejects.toThrow(/basis/);
    expect(await a.value()).toEqual(await b.value());
    await a.close();
    await b.close();
  });

  test("a comment names its block by identity: it follows a concurrent move, is refused against a concurrent retirement, and outlives a later one as a listed dangling reference", async () => {
    const world = new World();
    const a = await Device.open("comment_a", world);
    const b = await Device.open("comment_b", world);
    await seed(a, 12);
    await b.sync();

    await b.doc.author(await move(b, "b5", "b2"));
    await a.doc.author(await comment(a, "b5", "c1", "tighten this"));
    const retire = await retirement(b, "b7");
    const stale = await comment(a, "b7", "c2", "and this");
    await b.doc.author((group: Group) => {
      retire.plan(group);
      return null;
    });
    const groups = await world.groups();
    const before = await a.value();
    await expect(a.doc.author(stale)).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await a.value()).toEqual(before);

    for (const device of [a, b]) await device.sync();
    await a.doc.author(await comment(a, "b9", "c3", "later"));
    await b.sync();
    const later = await retirement(b, "b9");
    await b.doc.author((group: Group) => {
      later.plan(group);
      return null;
    });

    for (const device of [a, b]) await device.sync();
    const value = await a.value();
    expect(await b.value()).toEqual(value);
    expect(value).toEqual(world.component());
    const blocks = blocksOf(value);
    const comments = Object.fromEntries(
      Object.entries(blocks).filter(([key]) => key.startsWith("c:")),
    );
    expect(comments).toEqual({
      "c:c1": { on: "b5", text: "tighten this" },
      "c:c3": { on: "b9", text: "later" },
    });
    const live = new Set(flat(outlineOf(value)));
    expect(Object.keys(comments).filter((key) => !live.has(String(comments[key]?.on)))).toEqual([
      "c:c3",
    ]);
    const list = outlineOf(value).find((node) => node.value === "b2") ?? fail();
    expect(list.children.map((node) => node.value)).toEqual(["b5"]);
    await a.close();
    await b.close();
  });

  test("a reopened device reads the document it closed with, keeps every identity, and syncs on", async () => {
    const world = new World();
    const a = await Device.open("reopen_a", world);
    const b = await Device.open("reopen_b", world);
    await seed(a, 40);
    await a.doc.author(await move(a, "b8", "b3"));
    await a.doc.author(await type(a, "b8", " kept"));
    await b.sync();
    const value = await a.value();
    const node = await a.node("b8");
    const text = await a.text("b8");
    await a.close();

    await b.doc.author(await type(b, "b8", " while closed"));
    await b.doc.author(await move(b, "b20", "b3"));
    const reopened = await Device.open("reopen_a", world, a);
    expect(await reopened.value()).toEqual(value);
    expect(await reopened.node("b8")).toEqual(node);
    expect((await reopened.text("b8")).runs).toEqual(text.runs);

    await reopened.sync();
    await reopened.doc.author(await type(reopened, "b8", " after"));
    await b.sync();
    const synced = await b.value();
    expect(await reopened.value()).toEqual(synced);
    expect(synced).toEqual(world.component());
    expect(blocksOf(synced).b8?.t).toBe("b8 text kept while closed after");
    await reopened.close();
    await b.close();
  });

  test("marks are scoped to one block's text: a mark across two blocks is refused, and one per block lands", async () => {
    const world = new World();
    const a = await Device.open("marks_a", world);
    await seed(a, 4);
    const [one, two] = [await a.text("b1"), await a.text("b2")];
    await expect(
      a.doc.author((group: Group) => {
        group.text.mark.assign({
          target: one.target.id,
          scalars: [...runs(one.runs, 0), ...runs(two.runs, 0)],
          key: "bold",
          value: true,
          affinity: { start: "fixed", end: "fixed" },
        });
        return null;
      }),
    ).rejects.toThrow();
    const bold = await a.doc.author((group: Group) => {
      for (const text of [one, two])
        group.text.mark.assign({
          target: text.target.id,
          scalars: runs(text.runs, 0),
          key: "bold",
          value: true,
          affinity: { start: "fixed", end: "fixed" },
        });
      return null;
    });
    for (const id of ["b1", "b2"])
      for (const run of (await a.text(id)).runs)
        expect(run.marks.map(({ key }) => key)).toEqual(["bold"]);
    await undo(a, bold.id);
    for (const id of ["b1", "b2"])
      for (const run of (await a.text(id)).runs) expect(run.marks).toEqual([]);
    await a.close();
  });

  test("the role rule refuses a viewer's edit and lands nothing; an editor's lands", async () => {
    const world = new World();
    const device = await Device.open("authorize", world);
    await seed(device, 4);
    const attempt = async (role: Role, text: string) => {
      const transaction = new Transaction(new Mutations(device, role));
      const staged = await transaction.stage(device.doc, await type(device, "b1", text));
      return () => transaction.commit(action, { doc: staged.update });
    };
    const groups = await world.groups();
    const before = await device.value();
    await expect((await attempt("viewer", " no"))()).rejects.toThrow(/viewer may not change doc/);
    expect(await world.groups()).toBe(groups);
    expect(await device.value()).toEqual(before);
    await (
      await attempt("editor", " yes")
    )();
    expect(blocksOf(await device.value()).b1?.t).toBe("b1 text yes");
    await device.close();
  });

  test("moving a block into a table in another field lands in both fields or neither", async () => {
    const world = new World();
    const a = await Device.open("table_a", world);
    const b = await Device.open("table_b", world);
    await seed(a, 6);
    await a.tables.author((group: Group) => {
      group.map.assign({ target: group.root, key: "t1", value: group.sequence() });
      return null;
    });
    await b.sync();
    /** Retire the block from the outline, standing on its text as read, and append it as a cell. */
    const intoTable = async (device: Device, id: string) => {
      const { plan: retire, content } = await retirement(device, id);
      const cells = ref((await device.tables.root.get({ key: "t1" }))?.value, "sequence");
      const transaction = new Transaction(new Mutations(device, "editor"));
      const doc = await transaction.stage(device.doc, (group: Group) => {
        retire(group);
        return null;
      });
      const tables = await transaction.stage(device.tables, (group: Group) => {
        const text = group.text();
        group.sequence.insert({ target: cells.id, at: { type: "end" }, value: text });
        group.text.insert({ target: text, at: { type: "start" }, text: content });
        return null;
      });
      return () => transaction.commit(action, { doc: doc.update, tables: tables.update });
    };
    const stale = await intoTable(a, "b3");
    await b.doc.author(await type(b, "b3", " late"));
    const groups = await world.groups();
    const [doc, tables] = [await a.value(), await a.value("tables")];
    await expect(stale()).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await a.value()).toEqual(doc);
    expect(await a.value("tables")).toEqual(tables);

    await a.sync();
    await (
      await intoTable(a, "b3")
    )();
    await b.sync();
    expect(await b.value("tables")).toEqual({ t1: ["b3 text late"] });
    expect(await b.value("tables")).toEqual(world.component("tables"));
    expect(flat(outlineOf(await b.value()))).not.toContain("b3");
    await a.close();
    await b.close();
  });

  test("counted host cost per block operation does not follow the block count", async () => {
    const costs: Record<number, Record<string, Cost>> = {};
    // Identities decide which pages an operation reads, so each size draws the same actors.
    onTestFinished(() => seedActors());
    for (const size of [100, 1_000]) {
      seedActors(1n);
      const world = new World();
      const device = await Device.open(`cost_${size}`, world);
      await seed(device, size);
      await world.host.folds();
      const measure = async (operation: () => Promise<unknown>) => {
        await operation();
        return world.cost ?? fail();
      };
      costs[size] = {
        type: await measure(async () => device.doc.author(await type(device, "b1", "x"))),
        move: await measure(async () => device.doc.author(await move(device, "b3", "b2"))),
        split: await measure(async () =>
          device.doc.author(await split(device, "b7", 2, "b900000")),
        ),
        retitle: await measure(async () => device.doc.author(await retitle(device, "b10", "T"))),
        merge: await measure(async () => device.doc.author(await merge(device, "b11", "b12"))),
      };
      await device.close();
    }
    console.table(
      Object.entries(costs).flatMap(([size, measured]) =>
        Object.entries(measured).map(([operation, cost]) => ({ size, operation, ...cost })),
      ),
    );
    const small = costs[100] ?? fail();
    const large = costs[1_000] ?? fail();
    for (const operation of ["type", "move", "split", "retitle"]) {
      const [s, l] = [small[operation] ?? fail(), large[operation] ?? fail()];
      expect(l.documentsWritten, operation).toBe(s.documentsWritten);
      expect(l.documentsRead, operation).toBeLessThanOrEqual(s.documentsRead + 2);
      expect(l.bytesRead, operation).toBeLessThanOrEqual(s.bytesRead + 1_024);
    }
    // A merge's text-range requirement is judged by folding a document whose checkpoint is small,
    // and otherwise from the text's order in the arena, whose reads follow the order's depth,
    // never the document: at 100 blocks it folds, at 1k it walks the order.
    const [s, l] = [small.merge ?? fail(), large.merge ?? fail()];
    expect(l.documentsWritten, "merge").toBe(s.documentsWritten);
    expect(l.documentsRead, "merge").toBeLessThanOrEqual(s.documentsRead + 4);
    expect(l.bytesRead, "merge").toBeLessThanOrEqual(s.bytesRead * 1.25);
  }, 1_800_000);
});

function fail(): never {
  throw new Error("missing value");
}

async function effect(field: FieldName, update: ArrayBuffer, id: string): Promise<MergeEffect> {
  const frames = Update.decode(new Uint8Array(update)).frames;
  const payload = update.slice(0);
  const hash = await bytesHash(payload);
  return {
    effectId: id,
    actorId: hex(frames[0]?.actor ?? new Uint8Array(16)),
    table: "documents",
    rowId: hosted,
    field,
    kind: "doc",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}
