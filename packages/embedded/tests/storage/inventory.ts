import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import { describe, expect, onTestFinished, test } from "vitest";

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
import { native, nativeModule, openNativeStore, seedActors } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";
import { forged } from "../testkit/value";

/**
 * The reservation/inventory workload. One `stock` field holds, per SKU, a count of units on hand
 * and a version entry; a `reservations` map holds each reservation by its identity.
 *
 * - Restock and return add units: a count only grows under them, so they merge without
 *   coordination and never make a reservation unsafe.
 * - A reservation decrements a count, and a decrement is safe only against the count it saw. It
 *   requires the SKU's version entry it observed and replaces it, so of two reservations standing
 *   on one observed count, admission keeps exactly the first; it also requires its own identity
 *   absent, so one identity is reserved once.
 * - A cancellation requires the reservation entry it observed, so units come back once.
 *
 * The hosted component is the only acknowledger: a device's state holds only acknowledged groups.
 */
const schema: StoreSchema = {
  hash: "f".repeat(64),
  tables: [
    {
      name: "inventory",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [{ field: "stock", kind: "doc", projection: { type: "any" } }],
    },
  ],
};
const rowId = "inventory|00000000000040008000000000000001";
const hosted = "inventory:i1";
const row = branded("inventory", rowId);
/** Operations per SKU in the seed: create, place, add, version. Under the 256-operation bound. */
const CHUNK = 50;
/**
 * SKUs are sharded across buckets: a field projects into its row as a Convex value, and a Convex
 * object holds at most 1024 fields.
 */
const BUCKETS = 64;
const sku = (index: number) => `s${index}`;
const bucketOf = (id: string) => `b${Number(id.slice(1)) % BUCKETS}`;
const version = (id: string) => `v:${id}`;
const RESERVATIONS = "reservations";

type Forwarded = { stock?: ArrayBuffer };
const reserveMutation = makeFunctionReference<"mutation", Forwarded, null>("inventory:reserve");
type StockGroup = PlanGroup<"map", FieldValue<unknown>>;

/** A viewer may not change stock at all; the rule is ordinary code in the mutation handler. */
type Role = "clerk" | "viewer";
function authorize(role: Role): void {
  if (role === "viewer") throw new Error("a viewer may not change stock");
}

class Mutations implements TransactionClient {
  constructor(
    private readonly device: Device,
    private readonly role: Role,
  ) {}

  async mutation<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result> {
    expect(getFunctionName(mutation)).toBe(getFunctionName(reserveMutation));
    const { stock } = forged<Forwarded>(args);
    if (stock === undefined) throw new Error("nothing forwarded");
    authorize(this.role);
    await this.device.world.publish(this.device, stock);
    await this.device.land(stock);
    return forged<Result>(null);
  }
}

/** The deployment: an update is acknowledged when the component applies it, and only then logged. */
class World {
  readonly host = new Host();
  readonly log: Array<{ update: ArrayBuffer; origin: Device }> = [];
  cost: Cost | undefined;
  #effects = 0;

  async publish(origin: Device, update: ArrayBuffer): Promise<void> {
    const carried = await effect(update.slice(0), `effect:${(this.#effects += 1)}`);
    const pushed = await this.host.push([carried]);
    expect(pushed.result.outcome).toBe("applied");
    this.cost = pushed.cost;
    this.log.push({ update: update.slice(0), origin });
  }

  /** The stock value as the component's engine folds the whole acknowledged log. */
  component(): unknown {
    const engine = hostedOf(this.log.map(({ update }) => update));
    for (const { update } of this.log) engine.replay(update);
    return engine.materialize("doc");
  }

  async groups(): Promise<number> {
    return await this.host.convex.run(async (ctx) => {
      const held = await ctx.db
        .query("fields")
        .withIndex("by_table_and_rowid_and_field", (q) =>
          q.eq("table", "inventory").eq("rowId", hosted).eq("field", "stock"),
        )
        .unique();
      if (held === null) return 0;
      return (
        await ctx.db
          .query("groups")
          .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
            q.eq("fieldId", held._id).eq("epoch", held.epoch),
          )
          .collect()
      ).length;
    });
  }
}

class Device {
  #delivered = 0;

  private constructor(
    readonly store: Store<NativeStore>,
    readonly world: World,
    readonly stock: Field<unknown, "map">,
  ) {}

  static async open(name: string, world: World): Promise<Device> {
    const store = await openNativeStore(nativeModule().Store, tmp(`inventory_${name}.db`));
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: [
        { table: "inventory", id: rowId, data: { stock: {} }, cols: {}, creationTime: 1 },
      ],
      freshIds: [{ table: "inventory", id: rowId }],
      idMappings: [
        {
          table: "inventory",
          localId: rowId,
          convexId: hosted,
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    const holder: { device?: Device } = {};
    const apply = async (update: ArrayBuffer) => {
      const device = holder.device;
      if (device === undefined) throw new Error("device is not open");
      await world.publish(device, update);
      await device.land(update);
    };
    const stock = await Field.open<unknown, "map">(
      native(store),
      { table: "inventory", rowId, field: "stock", kind: "doc" },
      apply,
    );
    const device = new Device(store, world, stock);
    holder.device = device;
    return device;
  }

  async land(update: ArrayBuffer): Promise<void> {
    const staged = new Staged();
    const writer = new Writer(this.store, tables(schema), new Ids(), staged);
    await writer.field.merge("inventory", row, "stock", { update });
    await this.store.commit(staged.batch());
  }

  async sync(): Promise<void> {
    for (; this.#delivered < this.world.log.length; this.#delivered += 1) {
      const entry = this.world.log[this.#delivered];
      if (entry === undefined || entry.origin === this) continue;
      await this.land(entry.update);
    }
  }

  async value(): Promise<unknown> {
    return await this.store.merge.value.read({ table: "inventory", rowId, field: "stock" });
  }

  async map(key: string): Promise<ContainerRef<unknown, "map">> {
    return ref((await this.stock.root.get({ key }))?.value, "map");
  }

  async entry(map: ContainerRef<unknown, "map">, key: string): Promise<FieldValue<unknown> | null> {
    const held = await this.stock.container.get({ ref: map });
    if (!held || held.state !== "active") throw new Error("map is not active");
    return (await held.handle.get({ key }))?.value ?? null;
  }

  async units(id: string): Promise<{ count: ContainerRef<unknown, "count">; units: bigint }> {
    const count = ref(await this.entry(await this.map(bucketOf(id)), id), "count");
    const held = await this.stock.container.get({ ref: count });
    if (!held || held.state !== "active") throw new Error("count is not active");
    return { count, units: await held.handle.get() };
  }

  async close(): Promise<void> {
    await this.stock.close();
    await this.store.close();
  }
}

/** One device creates the buckets, the reservations map, and `count` SKUs of `units` each. */
async function seed(device: Device, count: number, units: bigint): Promise<void> {
  await device.stock.author((group: StockGroup) => {
    for (let index = 0; index < BUCKETS; index += 1)
      group.map.assign({ target: group.root, key: `b${index}`, value: group.map() });
    group.map.assign({ target: group.root, key: RESERVATIONS, value: group.map() });
    return null;
  });
  const buckets = await Promise.all(
    Array.from({ length: BUCKETS }, (_, index) => device.map(`b${index}`)),
  );
  for (let start = 0; start < count; start += CHUNK) {
    const end = Math.min(count, start + CHUNK);
    await device.stock.author((group: StockGroup) => {
      for (let index = start; index < end; index += 1) {
        const bucket = buckets[index % BUCKETS] ?? fail();
        const counter = group.count();
        group.map.assign({ target: bucket.id, key: sku(index), value: counter });
        group.count.add({ target: counter, delta: units });
        group.map.assign({ target: bucket.id, key: version(sku(index)), value: "seed" });
      }
      return null;
    });
  }
}

/**
 * Reserve `quantity` of `id` as reservation `rid`, standing on the version and the units this
 * device sees; `undefined` when it sees too few units to reserve at all.
 */
async function reservation(device: Device, id: string, quantity: bigint, rid: string) {
  const bucket = await device.map(bucketOf(id));
  const reservations = await device.map(RESERVATIONS);
  const seen = await device.stock.observation.get({ map: bucket, key: version(id) });
  const unused = await device.stock.observation.get({ map: reservations, key: rid });
  const { count, units } = await device.units(id);
  if (units < quantity) return undefined;
  return (group: StockGroup) => {
    group.require(seen, "operation");
    group.require(unused, "operation");
    group.map.assign({ target: bucket.id, key: version(id), value: rid });
    group.count.add({ target: count.id, delta: -quantity });
    group.map.assign({ target: reservations.id, key: rid, value: `held:${id}:${quantity}` });
    return null;
  };
}

/** Cancel reservation `rid`, standing on the entry this device sees; units come back once. */
async function cancellation(device: Device, rid: string) {
  const reservations = await device.map(RESERVATIONS);
  const seen = await device.stock.observation.get({ map: reservations, key: rid });
  const held = await device.entry(reservations, rid);
  if (typeof held !== "string" || !held.startsWith("held:")) return undefined;
  const [, id = fail(), quantity = fail()] = held.split(":");
  const { count } = await device.units(id);
  return (group: StockGroup) => {
    group.require(seen, "operation");
    group.map.assign({ target: reservations.id, key: rid, value: `cancelled:${id}:${quantity}` });
    group.count.add({ target: count.id, delta: BigInt(quantity) });
    return null;
  };
}

/** A restock or return: units only grow, so it needs no requirement. */
async function restock(device: Device, id: string, quantity: bigint) {
  const { count } = await device.units(id);
  return (group: StockGroup) => {
    group.count.add({ target: count.id, delta: quantity });
    return null;
  };
}

/** Stage `plan` now, commit it later: the device's offline queue of one reservation. */
async function staged(device: Device, plan: (group: StockGroup) => null, role: Role = "clerk") {
  const transaction = new Transaction(new Mutations(device, role));
  const stock = await transaction.stage(device.stock, plan);
  return () => transaction.commit(reserveMutation, { stock: stock.update });
}

const refused = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "requirementNotHeld";

type Stock = Record<string, Record<string, unknown>>;
const unitsOf = (value: unknown, id: string) =>
  Number(((value as Stock)[bucketOf(id)] ?? {})[id] ?? Number.NaN);
const reservationsOf = (value: unknown) =>
  ((value as Record<string, unknown>)[RESERVATIONS] ?? {}) as Record<string, string>;

describe("reservation/inventory workload", () => {
  test("concurrent last-unit reservations: exactly one wins, and the refused one lands nothing", async () => {
    const world = new World();
    const a = await Device.open("last_a", world);
    const b = await Device.open("last_b", world);
    await seed(a, 4, 1n);
    await b.sync();

    // Both devices stage offline against the one unit they both see.
    const first = await staged(a, (await reservation(a, "s1", 1n, "r-a")) ?? fail());
    const second = await staged(b, (await reservation(b, "s1", 1n, "r-b")) ?? fail());
    await first();
    const groups = await world.groups();
    const before = await b.value();
    await expect(second()).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await b.value()).toEqual(before);

    await b.sync();
    const value = await b.value();
    expect(unitsOf(value, "s1")).toBe(0);
    expect(reservationsOf(value)).toEqual({ "r-a": "held:s1:1" });
    expect(await reservation(b, "s1", 1n, "r-b2")).toBeUndefined();
    expect(world.component()).toEqual(value);
    await a.close();
    await b.close();
  });

  test("devices, offline queues, and a restocking job never acknowledge a reservation beyond stock", async () => {
    const world = new World();
    const devices = await Promise.all(
      ["d0", "d1", "d2"].map((name) => Device.open(`fuzz_${name}`, world)),
    );
    const job = await Device.open("fuzz_job", world);
    const skus = 3;
    await seed(devices[0] ?? fail(), skus, 2n);
    for (const device of [...devices.slice(1), job]) await device.sync();

    let state = 0x2545f491_4f6cdd1dn;
    const draw = (bound: number) => {
      state ^= (state << 13n) & 0xffff_ffff_ffff_ffffn;
      state ^= state >> 7n;
      state ^= (state << 17n) & 0xffff_ffff_ffff_ffffn;
      return Number(state % BigInt(bound));
    };
    const queued = new Map<Device, () => Promise<unknown>>();
    const outcomes = { reserved: 0, refused: 0, cancelled: 0, restocked: 0, declined: 0 };
    let initial = 0n;
    for (let index = 0; index < skus; index += 1) initial += 2n;
    let rid = 0;

    /** The law after every acknowledged write: no count below zero, and units balance. */
    const check = () => {
      const value = world.component();
      let restocked = 0n;
      let held = 0n;
      for (let index = 0; index < skus; index += 1)
        expect(unitsOf(value, sku(index)), `units of ${sku(index)}`).toBeGreaterThanOrEqual(0);
      for (const entry of Object.values(reservationsOf(value)))
        if (entry.startsWith("held:")) held += BigInt(entry.split(":")[2] ?? "0");
      for (const { origin } of world.log) if (origin === job) restocked += 1n;
      let total = 0n;
      for (let index = 0; index < skus; index += 1) total += BigInt(unitsOf(value, sku(index)));
      expect(total + held).toBe(initial + restocked);
    };

    for (let step = 0; step < 400; step += 1) {
      const device = devices[draw(devices.length)] ?? fail();
      const pending = queued.get(device);
      switch (draw(6)) {
        case 0:
        case 1: {
          if (pending !== undefined) break;
          const plan = await reservation(
            device,
            sku(draw(skus)),
            BigInt(1 + draw(2)),
            `r${(rid += 1)}`,
          );
          if (plan === undefined) {
            outcomes.declined += 1;
            break;
          }
          queued.set(device, await staged(device, plan));
          break;
        }
        case 2: {
          if (pending === undefined) break;
          queued.delete(device);
          try {
            await pending();
            outcomes.reserved += 1;
          } catch (error) {
            expect(error).toSatisfy(refused);
            outcomes.refused += 1;
          }
          check();
          break;
        }
        case 3: {
          if (pending !== undefined) break;
          const held = Object.entries(reservationsOf(await device.value())).filter(([, entry]) =>
            entry.startsWith("held:"),
          );
          const target = held[draw(Math.max(held.length, 1))];
          if (target === undefined) break;
          const plan = await cancellation(device, target[0]);
          if (plan === undefined) break;
          try {
            await device.stock.author(plan);
            outcomes.cancelled += 1;
          } catch (error) {
            expect(error).toSatisfy(refused);
            outcomes.refused += 1;
          }
          check();
          break;
        }
        case 4: {
          if (draw(4) !== 0) break;
          await job.sync();
          await job.stock.author(await restock(job, sku(draw(skus)), 1n));
          outcomes.restocked += 1;
          check();
          break;
        }
        default:
          if (pending === undefined) await device.sync();
      }
    }
    for (const [device, pending] of queued) {
      queued.delete(device);
      await pending().catch((error: unknown) => expect(error).toSatisfy(refused));
      check();
    }
    for (const device of [...devices, job]) await device.sync();
    const values = await Promise.all([...devices, job].map((device) => device.value()));
    for (const value of values) expect(value).toEqual(world.component());
    console.info("inventory outcomes", JSON.stringify(outcomes));
    expect(outcomes.reserved).toBeGreaterThan(0);
    expect(outcomes.refused).toBeGreaterThan(0);
    for (const device of [...devices, job]) await device.close();
  }, 300_000);

  test("a cancellation returns units once, and a second cancellation of it is refused", async () => {
    const world = new World();
    const a = await Device.open("cancel_a", world);
    const b = await Device.open("cancel_b", world);
    await seed(a, 2, 3n);
    await a.stock.author((await reservation(a, "s0", 2n, "r1")) ?? fail());
    await b.sync();
    const first = await staged(a, (await cancellation(a, "r1")) ?? fail());
    const second = await staged(b, (await cancellation(b, "r1")) ?? fail());
    await first();
    const groups = await world.groups();
    await expect(second()).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    await b.sync();
    const value = await b.value();
    expect(unitsOf(value, "s0")).toBe(3);
    expect(reservationsOf(value)).toEqual({ r1: "cancelled:s0:2" });
    await a.close();
    await b.close();
  });

  test("undo hides exactly the reservation it undoes; one standing on it is refused, then resolves", async () => {
    const world = new World();
    const a = await Device.open("undo_a", world);
    const b = await Device.open("undo_b", world);
    await seed(a, 2, 3n);
    await b.sync();
    const start = await a.value();

    const reserved = await a.stock.author((await reservation(a, "s0", 2n, "r1")) ?? fail());
    await b.sync();
    const standing = await staged(b, (await reservation(b, "s0", 1n, "r2")) ?? fail());
    await a.stock.group.visibility.assign({ targetGroupId: reserved.id, visible: false });
    await a.sync();
    expect(await a.value()).toEqual(start);

    const groups = await world.groups();
    await expect(standing()).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    await b.sync();
    expect(await b.value()).toEqual(start);
    await b.stock.author((await reservation(b, "s0", 1n, "r2")) ?? fail());

    for (const device of [a, b]) await device.sync();
    const value = await a.value();
    expect(await b.value()).toEqual(value);
    expect(value).toEqual(world.component());
    expect(unitsOf(value, "s0")).toBe(2);
    expect(unitsOf(value, "s1")).toBe(3);
    expect(reservationsOf(value)).toEqual({ r2: "held:s0:1" });
    await a.close();
    await b.close();
  });

  test("the role rule refuses a viewer's reservation, and it lands nothing", async () => {
    const world = new World();
    const viewer = await Device.open("viewer", world);
    await seed(viewer, 2, 1n);
    const groups = await world.groups();
    const before = await viewer.value();
    const attempt = await staged(
      viewer,
      (await reservation(viewer, "s0", 1n, "rv")) ?? fail(),
      "viewer",
    );
    await expect(attempt()).rejects.toThrow(/viewer may not change stock/);
    expect(await world.groups()).toBe(groups);
    expect(await viewer.value()).toEqual(before);
    await viewer.close();
  });

  test("hosted counted cost per reservation, cancellation, and restock does not follow the SKU count", async () => {
    const costs: Record<number, Record<string, Cost>> = {};
    // Identities decide which pages an operation reads, so each size draws the same actors.
    onTestFinished(() => seedActors());
    for (const size of [100, 1_000]) {
      seedActors(1n);
      const world = new World();
      const device = await Device.open(`cost_${size}`, world);
      await seed(device, size, 5n);
      await world.host.folds();
      const measure = async (operation: () => Promise<unknown>) => {
        await operation();
        return world.cost ?? fail();
      };
      costs[size] = {
        restock: await measure(async () => device.stock.author(await restock(device, "s2", 1n))),
        reserve: await measure(async () =>
          device.stock.author((await reservation(device, "s1", 1n, "r1")) ?? fail()),
        ),
        cancel: await measure(async () =>
          device.stock.author((await cancellation(device, "r1")) ?? fail()),
        ),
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
    for (const operation of ["restock", "reserve", "cancel"]) {
      const [s, l] = [small[operation] ?? fail(), large[operation] ?? fail()];
      expect(l.documentsWritten, operation).toBe(s.documentsWritten);
      expect(l.documentsRead, operation).toBeLessThanOrEqual(s.documentsRead + 2);
      expect(l.bytesRead, operation).toBeLessThanOrEqual(s.bytesRead + 1_024);
    }
  }, 900_000);
});

function fail(): never {
  throw new Error("missing value");
}

async function effect(update: ArrayBuffer, id: string): Promise<MergeEffect> {
  const frames = Update.decode(new Uint8Array(update)).frames;
  const payload = update.slice(0);
  const hash = await bytesHash(payload);
  return {
    effectId: id,
    actorId: hex(frames[0]?.actor ?? new Uint8Array(16)),
    table: "inventory",
    rowId: hosted,
    field: "stock",
    kind: "doc",
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}
