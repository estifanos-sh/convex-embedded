import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";

import { describe, expect, test } from "vitest";

import { hostedOf } from "../testkit/merge/lineage";
import { bytesHash } from "../../src/lib/hash";
import type { ContainerRef, FieldValue } from "../../src/merge/binding";
import { Update } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import type { PlanGroup } from "../../src/merge/plan";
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
 * The graph/reference workload: one graph row whose `hierarchy` holds a tree of nodes (the
 * containment order, moved as subtrees) and whose `edges` holds, per node, the set of nodes it
 * links to, sharded into bucket maps. A node is deleted by retiring its edge set and retracting its
 * tree node, so a concurrent link into it and a concurrent move of it meet the reference laws:
 * `targetNotLive`, the dangling law, and the tree cycle law. Devices edit concurrently; a job moves
 * a subtree and relinks it as one transaction across both fields.
 */
const schema: StoreSchema = {
  hash: "d".repeat(64),
  tables: [
    {
      name: "graphs",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "hierarchy", kind: "doc", projection: { type: "any" } },
        { field: "edges", kind: "doc", projection: { type: "any" } },
      ],
    },
  ],
};
const FIELDS = ["hierarchy", "edges"] as const;
type FieldName = (typeof FIELDS)[number];
const rowId = "graphs|00000000000040008000000000000001";
const hosted = "graphs:g1";
const row = branded("graphs", rowId);
/** Nodes per seed group: two plan commands each, under the 256-command plan bound. */
const CHUNK = 100;
/** Buckets keep every projected object and array under Convex's value bounds at 10k nodes. */
const BUCKETS = 64;

type Forwarded = Partial<Record<FieldName, ArrayBuffer>>;
type MapGroup = PlanGroup<"map", FieldValue<unknown>>;
const relink = makeFunctionReference<"mutation", Forwarded, null>("graphs:relink");

const node = (index: number) => `n${index}`;
const bucket = (id: string) => `b${Number(id.slice(1)) % BUCKETS}`;

class Mutations implements TransactionClient {
  constructor(private readonly device: Device) {}

  async mutation<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result> {
    expect(getFunctionName(mutation)).toBe(getFunctionName(relink));
    const updates = forged<Forwarded>(args);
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
    const carried = await Promise.all(
      entries.map(({ field, update }) => effect(field, update, `effect:${(this.#effects += 1)}`)),
    );
    const pushed = await this.host.push(carried);
    expect(pushed.result.outcome).toBe("applied");
    this.cost = pushed.cost;
    this.log.push(...entries);
  }

  component(): Record<FieldName, unknown> {
    const engines = Object.fromEntries(
      FIELDS.map((field) => [
        field,
        hostedOf(this.log.filter((entry) => entry.field === field).map(({ update }) => update)),
      ]),
    );
    for (const { field, update } of this.log) engines[field]?.replay(update);
    return Object.fromEntries(
      FIELDS.map((field) => [field, engines[field]?.materialize("doc")]),
    ) as Record<FieldName, unknown>;
  }
}

class Device {
  #delivered = 0;

  private constructor(
    readonly store: Store<NativeStore>,
    readonly world: World,
    readonly fields: { hierarchy: Field<unknown, "map">; edges: Field<unknown, "map"> },
  ) {}

  static async open(name: string, world: World): Promise<Device> {
    const store = await openNativeStore(nativeModule().Store, tmp(`graph_${name}.db`));
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "graphs",
          id: rowId,
          data: { hierarchy: {}, edges: {} },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "graphs", id: rowId }],
      idMappings: [
        {
          table: "graphs",
          localId: rowId,
          convexId: hosted,
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    const holder: { device?: Device } = {};
    const apply = (field: FieldName) => async (update: ArrayBuffer) => {
      const device = holder.device;
      if (device === undefined) throw new Error("device is not open");
      await world.publish(device, { [field]: update });
      await device.land({ [field]: update });
    };
    const open = (field: FieldName) =>
      Field.open<unknown, "map">(
        native(store),
        { table: "graphs", rowId, field, kind: "doc" },
        apply(field),
      );
    const device = new Device(store, world, {
      hierarchy: await open("hierarchy"),
      edges: await open("edges"),
    });
    holder.device = device;
    return device;
  }

  async land(updates: Forwarded): Promise<void> {
    const staged = new Staged();
    const writer = new Writer(this.store, tables(schema), new Ids(), staged);
    for (const field of FIELDS) {
      const update = updates[field];
      if (update !== undefined) await writer.field.merge("graphs", row, field, { update });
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
    const out: Partial<Record<FieldName, unknown>> = {};
    for (const field of FIELDS)
      out[field] = await this.store.merge.value.read({ table: "graphs", rowId, field });
    return out as Record<FieldName, unknown>;
  }

  async tree(): Promise<ContainerRef<unknown, "tree">> {
    return ref((await this.fields.hierarchy.root.get({ key: "tree" }))?.value, "tree");
  }

  /** Every node of the hierarchy, walked from the roots: `id` token, parent token, node name. */
  async nodes(): Promise<Map<string, { id: unknown; parent: unknown }>> {
    const held = await this.fields.hierarchy.container.get({ ref: await this.tree() });
    if (!held || held.state !== "active") throw new Error("no hierarchy tree");
    const out = new Map<string, { id: unknown; parent: unknown }>();
    const walk = async (parent: unknown) => {
      let cursor: string | null = null;
      for (;;) {
        const page = await held.handle.list({
          parentNodeId: forged(parent),
          paginationOpts: { numItems: 64, cursor },
        });
        for (const entry of page.page) {
          out.set(String(entry.value), { id: entry.id, parent: entry.parentNodeId });
          await walk(entry.id);
        }
        if (page.isDone) break;
        cursor = page.continueCursor;
      }
    };
    await walk(null);
    return out;
  }

  async links(id: string): Promise<ContainerRef<unknown, "set">> {
    const shard = ref((await this.fields.edges.root.get({ key: bucket(id) }))?.value, "map");
    const held = await this.fields.edges.container.get({ ref: shard });
    if (!held || held.state !== "active") throw new Error(`no edge shard for ${id}`);
    return ref((await held.handle.get({ key: id }))?.value, "set");
  }

  async close(): Promise<void> {
    for (const field of Object.values(this.fields)) await field.close();
    await this.store.close();
  }
}

/** One device lays out `count` nodes under bucket parents, each with an empty edge set. */
async function seed(device: Device, count: number): Promise<void> {
  await device.fields.hierarchy.author((group: MapGroup) => {
    const tree = group.tree();
    group.map.assign({ target: group.root, key: "tree", value: tree });
    for (let index = 0; index < BUCKETS; index += 1) {
      group.tree.insert({ target: tree, parent: null, at: { type: "end" }, value: `b${index}` });
    }
    return null;
  });
  await device.fields.edges.author((group: MapGroup) => {
    for (let index = 0; index < BUCKETS; index += 1) {
      group.map.assign({ target: group.root, key: `b${index}`, value: group.map() });
    }
    return null;
  });
  const tree = await device.tree();
  const roots = await device.nodes();
  const shards = await Promise.all(
    Array.from({ length: BUCKETS }, async (_, index) =>
      ref((await device.fields.edges.root.get({ key: `b${index}` }))?.value, "map"),
    ),
  );
  for (let start = 0; start < count; start += CHUNK) {
    const end = Math.min(count, start + CHUNK);
    await device.fields.hierarchy.author((group: MapGroup) => {
      for (let index = start; index < end; index += 1) {
        const parent = roots.get(bucket(node(index)))?.id;
        group.tree.insert({
          target: tree.id,
          parent: forged(parent),
          at: { type: "end" },
          value: node(index),
        });
      }
      return null;
    });
    await device.fields.edges.author((group: MapGroup) => {
      for (let index = start; index < end; index += 1) {
        const shard = shards[index % BUCKETS] ?? fail();
        group.map.assign({ target: shard.id, key: node(index), value: group.set() });
      }
      return null;
    });
  }
}

async function link(device: Device, from: string, to: string) {
  const links = await device.links(from);
  return (group: MapGroup) => {
    group.set.add({ target: links.id, value: to });
    return null;
  };
}

async function unlink(device: Device, from: string, to: string) {
  const links = await device.links(from);
  return (group: MapGroup) => {
    group.set.retract({ target: links.id, value: to });
    return null;
  };
}

async function place(device: Device, id: string, under: string) {
  const tree = await device.tree();
  const nodes = await device.nodes();
  const moved = nodes.get(id)?.id ?? fail();
  const parent = nodes.get(under)?.id ?? fail();
  return (group: MapGroup) => {
    group.tree.move({
      target: tree.id,
      node: forged(moved),
      parent: forged(parent),
      at: { type: "end" },
    });
    return null;
  };
}

/** Delete a node: retire its edge set and retract its tree node, as one transaction. */
async function remove(device: Device, id: string) {
  const shard = ref((await device.fields.edges.root.get({ key: bucket(id) }))?.value, "map");
  const tree = await device.tree();
  const target = (await device.nodes()).get(id)?.id ?? fail();
  const transaction = new Transaction(new Mutations(device));
  const edges = await transaction.stage(device.fields.edges, (group: MapGroup) => {
    group.map.retract({ target: shard.id, key: id });
    return null;
  });
  const hierarchy = await transaction.stage(device.fields.hierarchy, (group: MapGroup) => {
    group.tree.retract({ target: tree.id, node: forged(target) });
    return null;
  });
  return () => transaction.commit(relink, { edges: edges.update, hierarchy: hierarchy.update });
}

/** The job's subtree move with its relink, as one transaction across both fields. */
async function adopt(device: Device, id: string, under: string) {
  const moved = await place(device, id, under);
  const linked = await link(device, under, id);
  const transaction = new Transaction(new Mutations(device));
  const hierarchy = await transaction.stage(device.fields.hierarchy, moved);
  const edges = await transaction.stage(device.fields.edges, linked);
  return () => transaction.commit(relink, { hierarchy: hierarchy.update, edges: edges.update });
}

const linksOf = (value: unknown, id: string): unknown =>
  ((value as Record<string, Record<string, unknown> | undefined>)[bucket(id)] ?? {})[id];

async function inert(device: Device, field: FieldName) {
  const page = await device.fields[field].inert.list({
    paginationOpts: { numItems: 64, cursor: null },
  });
  return page.page.map((entry) => entry.reason);
}

describe("graph/reference workload", () => {
  test("devices and a job link, unlink, and move subtrees concurrently and converge with every acknowledged edge", async () => {
    const world = new World();
    const a = await Device.open("converge_a", world);
    const b = await Device.open("converge_b", world);
    const job = await Device.open("converge_job", world);
    await seed(a, 100);
    await a.fields.edges.author(await link(a, "n1", "n3"));
    await b.sync();
    await job.sync();

    await a.fields.edges.author(await link(a, "n1", "n2"));
    await b.fields.edges.author(await unlink(b, "n1", "n3"));
    await b.fields.edges.author(await link(b, "n1", "n4"));
    await (
      await adopt(job, "n5", "n6")
    )();

    for (const device of [a, b, job]) await device.sync();
    const [left, right, third] = await Promise.all([a.values(), b.values(), job.values()]);
    expect(right).toEqual(left);
    expect(third).toEqual(left);
    expect(world.component()).toEqual(left);
    expect(new Set(forged<unknown[]>(linksOf(left.edges, "n1")))).toEqual(new Set(["n2", "n4"]));
    expect(forged<unknown[]>(linksOf(left.edges, "n6"))).toEqual(["n5"]);
    const nodes = await a.nodes();
    expect(nodes.get("n5")?.parent).toEqual(nodes.get("n6")?.id);
    for (const device of [a, b, job]) await device.close();
  });

  test("a link into a node deleted concurrently is inert as targetNotLive everywhere, and a link after seeing the delete is refused", async () => {
    const world = new World();
    const a = await Device.open("dangle_a", world);
    const b = await Device.open("dangle_b", world);
    await seed(a, 16);
    await b.sync();

    await (
      await remove(a, "n7")
    )();
    await b.fields.edges.author(await link(b, "n7", "n8"));
    await a.sync();
    await b.sync();
    const [left, right] = await Promise.all([a.values(), b.values()]);
    expect(right).toEqual(left);
    expect(world.component()).toEqual(left);
    expect(linksOf(left.edges, "n7")).toBeUndefined();
    expect((await a.nodes()).has("n7")).toBe(false);
    for (const device of [a, b]) expect(await inert(device, "edges")).toEqual(["targetNotLive"]);

    // The author who saw the delete holds a stale ref, which it may not write into.
    const stale = await b.links("n6");
    await (
      await remove(a, "n6")
    )();
    await b.sync();
    await expect(
      b.fields.edges.author((group: MapGroup) => {
        group.set.add({ target: stale.id, value: "n9" });
        return null;
      }),
    ).rejects.toThrow();
    for (const device of [a, b]) await device.close();
  });

  test("concurrent moves that would close a cycle converge on a forest, the losing move inert as treeCycle", async () => {
    const world = new World();
    const a = await Device.open("cycle_a", world);
    const b = await Device.open("cycle_b", world);
    await seed(a, 16);
    await b.sync();
    await a.fields.hierarchy.author(await place(a, "n1", "n2"));
    await b.fields.hierarchy.author(await place(b, "n2", "n1"));
    await a.sync();
    await b.sync();
    const [left, right] = await Promise.all([a.values(), b.values()]);
    expect(right).toEqual(left);
    expect(world.component()).toEqual(left);
    const nodes = await a.nodes();
    const one = nodes.get("n1");
    const two = nodes.get("n2");
    if (one === undefined || two === undefined) throw new Error("a node went missing");
    const under = [one.parent, two.parent];
    expect(under).not.toEqual([two.id, one.id]);
    expect(await inert(a, "hierarchy")).toEqual(await inert(b, "hierarchy"));
    expect(await inert(a, "hierarchy")).toContain("treeCycle");
    for (const device of [a, b]) await device.close();
  });

  test("a container token from one field is refused by another at authoring", async () => {
    const world = new World();
    const a = await Device.open("foreign_a", world);
    await seed(a, 4);
    const tree = await a.tree();
    await expect(
      a.fields.edges.author((group: MapGroup) => {
        group.map.assign({ target: forged(tree.id), key: "x", value: "y" });
        return null;
      }),
    ).rejects.toThrow();
    await a.close();
  });

  test("hosted counted cost per operation does not follow the graph's size", async () => {
    const costs: Record<number, Record<string, Cost>> = {};
    for (const size of [100, 10_000]) {
      const world = new World();
      const device = await Device.open(`cost_${size}`, world);
      await seed(device, size);
      await world.host.folds();
      const measure = async (operation: () => Promise<unknown>) => {
        await operation();
        return world.cost ?? fail();
      };
      costs[size] = {
        link: await measure(async () => device.fields.edges.author(await link(device, "n1", "n2"))),
        unlink: await measure(async () =>
          device.fields.edges.author(await unlink(device, "n1", "n2")),
        ),
        move: await measure(async () =>
          device.fields.hierarchy.author(await place(device, "n3", "n4")),
        ),
        adopt: await measure(async () => (await adopt(device, "n5", "n6"))()),
        delete: await measure(async () => (await remove(device, "n7"))()),
      };
      await device.close();
    }
    console.table(
      Object.entries(costs).flatMap(([size, measured]) =>
        Object.entries(measured).map(([operation, cost]) => ({ size, operation, ...cost })),
      ),
    );
    const small = costs[100] ?? fail();
    const large = costs[10_000] ?? fail();
    for (const operation of Object.keys(small)) {
      const [s, l] = [small[operation] ?? fail(), large[operation] ?? fail()];
      expect(l.documentsWritten, operation).toBe(s.documentsWritten);
      expect(l.documentsRead, operation).toBeLessThanOrEqual(s.documentsRead + 2);
      expect(l.bytesRead, operation).toBeLessThanOrEqual(s.bytesRead + 1_024);
    }
  }, 900_000);
});

function fail(): never {
  throw new Error("missing measurement");
}

async function effect(field: FieldName, update: ArrayBuffer, id: string): Promise<MergeEffect> {
  const frames = Update.decode(new Uint8Array(update)).frames;
  const payload = update.slice(0);
  const hash = await bytesHash(payload);
  return {
    effectId: id,
    actorId: hex(frames[0]?.actor ?? new Uint8Array(16)),
    table: "graphs",
    rowId: hosted,
    field,
    kind: "doc",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}
