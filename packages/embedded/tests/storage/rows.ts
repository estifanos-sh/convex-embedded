import { ConvexError } from "convex/values";
import { describe, expect, test } from "vitest";

import { api } from "../../src/component/_generated/api";
import { bytesHash } from "../../src/lib/hash";
import type { FieldValue } from "../../src/merge/binding";
import { Update } from "../../src/merge/frame";
import { hex } from "../../src/merge/identity";
import type { PlanGroup } from "../../src/merge/plan";
import { tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Field } from "../../src/runtime/field";
import { Staged } from "../../src/runtime/transaction";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { Host, type MergeEffect } from "../testkit/hosted";
import { opened, type Opened } from "../testkit/field";
import { branded } from "../testkit/id";
import { land, native, nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";

/**
 * The multi-row graph on devices: every node is a row with its own `links` map, whose keys name
 * the rows it links to. A device deletes a node by deleting its row; another device may be
 * authoring into that row's field, and other rows may name it.
 */
const schema: StoreSchema = {
  hash: "c".repeat(64),
  tables: [
    {
      name: "nodes",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [{ field: "links", kind: "doc", projection: { type: "any" } }],
    },
  ],
};
type MapGroup = PlanGroup<"map", FieldValue<unknown>>;
const local = (id: string) => `nodes|0000000000004000800000000000${id.slice(1).padStart(4, "0")}`;
const hostedId = (id: string) => `nodes:${id}`;

class World {
  readonly host = new Host();
  readonly log: Array<{ id: string; update: ArrayBuffer; origin: Device }> = [];
  readonly deleted = new Set<string>();
  #effects = 0;

  async publish(origin: Device, id: string, update: ArrayBuffer): Promise<void> {
    const pushed = await this.host.push([await effect(id, update, `e${(this.#effects += 1)}`)]);
    expect(pushed.result.outcome).toBe("applied");
    this.log.push({ id, update: update.slice(0), origin });
  }

  async remove(id: string): Promise<void> {
    const request = await this.host.request([]);
    await this.host.convex.mutation(api.protocol.commit, {
      request: {
        ...request,
        changes: [{ op: "del", table: "nodes", rowId: hostedId(id), plainHash: "deleted" }],
      },
    });
    this.deleted.add(id);
  }
}

class Device {
  #delivered = 0;
  readonly fields = new Map<string, Opened<unknown, "map", FieldValue<unknown>>>();

  private constructor(
    readonly store: Store<NativeStore>,
    readonly world: World,
  ) {}

  static async open(name: string, world: World, ids: readonly string[]): Promise<Device> {
    const store = await openNativeStore(nativeModule().Store, tmp(`rows_${name}.db`));
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: ids.map((id) => ({
        table: "nodes",
        id: local(id),
        data: { links: {} },
        cols: {},
        creationTime: 1,
      })),
      freshIds: ids.map((id) => ({ table: "nodes", id: local(id) })),
      idMappings: ids.map((id) => ({
        table: "nodes",
        localId: local(id),
        convexId: hostedId(id),
        mapping: "mapped" as const,
        createdTime: 1,
        updatedTime: 1,
      })),
    });
    const device = new Device(store, world);
    for (const id of ids) {
      device.fields.set(
        id,
        await opened<unknown, "map">(
          store,
          { table: "nodes", rowId: local(id), field: "links", kind: "doc" },
          async (update: ArrayBuffer) => {
            await world.publish(device, id, update);
          },
        ),
      );
    }
    return device;
  }

  field(id: string): Opened<unknown, "map", FieldValue<unknown>> {
    const held = this.fields.get(id);
    if (held === undefined) throw new Error(`no field for ${id}`);
    return held;
  }

  async land(id: string, update: ArrayBuffer): Promise<void> {
    land(this.store, { table: "nodes", rowId: local(id), field: "links" }, "doc", update);
  }

  async remove(id: string): Promise<void> {
    await this.world.remove(id);
    await this.store.commit({ docWrites: [], deletes: [{ table: "nodes", id: local(id) }] });
  }

  /** What the deployment acknowledged, and every deletion it applied, in order. */
  async sync(): Promise<void> {
    for (const id of this.world.deleted) {
      if ((await this.row(id)) !== null)
        await this.store.commit({ docWrites: [], deletes: [{ table: "nodes", id: local(id) }] });
    }
    for (; this.#delivered < this.world.log.length; this.#delivered += 1) {
      const entry = this.world.log[this.#delivered];
      if (entry === undefined || entry.origin === this || this.world.deleted.has(entry.id))
        continue;
      await this.land(entry.id, entry.update);
    }
  }

  async row(id: string): Promise<unknown> {
    return (await this.store.doc.read("nodes", local(id))) ?? null;
  }

  async links(id: string): Promise<unknown> {
    return (await this.row(id)) === null
      ? null
      : await this.store.merge.value.read({ table: "nodes", rowId: local(id), field: "links" });
  }

  async close(): Promise<void> {
    for (const field of this.fields.values()) await field.close();
    await this.store.close();
  }
}

const linkTo = (to: string) => (group: MapGroup) => {
  group.map.assign({ target: group.root, key: to, value: "edge" });
  return null;
};

describe("multi-row graph: row deletion against live references", () => {
  test("a link authored into a row another device deleted is refused as targetNotLive and never lands anywhere", async () => {
    const world = new World();
    const a = await Device.open("delete_a", world, ["n1", "n2"]);
    const b = await Device.open("delete_b", world, ["n1", "n2"]);
    await a.field("n1").author(linkTo("n2"));
    await b.sync();

    await a.remove("n1");
    await expect(b.field("n1").author(linkTo("n3"))).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError &&
        error.data.code === "EMBEDDED_INADMISSIBLE" &&
        error.data.refusal === "targetNotLive",
    );
    await b.sync();
    await a.sync();
    for (const device of [a, b]) {
      expect(await device.row("n1")).toBeNull();
      expect(await device.links("n1")).toBeNull();
    }
    // The survivor keeps authoring: the refusal spent nothing it needs.
    await b.field("n2").author(linkTo("n1"));
    await a.sync();
    expect(await a.links("n2")).toEqual(await b.links("n2"));
    for (const device of [a, b]) await device.close();
  });

  test("rows that name a deleted row keep the link as written, and every acknowledged link survives", async () => {
    const world = new World();
    const a = await Device.open("named_a", world, ["n1", "n2", "n3"]);
    const b = await Device.open("named_b", world, ["n1", "n2", "n3"]);
    await a.field("n2").author(linkTo("n1"));
    await b.field("n3").author(linkTo("n1"));
    await a.remove("n1");
    await a.sync();
    await b.sync();
    for (const device of [a, b]) {
      expect(await device.links("n2")).toEqual({ n1: "edge" });
      expect(await device.links("n3")).toEqual({ n1: "edge" });
      expect(await device.row("n1")).toBeNull();
    }
    for (const device of [a, b]) await device.close();
  });

  test("a deleted row's merge state is unreachable on the device: editing it refuses, and nothing restores the row", async () => {
    const world = new World();
    const a = await Device.open("unreachable_a", world, ["n1"]);
    await a.field("n1").author(linkTo("n2"));
    const [entry] = world.log;
    if (entry === undefined) throw new Error("nothing was acknowledged");
    await a.remove("n1");
    const staged = new Staged();
    const writer = new Writer(a.store, tables(schema), new Ids(), staged);
    await expect(
      (async () => {
        await writer.field("nodes", branded("nodes", local("n1")), "links").assign({
          key: "n3",
          value: "edge",
        });
        await writer.settle();
      })(),
    ).rejects.toSatisfy(targetNotLive);
    await a.land("n1", entry.update);
    await a.sync();
    expect(await a.row("n1")).toBeNull();
    // Retained, like the deployment's detached history: the field's manifest outlives its row.
    expect(
      await a.store.merge.manifest.read({ table: "nodes", rowId: local("n1"), field: "links" }),
    ).toBeDefined();
    await a.close();
  });
});

const targetNotLive = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "targetNotLive";

describe("field reads: a row the device does not hold answers targetNotLive", () => {
  test("a field opened on a row this device never held refuses every read", async () => {
    const world = new World();
    const a = await Device.open("unheld_a", world, ["n1"]);
    const unheld = await Field.open<unknown, "map">(native(a.store), {
      table: "nodes",
      rowId: local("n9"),
      field: "links",
      kind: "doc",
    });
    await expect(unheld.root.get({ key: "n1" })).rejects.toSatisfy(targetNotLive);
    await expect(
      unheld.root.list({ paginationOpts: { numItems: 8, cursor: null } }),
    ).rejects.toSatisfy(targetNotLive);
    await unheld.close();
    await a.close();
  });

  test("a field whose row was deleted refuses every read, though its history is retained", async () => {
    const world = new World();
    const a = await Device.open("read_deleted_a", world, ["n1"]);
    await a.field("n1").author(linkTo("n2"));
    await expect(a.field("n1").root.get({ key: "n2" })).resolves.toMatchObject({ value: "edge" });
    await a.remove("n1");
    await expect(a.field("n1").root.get({ key: "n2" })).rejects.toSatisfy(targetNotLive);
    await expect(
      a.field("n1").root.list({ paginationOpts: { numItems: 8, cursor: null } }),
    ).rejects.toSatisfy(targetNotLive);
    await a.close();
  });
});

async function effect(id: string, update: ArrayBuffer, effectId: string): Promise<MergeEffect> {
  const frames = Update.decode(new Uint8Array(update)).frames;
  const payload = update.slice(0);
  const hash = await bytesHash(payload);
  return {
    effectId,
    actorId: hex(frames[0]?.actor ?? new Uint8Array(16)),
    table: "nodes",
    rowId: hostedId(id),
    field: "links",
    kind: "doc",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}
