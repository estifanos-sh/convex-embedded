import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import { bytesHash } from "../../src/lib/hash";
import type { FieldValue, GroupId, SequenceEntry, TreeEntry } from "../../src/merge/binding";
import { Update } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import type { PlanGroup } from "../../src/merge/plan";
import { Summary } from "../../src/merge/summary";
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
import { native, nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";
import { forged } from "../testkit/value";

/**
 * The vector-editor workload, built only from general containers. The `canvas` field holds each
 * shape's geometry as a map, its z-order as an element of a layer's sequence, and its place in the
 * frame hierarchy as a tree node; the `style` field holds each styled shape's style map. Frames are
 * the tree's roots. Shapes are sharded over layers, frames, and maps so every projected array and
 * object stays under Convex's bounds.
 *
 * A selection edit moves and restyles its shapes across both fields as one transaction. Undo hides
 * the group it undoes, so the value it restores is exactly the one the group replaced.
 */
const schema: StoreSchema = {
  hash: "c".repeat(64),
  tables: [
    {
      name: "drawings",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "canvas", kind: "doc", projection: { type: "any" } },
        { field: "style", kind: "doc", projection: { type: "any" } },
      ],
    },
  ],
};
const FIELDS = ["canvas", "style"] as const;
type FieldName = (typeof FIELDS)[number];
const rowId = "drawings|00000000000040008000000000000001";
const hosted = "drawings:d1";
const row = branded("drawings", rowId);
/** Shapes per seed group: eight operations each, under the 256-operation group bound. */
const CHUNK = 25;
const LAYERS = 16;
const SHARDS = 64;
const shape = (index: number) => `p${index}`;
const indexOf = (id: string) => Number(id.slice(1));
const layer = (id: string) => `L${indexOf(id) % LAYERS}`;
const frame = (index: number) => `F${index}`;
const shard = (id: string) => `s${indexOf(id) % SHARDS}`;
const styleShard = (id: string) => `t${indexOf(id) % SHARDS}`;
type Group = PlanGroup<"map", FieldValue<unknown>>;
type Forwarded = Partial<Record<FieldName, ArrayBuffer>>;
const select = makeFunctionReference<"mutation", Forwarded, null>("drawings:select");

/** An editor may change anything; a viewer nothing. The rule reads only each update's `Summary`. */
type Role = "editor" | "viewer";
function authorize(role: Role, updates: Forwarded): void {
  for (const field of FIELDS) {
    const update = updates[field];
    if (update === undefined) continue;
    if (Summary.decode(update) === undefined) throw new Error("unreadable update");
    if (role === "viewer") throw new Error(`a viewer may not change ${field}`);
  }
}

class Mutations implements TransactionClient {
  constructor(
    private readonly device: Device,
    private readonly role: Role = "editor",
  ) {}

  async mutation<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result> {
    expect(getFunctionName(mutation)).toBe(getFunctionName(select));
    const updates = forged<Forwarded>(args);
    authorize(this.role, updates);
    await this.device.world.publish(this.device, updates);
    await this.device.land(updates);
    return forged<Result>(null);
  }
}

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

  component(): Record<FieldName, unknown> {
    const engines = { canvas: new FieldEngine(0n), style: new FieldEngine(0n) };
    for (const { field, update } of this.log) engines[field].replay(update);
    return { canvas: engines.canvas.materialize("doc"), style: engines.style.materialize("doc") };
  }

  async groups(): Promise<number> {
    return await this.host.convex.run(async (ctx) => {
      let total = 0;
      for (const field of FIELDS) {
        const held = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", "drawings").eq("rowId", hosted).eq("field", field),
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
    readonly store: Store<NativeStore>,
    readonly world: World,
    readonly canvas: Field<unknown, "map">,
    readonly style: Field<unknown, "map">,
  ) {}

  static async open(name: string, world: World): Promise<Device> {
    const store = await openNativeStore(nativeModule().Store, tmp(`vector_${name}.db`));
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "drawings",
          id: rowId,
          data: { canvas: {}, style: {} },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "drawings", id: rowId }],
      idMappings: [
        {
          table: "drawings",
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
        { table: "drawings", rowId, field, kind: "doc" },
        async (update) => {
          const device = holder.device ?? fail();
          await world.publish(device, { [field]: update });
          await device.land({ [field]: update });
        },
      );
    const device = new Device(store, world, await open("canvas"), await open("style"));
    holder.device = device;
    return device;
  }

  async land(updates: Forwarded): Promise<void> {
    const staged = new Staged();
    const writer = new Writer(this.store, tables(schema), new Ids(), staged);
    for (const field of FIELDS) {
      const update = updates[field];
      if (update !== undefined) await writer.field.merge("drawings", row, field, { update });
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

  async values(): Promise<Record<FieldName, unknown>> {
    return {
      canvas: await this.store.merge.value.read({ table: "drawings", rowId, field: "canvas" }),
      style: await this.store.merge.value.read({ table: "drawings", rowId, field: "style" }),
    };
  }

  async map(field: Field<unknown, "map">, key: string) {
    const target = ref((await field.root.get({ key }))?.value, "map");
    const held = await field.container.get({ ref: target });
    if (!held || held.state !== "active") throw new Error(`${key} is not active`);
    return { target, handle: held.handle };
  }

  /** The shape's geometry map, or `undefined` once it is deleted. */
  async geometry(id: string) {
    const { handle } = await this.map(this.canvas, shard(id));
    const entry = await handle.get({ key: id });
    if (entry === null) return undefined;
    const target = ref(entry.value, "map");
    const held = await this.canvas.container.get({ ref: target });
    if (!held || held.state !== "active") return undefined;
    return { target, handle: held.handle };
  }

  async x(id: string): Promise<number> {
    const geometry = (await this.geometry(id)) ?? fail();
    return Number((await geometry.handle.get({ key: "x" }))?.value ?? Number.NaN);
  }

  async layer(id: string) {
    const target = ref((await this.canvas.root.get({ key: layer(id) }))?.value, "sequence");
    const held = await this.canvas.container.get({ ref: target });
    if (!held || held.state !== "active") throw new Error(`${layer(id)} is not active`);
    return { target, handle: held.handle };
  }

  async order(id: string): Promise<Array<SequenceEntry<unknown, FieldValue<unknown>>>> {
    const { handle } = await this.layer(id);
    const entries: Array<SequenceEntry<unknown, FieldValue<unknown>>> = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await handle.list({ paginationOpts: { numItems: 64, cursor } });
      entries.push(...page.page);
      if (page.isDone) return entries;
      cursor = page.continueCursor;
    }
  }

  async element(id: string) {
    return (await this.order(id)).find(({ value }) => value === id) ?? fail();
  }

  async tree() {
    const target = ref((await this.canvas.root.get({ key: "tree" }))?.value, "tree");
    const held = await this.canvas.container.get({ ref: target });
    if (!held || held.state !== "active") throw new Error("tree is not active");
    return { target, handle: held.handle };
  }

  async children(parent: TreeEntry<unknown, FieldValue<unknown>> | null) {
    const { handle } = await this.tree();
    const entries: Array<TreeEntry<unknown, FieldValue<unknown>>> = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await handle.list({
        parentNodeId: parent?.id ?? null,
        paginationOpts: { numItems: 64, cursor },
      });
      entries.push(...page.page);
      if (page.isDone) return entries;
      cursor = page.continueCursor;
    }
  }

  async frame(index: number) {
    return (await this.children(null)).find(({ value }) => value === frame(index)) ?? fail();
  }

  /** The shape's tree node, under whichever frame holds it. */
  async node(id: string, frames: number) {
    for (let index = 0; index < frames; index += 1) {
      const found = (await this.children(await this.frame(index))).find(
        ({ value }) => value === id,
      );
      if (found !== undefined) return found;
    }
    return fail();
  }

  async close(): Promise<void> {
    await this.canvas.close();
    await this.style.close();
    await this.store.close();
  }
}

/** Layers, the frame tree with `frames` frames, geometry shards, and `count` shapes. */
async function seed(device: Device, count: number, frames: number): Promise<void> {
  await device.canvas.author((group: Group) => {
    for (let index = 0; index < LAYERS; index += 1)
      group.map.assign({ target: group.root, key: `L${index}`, value: group.sequence() });
    for (let index = 0; index < SHARDS; index += 1)
      group.map.assign({ target: group.root, key: `s${index}`, value: group.map() });
    const tree = group.tree();
    group.map.assign({ target: group.root, key: "tree", value: tree });
    for (let index = 0; index < frames; index += 1)
      group.tree.insert({ target: tree, parent: null, at: { type: "end" }, value: frame(index) });
    return null;
  });
  await device.style.author((group: Group) => {
    for (let index = 0; index < SHARDS; index += 1)
      group.map.assign({ target: group.root, key: `t${index}`, value: group.map() });
    return null;
  });
  const layers = await Promise.all(
    Array.from({ length: LAYERS }, async (_, index) => (await device.layer(`p${index}`)).target),
  );
  const shards = await Promise.all(
    Array.from(
      { length: SHARDS },
      async (_, index) => (await device.map(device.canvas, `s${index}`)).target,
    ),
  );
  const tree = (await device.tree()).target;
  const parents = await device.children(null);
  for (let start = 0; start < count; start += CHUNK) {
    const end = Math.min(count, start + CHUNK);
    await device.canvas.author((group: Group) => {
      for (let index = start; index < end; index += 1) {
        const id = shape(index);
        const geometry = group.map();
        group.map.assign({
          target: (shards[index % SHARDS] ?? fail()).id,
          key: id,
          value: geometry,
        });
        for (const [key, value] of [
          ["x", index],
          ["y", index],
          ["w", 10],
          ["h", 10],
        ] as const)
          group.map.assign({ target: geometry, key, value });
        group.sequence.insert({
          target: (layers[index % LAYERS] ?? fail()).id,
          at: { type: "end" },
          value: id,
        });
        group.tree.insert({
          target: tree.id,
          parent: (parents[index % frames] ?? fail()).id,
          at: { type: "end" },
          value: id,
        });
      }
      return null;
    });
  }
}

async function nudge(device: Device, id: string, dx: number) {
  const geometry = (await device.geometry(id)) ?? fail();
  const x = await device.x(id);
  return (group: Group) => {
    group.map.assign({ target: geometry.target.id, key: "x", value: x + dx });
    return null;
  };
}

/** Bring the shape to the front of its layer: a move, so it keeps its identity. */
async function front(device: Device, id: string) {
  const { target } = await device.layer(id);
  const element = await device.element(id);
  return (group: Group) => {
    group.sequence.move({ target: target.id, element: element.id, at: { type: "start" } });
    return null;
  };
}

async function regroup(device: Device, id: string, into: number, frames: number) {
  const { target } = await device.tree();
  const node = await device.node(id, frames);
  const parent = await device.frame(into);
  return (group: Group) => {
    group.tree.move({ target: target.id, node: node.id, parent: parent.id, at: { type: "end" } });
    return null;
  };
}

async function nest(device: Device, child: number, parent: number) {
  const { target } = await device.tree();
  const [node, into] = [await device.frame(child), await device.frame(parent)];
  return (group: Group) => {
    group.tree.move({ target: target.id, node: node.id, parent: into.id, at: { type: "end" } });
    return null;
  };
}

/** Delete a shape: its geometry, its z-order element, and its tree node, in one group. */
async function remove(device: Device, id: string, frames: number) {
  const shards = (await device.map(device.canvas, shard(id))).target;
  const { target: order } = await device.layer(id);
  const element = await device.element(id);
  const { target: tree } = await device.tree();
  const node = await device.node(id, frames);
  return (group: Group) => {
    group.map.retract({ target: shards.id, key: id });
    group.sequence.retract({ target: order.id, element: element.id });
    group.tree.retract({ target: tree.id, node: node.id });
    return null;
  };
}

/** Align `moved` to `anchor`'s x, standing on both xs as read. */
async function align(device: Device, anchor: string, moved: string) {
  const [a, b] = [
    (await device.geometry(anchor)) ?? fail(),
    (await device.geometry(moved)) ?? fail(),
  ];
  const seen = [
    await device.canvas.observation.get({ map: a.target, key: "x" }),
    await device.canvas.observation.get({ map: b.target, key: "x" }),
  ];
  const x = await device.x(anchor);
  return (group: Group) => {
    for (const observation of seen) group.require(observation, "operation");
    group.map.assign({ target: b.target.id, key: "x", value: x });
    return null;
  };
}

/** Move and restyle a selection as one transaction across both fields. */
async function selection(device: Device, ids: string[], dx: number, fill: string) {
  const moves = await Promise.all(
    ids.map(async (id) => ({
      geometry: (await device.geometry(id)) ?? fail(),
      x: await device.x(id),
    })),
  );
  const shards = await Promise.all(
    ids.map(async (id) => (await device.map(device.style, styleShard(id))).target),
  );
  const styles = await Promise.all(
    ids.map(async (id, index) => {
      const entry = await (await device.map(device.style, styleShard(id))).handle.get({ key: id });
      return {
        id,
        shard: shards[index] ?? fail(),
        map: entry === null ? undefined : ref(entry.value, "map"),
      };
    }),
  );
  const transaction = new Transaction(new Mutations(device));
  const canvas = await transaction.stage(device.canvas, (group: Group) => {
    for (const { geometry, x } of moves)
      group.map.assign({ target: geometry.target.id, key: "x", value: x + dx });
    return null;
  });
  const style = await transaction.stage(device.style, (group: Group) => {
    for (const { id, shard: into, map } of styles) {
      const target = map?.id ?? group.map();
      if (map === undefined) group.map.assign({ target: into.id, key: id, value: target });
      group.map.assign({ target, key: "fill", value: fill });
    }
    return null;
  });
  await transaction.commit(select, { canvas: canvas.update, style: style.update });
  return { canvas: canvas.id, style: style.id };
}

async function undo(field: Field<unknown, "map">, targetGroupId: GroupId<unknown>) {
  await field.group.visibility.assign({ targetGroupId, visible: false });
}

const refused = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "requirementNotHeld";

type Json = Record<string, unknown>;
const at = (value: unknown, ...path: string[]): unknown =>
  path.reduce<unknown>((current, key) => (current as Json | undefined)?.[key], value);
const geometryOf = (value: Record<FieldName, unknown>, id: string) =>
  at(value.canvas, shard(id), id) as Json | undefined;
const layerOf = (value: Record<FieldName, unknown>, id: string) =>
  (at(value.canvas, layer(id)) as unknown[] | undefined) ?? [];
type Node = { id: string; value: unknown; children: Node[] };
const nodes = (value: Record<FieldName, unknown>): Node[] => {
  const out: Node[] = [];
  const walk = (list: Node[]) => {
    for (const node of list) {
      out.push(node);
      walk(node.children);
    }
  };
  walk((at(value.canvas, "tree") as Node[] | undefined) ?? []);
  return out;
};
/**
 * The shapes one of the three structures names and another does not: a shape must have geometry,
 * a z-order element, and a tree node, or none of them.
 */
const orphans = (value: Record<FieldName, unknown>, count: number) => {
  const geometry = new Set<string>();
  const ordered = new Set<string>();
  for (let index = 0; index < SHARDS; index += 1)
    for (const id of Object.keys((at(value.canvas, `s${index}`) as Json | undefined) ?? {}))
      geometry.add(id);
  for (let index = 0; index < LAYERS; index += 1)
    for (const id of (at(value.canvas, `L${index}`) as unknown[] | undefined) ?? [])
      ordered.add(String(id));
  const placed = new Set(
    nodes(value)
      .map(({ value: id }) => String(id))
      .filter((id) => id.startsWith("p")),
  );
  return Array.from({ length: count }, (_, index) => shape(index)).filter((id) => {
    const held = [geometry.has(id), ordered.has(id), placed.has(id)];
    return held.some(Boolean) && !held.every(Boolean);
  });
};

describe("vector-editor workload", () => {
  test("concurrent reorders, moves, regroups, and nesting converge, and z-order identities hold", async () => {
    const world = new World();
    const a = await Device.open("converge_a", world);
    const b = await Device.open("converge_b", world);
    const job = await Device.open("converge_job", world);
    await seed(a, 40, 4);
    await b.sync();
    await job.sync();
    const before = await a.element("p17");

    await a.canvas.author(await front(a, "p17"));
    await a.canvas.author(await nest(a, 1, 2));
    await a.canvas.author(await nudge(a, "p17", 5));
    await b.canvas.author(await nest(b, 2, 1));
    await b.canvas.author(await regroup(b, "p17", 3, 4));
    await b.canvas.author(await nudge(b, "p18", -3));
    await selection(job, ["p1", "p2", "p3"], 10, "red");

    for (const device of [a, b, job]) await device.sync();
    const values = await Promise.all([a, b, job].map((device) => device.values()));
    for (const value of values) expect(value).toEqual(world.component());
    const [value = fail()] = values;
    expect(layerOf(value, "p17")[0]).toBe("p17");
    expect(geometryOf(value, "p17")?.x).toBe(22);
    expect(geometryOf(value, "p18")?.x).toBe(15);
    expect(geometryOf(value, "p2")?.x).toBe(12);
    expect(at(value.style, styleShard("p2"), "p2", "fill")).toBe("red");
    for (const device of [a, b, job]) {
      const after = await device.element("p17");
      expect(after.id).toEqual(before.id);
      expect(after.positionId).not.toEqual(before.positionId);
    }
    // Frames nested into each other concurrently: the cycle law keeps both and breaks the loop.
    expect(nodes(value).filter(({ value: id }) => String(id).startsWith("F"))).toHaveLength(4);
    expect(orphans(value, 40)).toEqual([]);
    for (const device of [a, b, job]) await device.close();
  });

  test("an edit of a shape deleted concurrently is inert and listed; a guarded one is refused and lands nothing", async () => {
    const world = new World();
    const a = await Device.open("delete_a", world);
    const b = await Device.open("delete_b", world);
    await seed(a, 8, 2);
    await b.sync();
    const late = await nudge(b, "p3", 1);
    const guarded = await align(b, "p1", "p4");
    await a.canvas.author(await remove(a, "p3", 2));
    await a.canvas.author(await nudge(a, "p1", 7));

    await b.canvas.author(late);
    const groups = await world.groups();
    const before = await b.values();
    await expect(b.canvas.author(guarded)).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await b.values()).toEqual(before);

    for (const device of [a, b]) await device.sync();
    const value = await a.values();
    expect(await b.values()).toEqual(value);
    expect(value).toEqual(world.component());
    expect(geometryOf(value, "p3")).toBeUndefined();
    expect(orphans(value, 8)).toEqual([]);
    const inert = await a.canvas.inert.list({ paginationOpts: { numItems: 8, cursor: null } });
    expect(inert.page.map(({ reason }) => reason)).toContain("targetNotLive");
    await a.close();
    await b.close();
  });

  test("undo hides exactly the group it undoes: a selection edit, and a delete", async () => {
    const world = new World();
    const a = await Device.open("undo_a", world);
    const b = await Device.open("undo_b", world);
    await seed(a, 8, 2);
    await b.sync();
    const start = await a.values();

    const edited = await selection(a, ["p1", "p2"], 30, "blue");
    await b.sync();
    await b.canvas.author(await nudge(b, "p5", 2));
    await a.sync();
    await undo(a.canvas, edited.canvas);
    await undo(a.style, edited.style);
    const removed = await a.canvas.author(await remove(a, "p6", 2));
    await undo(a.canvas, removed.id);

    for (const device of [a, b]) await device.sync();
    const value = await a.values();
    expect(await b.values()).toEqual(value);
    expect(value).toEqual(world.component());
    // Everything but b's own nudge is as it started.
    const expected = structuredClone(start) as Record<FieldName, Json>;
    (at(expected.canvas, shard("p5"), "p5") as Json).x = 7;
    expect(value.canvas).toEqual(expected.canvas);
    for (const id of ["p1", "p2"])
      expect(at(value.style, styleShard(id), id, "fill")).toBeUndefined();
    expect(orphans(value, 8)).toEqual([]);
    await a.close();
    await b.close();
  });

  test("the Summary rule refuses a viewer's selection edit and lands nothing; an editor's lands", async () => {
    const world = new World();
    const device = await Device.open("authorize", world);
    await seed(device, 4, 2);
    const attempt = async (role: Role) => {
      const transaction = new Transaction(new Mutations(device, role));
      const canvas = await transaction.stage(device.canvas, await nudge(device, "p1", 3));
      return () => transaction.commit(select, { canvas: canvas.update });
    };
    const groups = await world.groups();
    const before = await device.values();
    await expect((await attempt("viewer"))()).rejects.toThrow(/viewer may not change canvas/);
    expect(await world.groups()).toBe(groups);
    expect(await device.values()).toEqual(before);
    await (
      await attempt("editor")
    )();
    expect(geometryOf(await device.values(), "p1")?.x).toBe(4);
    await device.close();
  });

  test("a guarded two-field edit, align and restyle, lands in both fields or neither", async () => {
    const world = new World();
    const a = await Device.open("atomic_a", world);
    const b = await Device.open("atomic_b", world);
    await seed(a, 6, 2);
    await b.sync();
    const both = async (device: Device) => {
      const aligned = await align(device, "p1", "p2");
      const shardRef = (await device.map(device.style, styleShard("p2"))).target;
      const transaction = new Transaction(new Mutations(device));
      const canvas = await transaction.stage(device.canvas, aligned);
      const style = await transaction.stage(device.style, (group: Group) => {
        const map = group.map();
        group.map.assign({ target: shardRef.id, key: "p2", value: map });
        group.map.assign({ target: map, key: "fill", value: "aligned" });
        return null;
      });
      return () => transaction.commit(select, { canvas: canvas.update, style: style.update });
    };
    const stale = await both(a);
    await b.canvas.author(await nudge(b, "p1", 9));
    const groups = await world.groups();
    const before = await a.values();
    await expect(stale()).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await a.values()).toEqual(before);
    await a.sync();
    await (
      await both(a)
    )();
    await b.sync();
    const value = await b.values();
    expect(value).toEqual(world.component());
    expect(geometryOf(value, "p2")?.x).toBe(10);
    expect(at(value.style, styleShard("p2"), "p2", "fill")).toBe("aligned");
    await a.close();
    await b.close();
  });

  test("counted host cost per shape operation does not follow the shape count (100 vs 5k)", async () => {
    const costs: Record<number, Record<string, Cost>> = {};
    // Finding: a doc field's whole value projects into its row, and a Convex document holds at
    // most 1 MiB, so one canvas field stops near 9k shapes of this shape; 10k fails at commit.
    for (const size of [100, 5_000]) {
      const world = new World();
      const device = await Device.open(`cost_${size}`, world);
      await seed(device, size, SHARDS);
      await world.host.folds();
      const measure = async (operation: () => Promise<unknown>) => {
        await operation();
        return world.cost ?? fail();
      };
      costs[size] = {
        nudge: await measure(async () => device.canvas.author(await nudge(device, "p1", 1))),
        front: await measure(async () => device.canvas.author(await front(device, "p2"))),
        regroup: await measure(async () =>
          device.canvas.author(await regroup(device, "p3", 5, SHARDS)),
        ),
        selection: await measure(() => selection(device, ["p4", "p5", "p6"], 1, "green")),
        align: await measure(async () => device.canvas.author(await align(device, "p7", "p8"))),
      };
      await device.close();
    }
    console.table(
      Object.entries(costs).flatMap(([size, measured]) =>
        Object.entries(measured).map(([operation, cost]) => ({ size, operation, ...cost })),
      ),
    );
    const small = costs[100] ?? fail();
    const large = costs[5_000] ?? fail();
    for (const operation of ["nudge", "front", "regroup", "selection"]) {
      const [s, l] = [small[operation] ?? fail(), large[operation] ?? fail()];
      expect(l.documentsWritten, operation).toBe(s.documentsWritten);
      expect(l.documentsRead, operation).toBeLessThanOrEqual(s.documentsRead + 2);
      expect(l.bytesRead, operation).toBeLessThanOrEqual(s.bytesRead + 1_024);
    }
    // A requirement is judged on the folded field (the requirement finding): pinned.
    const [s, l] = [small.align ?? fail(), large.align ?? fail()];
    expect(l.documentsWritten, "align").toBe(s.documentsWritten);
    expect(l.bytesRead, "align").toBeLessThanOrEqual(s.bytesRead * 256);
  }, 1_800_000);
});

function fail(): never {
  throw new Error("missing value");
}

async function effect(field: FieldName, update: ArrayBuffer, id: string): Promise<MergeEffect> {
  const frames = Update.frames(Update.decode(new Uint8Array(update)));
  const payload = update.slice(0);
  const hash = await bytesHash(payload);
  return {
    effectId: id,
    actorId: hex(frames[0]?.actor ?? new Uint8Array(16)),
    table: "drawings",
    rowId: hosted,
    field,
    kind: "doc",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}
