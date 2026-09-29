import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import { describe, expect, onTestFinished, test } from "vitest";

import { hostedOf } from "../testkit/merge/lineage";
import { bytesHash } from "../../src/lib/hash";
import type { ContainerRef, FieldValue, SequenceEntry } from "../../src/merge/binding";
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
import type { MergeFieldPort, StoreSchema } from "../../src/storage/types";
import { Host, type Cost, type MergeEffect } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { ref } from "../testkit/merge/container";
import { native, nativeModule, openNativeStore, seedActors } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";
import { forged } from "../testkit/value";

/**
 * The spreadsheet workload. One `sheet` field holds the row order and the column order as
 * sequences whose elements carry stable labels, and the cells as maps keyed `row|column` by those
 * labels, sharded so each projects under Convex's field bound. A move changes an element's place,
 * never its identity, so a cell keyed by labels follows its row and column wherever they move.
 * A formula requires the range of rows it read and every cell it read, so it lands only on the
 * values it was computed from.
 */
const schema: StoreSchema = {
  hash: "d".repeat(64),
  tables: [
    {
      name: "sheets",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "sheet", kind: "doc", projection: { type: "any" }, paged: true },
        { field: "summary", kind: "doc", projection: { type: "any" } },
      ],
    },
  ],
};
const rowId = "sheets|00000000000040008000000000000001";
const hosted = "sheets:s1";
const row = branded("sheets", rowId);
const FIELDS = ["sheet", "summary"] as const;
type FieldName = (typeof FIELDS)[number];
type Forwarded = Partial<Record<FieldName, ArrayBuffer>>;
const action = makeFunctionReference<"mutation", Forwarded, null>("sheets:action");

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
 * Rows or cells per seed group, under the 256-operation group bound. An operation's host reads
 * include the groups it names (its anchor's, its container's) and its actor's previous group, so
 * the seed keeps the same group size at every sheet size: the cost compared is the sheet's, not
 * the seed's chunking.
 */
const CHUNK = 50;
/** Cell shards: a Convex object holds at most 1024 fields. */
const SHARDS = 64;
const shard = (label: string) => `c${Number(label.slice(1)) % SHARDS}`;
const cellKey = (rowLabel: string, column: string) => `${rowLabel}|${column}`;
/** A row or column label: every element of either order carries a string. */
const label = (value: FieldValue<unknown>): string => (typeof value === "string" ? value : fail());
type SheetGroup = PlanGroup<"map", FieldValue<unknown>>;
type Entry = SequenceEntry<unknown, FieldValue<unknown>>;

/** Calls into the store's merge port, and the bytes they answered: a device read's counted work. */
class Counted {
  calls = 0;
  bytes = 0;

  port(port: MergeFieldPort): MergeFieldPort {
    const wrap = <T extends object>(target: T): T =>
      new Proxy(target, {
        get: (object, key, receiver) => {
          const value: unknown = Reflect.get(object, key, receiver);
          if (typeof value === "function") {
            return (...args: unknown[]) => {
              this.calls += 1;
              const result: unknown = Reflect.apply(value, object, args);
              if (result instanceof Promise)
                return result.then((answer: unknown) => {
                  this.bytes += size(answer);
                  return answer;
                });
              return typeof result === "object" && result !== null ? wrap(result) : result;
            };
          }
          return typeof value === "object" && value !== null ? wrap(value) : value;
        },
      });
    return wrap(port);
  }
}

function size(value: unknown): number {
  return (
    JSON.stringify(value, (_key, item: unknown) =>
      item instanceof ArrayBuffer
        ? item.byteLength
        : typeof item === "bigint"
          ? item.toString()
          : item,
    )?.length ?? 0
  );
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

  component(field: FieldName = "sheet"): unknown {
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
            q.eq("table", "sheets").eq("rowId", hosted).eq("field", field),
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

  /** The bytes of the sheet's newest checkpoint: what folding it reads whole. */
  async checkpoint(): Promise<number> {
    const fieldId = await this.host.fieldId({ table: "sheets", rowId: hosted, field: "sheet" });
    return await this.host.convex.run(async (ctx) => {
      const [checkpoint] = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", fieldId).eq("epoch", 0),
        )
        .order("desc")
        .take(1);
      return checkpoint?.bytes ?? 0;
    });
  }
}

class Device {
  #delivered = 0;

  private constructor(
    readonly store: Store<NativeStore>,
    readonly world: World,
    readonly sheet: Field<unknown, "map">,
    readonly counted: Counted,
    readonly summary: Field<unknown, "map">,
  ) {}

  static async open(name: string, world: World): Promise<Device> {
    const store = await openNativeStore(nativeModule().Store, tmp(`spreadsheet_${name}.db`));
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: [
        { table: "sheets", id: rowId, data: { sheet: {}, summary: {} }, cols: {}, creationTime: 1 },
      ],
      freshIds: [{ table: "sheets", id: rowId }],
      idMappings: [
        {
          table: "sheets",
          localId: rowId,
          convexId: hosted,
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    const holder: { device?: Device } = {};
    const counted = new Counted();
    const open = (field: FieldName) =>
      Field.open<unknown, "map">(
        counted.port(native(store)),
        { table: "sheets", rowId, field, kind: "doc" },
        async (update) => {
          const device = holder.device ?? fail();
          await world.publish(device, { [field]: update });
          await device.land({ [field]: update });
        },
      );
    const device = new Device(store, world, await open("sheet"), counted, await open("summary"));
    holder.device = device;
    return device;
  }

  async land(updates: Forwarded): Promise<void> {
    const staged = new Staged();
    const writer = new Writer(this.store, tables(schema), new Ids(), staged);
    for (const field of FIELDS) {
      const update = updates[field];
      if (update !== undefined) await writer.field.merge("sheets", row, field, { update });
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

  async value(field: FieldName = "sheet"): Promise<unknown> {
    return await this.store.merge.value.read({ table: "sheets", rowId, field });
  }

  async container<K extends "map" | "sequence">(key: string, kind: K) {
    const target = ref((await this.sheet.root.get({ key }))?.value, kind);
    const held = await this.sheet.container.get({ ref: target });
    if (!held || held.state !== "active") throw new Error(`${key} is not active`);
    return { target, handle: held.handle };
  }

  /** `count` entries of the `rows` or `cols` order from `index`, found by rank. */
  async page(order: "rows" | "cols", index: number, count: number): Promise<Entry[]> {
    const { handle } = await this.container(order, "sequence");
    const position = await handle.position.capture({ index: BigInt(index), affinity: "right" });
    const page = await handle.list({ position, paginationOpts: { numItems: count, cursor: null } });
    return page.page as Entry[];
  }

  async all(order: "rows" | "cols"): Promise<Entry[]> {
    const { handle } = await this.container(order, "sequence");
    const entries: Entry[] = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await handle.list({ paginationOpts: { numItems: 64, cursor } });
      entries.push(...(page.page as Entry[]));
      if (page.isDone) return entries;
      cursor = page.continueCursor;
    }
  }

  async entry(label: string, order: "rows" | "cols" = "rows"): Promise<Entry> {
    return (await this.all(order)).find(({ value }) => value === label) ?? fail();
  }

  async cell(rowLabel: string, column: string): Promise<FieldValue<unknown> | null> {
    const { handle } = await this.container(shard(rowLabel), "map");
    return (await handle.get({ key: cellKey(rowLabel, column) }))?.value ?? null;
  }

  async close(): Promise<void> {
    await this.sheet.close();
    await this.summary.close();
    await this.store.close();
  }
}

/** The rows `r0…`, the columns `k0…`, and a value in column `k0` of every row. */
async function seed(device: Device, rows: number, columns: number): Promise<void> {
  await device.sheet.author((group: SheetGroup) => {
    group.map.assign({ target: group.root, key: "rows", value: group.sequence() });
    group.map.assign({ target: group.root, key: "cols", value: group.sequence() });
    for (let index = 0; index < SHARDS; index += 1)
      group.map.assign({ target: group.root, key: `c${index}`, value: group.map() });
    return null;
  });
  const orders = {
    rows: (await device.container("rows", "sequence")).target,
    cols: (await device.container("cols", "sequence")).target,
  };
  const shards = await Promise.all(
    Array.from(
      { length: SHARDS },
      async (_, index) => (await device.container(`c${index}`, "map")).target,
    ),
  );
  await device.sheet.author((group: SheetGroup) => {
    for (let index = 0; index < columns; index += 1)
      group.sequence.insert({ target: orders.cols.id, at: { type: "end" }, value: `k${index}` });
    return null;
  });
  for (let start = 0; start < rows; start += CHUNK) {
    const end = Math.min(rows, start + CHUNK);
    await device.sheet.author((group: SheetGroup) => {
      for (let index = start; index < end; index += 1)
        group.sequence.insert({ target: orders.rows.id, at: { type: "end" }, value: `r${index}` });
      return null;
    });
    await device.sheet.author((group: SheetGroup) => {
      for (let index = start; index < end; index += 1)
        group.map.assign({
          target: (shards[index % SHARDS] ?? fail()).id,
          key: cellKey(`r${index}`, "k0"),
          value: index,
        });
      return null;
    });
  }
}

async function shardOf(device: Device, rowLabel: string): Promise<ContainerRef<unknown, "map">> {
  return (await device.container(shard(rowLabel), "map")).target;
}

/** Set one cell; `guarded` requires its row still where the author saw it. */
async function edit(
  device: Device,
  rowLabel: string,
  column: string,
  value: string | number,
  guarded = false,
) {
  const cells = await shardOf(device, rowLabel);
  const rows = (await device.container("rows", "sequence")).target;
  const seen = guarded
    ? await device.sheet.observation.get({
        sequence: rows,
        element: (await device.entry(rowLabel)).id,
      })
    : undefined;
  return (group: SheetGroup) => {
    if (seen !== undefined) group.require(seen, "operation");
    group.map.assign({ target: cells.id, key: cellKey(rowLabel, column), value });
    return null;
  };
}

/** Insert row `label` after the row at `index`, or first. */
async function insertRow(device: Device, index: number | undefined, label: string) {
  const rows = (await device.container("rows", "sequence")).target;
  const after = index === undefined ? undefined : (await device.page("rows", index, 1))[0];
  return (group: SheetGroup) => {
    group.sequence.insert({
      target: rows.id,
      at: after === undefined ? { type: "start" } : { type: "after", anchor: after.positionId },
      value: label,
    });
    return null;
  };
}

async function moveRow(device: Device, element: Entry, index: number | undefined) {
  const rows = (await device.container("rows", "sequence")).target;
  const after = index === undefined ? undefined : (await device.page("rows", index, 1))[0];
  return (group: SheetGroup) => {
    group.sequence.move({
      target: rows.id,
      element: element.id,
      at: after === undefined ? { type: "start" } : { type: "after", anchor: after.positionId },
    });
    return null;
  };
}

async function remove(device: Device, order: "rows" | "cols", element: Entry) {
  const target = (await device.container(order, "sequence")).target;
  return (group: SheetGroup) => {
    group.sequence.retract({ target: target.id, element: element.id });
    return null;
  };
}

async function insertColumn(device: Device, label: string) {
  const cols = (await device.container("cols", "sequence")).target;
  return (group: SheetGroup) => {
    group.sequence.insert({ target: cols.id, at: { type: "end" }, value: label });
    return null;
  };
}

/**
 * `SUM` of column `column` over the rows at `[from, to)` into cell `target|column`, requiring the
 * range of rows and every cell it read.
 */
async function formula(device: Device, from: number, to: number, column: string, target: string) {
  const { target: rows, handle } = await device.container("rows", "sequence");
  const range = {
    from: await handle.position.capture({ index: BigInt(from), affinity: "left" }),
    to: await handle.position.capture({ index: BigInt(to), affinity: "right" }),
  };
  const members = await device.sheet.observation.get({ sequence: rows, range });
  const read = await device.page("rows", from, to - from);
  const cells = await Promise.all(
    read.map(async ({ value }) => {
      const name = label(value);
      const map = await shardOf(device, name);
      return {
        seen: await device.sheet.observation.get({ map, key: cellKey(name, column) }),
        value: Number((await device.cell(name, column)) ?? 0),
      };
    }),
  );
  const into = await shardOf(device, target);
  const labels = read.map(({ value }) => label(value));
  const sum = cells.reduce((total, { value }) => total + value, 0);
  return {
    sum,
    plan: (group: SheetGroup) => {
      group.require(members, "members");
      for (const { seen } of cells) group.require(seen, "operation");
      group.map.assign({
        target: into.id,
        key: cellKey(target, column),
        value: { formula: `SUM(${labels.join(",")};${column})`, value: sum },
      });
      return null;
    },
  };
}

const refused = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "requirementNotHeld";

type Sheet = Record<string, unknown>;
const labels = (value: unknown, order: "rows" | "cols") =>
  ((value as Sheet)[order] as unknown[] | undefined) ?? [];
const cells = (value: unknown): Record<string, unknown> =>
  Object.assign(
    {},
    ...Array.from(
      { length: SHARDS },
      (_, index) => ((value as Sheet)[`c${index}`] ?? {}) as Record<string, unknown>,
    ),
  );
/** Cells whose row or column is no longer in the sheet: retained, and listed rather than lost. */
const orphans = (value: unknown) => {
  const rows = new Set(labels(value, "rows").map(String));
  const cols = new Set(labels(value, "cols").map(String));
  return Object.keys(cells(value))
    .filter((key) => {
      const [rowLabel = "", column = ""] = key.split("|");
      return !rows.has(rowLabel) || !cols.has(column);
    })
    .sort();
};

describe("spreadsheet workload", () => {
  test("concurrent edits, moves, inserts, and deletes converge, and identities survive moves", async () => {
    const world = new World();
    const a = await Device.open("converge_a", world);
    const b = await Device.open("converge_b", world);
    const job = await Device.open("converge_job", world);
    await seed(a, 20, 3);
    await b.sync();
    await job.sync();
    const before = await a.entry("r5");

    await a.sheet.author(await moveRow(a, before, undefined));
    await a.sheet.author(await remove(a, "rows", await a.entry("r7")));
    await b.sheet.author(await edit(b, "r5", "k0", "edited by b"));
    await b.sheet.author(await insertRow(b, 2, "r100"));
    await b.sheet.author(await edit(b, "r100", "k1", "new row"));
    await job.sheet.author(await insertColumn(job, "k3"));
    await job.sheet.author(await moveRow(job, await job.entry("r9"), 0));
    await job.sheet.author(await edit(job, "r9", "k3", "job"));

    for (const device of [a, b, job]) await device.sync();
    const values = await Promise.all([a, b, job].map((device) => device.value()));
    for (const value of values) expect(value).toEqual(world.component());
    const [value] = values;
    const rows = labels(value, "rows").map(String);
    expect(rows[0]).toBe("r5");
    expect(rows).not.toContain("r7");
    expect(rows).toContain("r100");
    expect(labels(value, "cols")).toEqual(["k0", "k1", "k2", "k3"]);
    expect(cells(value)[cellKey("r5", "k0")]).toBe("edited by b");
    expect(cells(value)[cellKey("r9", "k3")]).toBe("job");
    for (const device of [a, b, job]) {
      const after = await device.entry("r5");
      expect(after.id).toEqual(before.id);
      expect(after.positionId).not.toEqual(before.positionId);
    }
    // The deleted row's cell is retained and listed as an orphan, never dropped silently.
    expect(orphans(value)).toEqual([cellKey("r7", "k0")]);
    for (const device of [a, b, job]) await device.close();
  });

  test("an edit to a row deleted concurrently is kept and listed; a guarded one is refused and lands nothing", async () => {
    const world = new World();
    const a = await Device.open("orphan_a", world);
    const b = await Device.open("orphan_b", world);
    await seed(a, 8, 2);
    await b.sync();
    const unguarded = await edit(b, "r3", "k1", "late");
    const guarded = await edit(b, "r4", "k1", "late", true);
    await a.sheet.author(await remove(a, "rows", await a.entry("r3")));
    await a.sheet.author(await remove(a, "rows", await a.entry("r4")));

    await b.sheet.author(unguarded);
    const groups = await world.groups();
    const before = await b.value();
    await expect(b.sheet.author(guarded)).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await b.value()).toEqual(before);

    await a.sync();
    await b.sync();
    const value = await a.value();
    expect(await b.value()).toEqual(value);
    expect(value).toEqual(world.component());
    expect(cells(value)[cellKey("r3", "k1")]).toBe("late");
    expect(cells(value)[cellKey("r4", "k1")]).toBeUndefined();
    expect(orphans(value)).toEqual(
      [cellKey("r3", "k0"), cellKey("r3", "k1"), cellKey("r4", "k0")].sort(),
    );
    await a.close();
    await b.close();
  });

  test("a formula lands only on the range and cells it read; a refused one lands nothing", async () => {
    const world = new World();
    const a = await Device.open("formula_a", world);
    const b = await Device.open("formula_b", world);
    await seed(a, 12, 2);
    await b.sync();

    const expectRefused = async (device: Device, plan: (group: SheetGroup) => null) => {
      const groups = await world.groups();
      const before = await device.value();
      await expect(device.sheet.author(plan)).rejects.toSatisfy(refused);
      expect(await world.groups()).toBe(groups);
      expect(await device.value()).toEqual(before);
      await device.sync();
    };

    // A concurrent edit of a cell the formula read.
    const stale = await formula(a, 1, 4, "k0", "r10");
    await b.sheet.author(await edit(b, "r2", "k0", 100));
    await expectRefused(a, stale.plan);

    // A row inserted inside the range, and a member moved out of it.
    const inserted = await formula(a, 1, 4, "k0", "r10");
    await b.sync();
    await b.sheet.author(await insertRow(b, 1, "r200"));
    await expectRefused(a, inserted.plan);
    const moved = await formula(a, 1, 4, "k0", "r10");
    await b.sync();
    await b.sheet.author(await moveRow(b, await b.entry("r2"), 10));
    await expectRefused(a, moved.plan);

    // An edit outside the range does not disturb it; the re-read formula lands.
    const fresh = await formula(a, 1, 4, "k0", "r10");
    await b.sync();
    await b.sheet.author(await edit(b, "r11", "k0", 7));
    await a.sheet.author(fresh.plan);
    await a.sync();
    await b.sync();
    const value = await b.value();
    expect(value).toEqual(world.component());
    expect(value).toEqual(await a.value());
    expect(cells(value)[cellKey("r10", "k0")]).toEqual({
      formula: expect.stringContaining("SUM(") as unknown,
      value: fresh.sum,
    });
    await a.close();
    await b.close();
  });

  test("undo of a cell edit restores what it replaced; a formula over the undone value is refused, and recalculation lands", async () => {
    const world = new World();
    const a = await Device.open("undo_a", world);
    const b = await Device.open("undo_b", world);
    await seed(a, 8, 2);
    await b.sync();
    const original = await formula(a, 1, 4, "k0", "r7");
    await a.sheet.author(original.plan);
    await b.sync();
    const start = await b.value();

    const edited = await b.sheet.author(await edit(b, "r2", "k0", 50));
    await a.sync();
    const recalculated = await formula(a, 1, 4, "k0", "r7");
    expect(recalculated.sum).toBe(original.sum - 2 + 50);
    await a.sheet.author(recalculated.plan);
    const stale = await formula(a, 1, 4, "k0", "r7");
    await b.sync();
    await b.sheet.group.visibility.assign({ targetGroupId: edited.id, visible: false });
    expect(cells(await b.value())[cellKey("r2", "k0")]).toBe(2);

    const groups = await world.groups();
    await expect(a.sheet.author(stale.plan)).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    await a.sync();
    const restored = await formula(a, 1, 4, "k0", "r7");
    expect(restored.sum).toBe(original.sum);
    await a.sheet.author(restored.plan);

    for (const device of [a, b]) await device.sync();
    const value = await a.value();
    expect(await b.value()).toEqual(value);
    expect(value).toEqual(world.component());
    expect(value).toEqual(start);
    await a.close();
    await b.close();
  });

  test("the role rule refuses a viewer's cell edit and lands nothing; an editor's lands", async () => {
    const world = new World();
    const device = await Device.open("authorize", world);
    await seed(device, 4, 2);
    const attempt = async (role: Role, value: number) => {
      const transaction = new Transaction(new Mutations(device, role));
      const staged = await transaction.stage(device.sheet, await edit(device, "r1", "k1", value));
      return () => transaction.commit(action, { sheet: staged.update });
    };
    const groups = await world.groups();
    const before = await device.value();
    await expect((await attempt("viewer", 5))()).rejects.toThrow(/viewer may not change sheet/);
    expect(await world.groups()).toBe(groups);
    expect(await device.value()).toEqual(before);
    await (
      await attempt("editor", 6)
    )();
    expect(cells(await device.value())[cellKey("r1", "k1")]).toBe(6);
    await device.close();
  });

  test("a formula and the summary cell it feeds, in two fields, land together or not at all", async () => {
    const world = new World();
    const a = await Device.open("summary_a", world);
    const b = await Device.open("summary_b", world);
    await seed(a, 8, 2);
    await b.sync();
    const report = async (device: Device) => {
      const computed = await formula(device, 1, 4, "k0", "r7");
      const transaction = new Transaction(new Mutations(device, "editor"));
      const sheet = await transaction.stage(device.sheet, computed.plan);
      const summary = await transaction.stage(device.summary, (group: SheetGroup) => {
        group.map.assign({ target: group.root, key: "total", value: computed.sum });
        return null;
      });
      return {
        sum: computed.sum,
        commit: () => transaction.commit(action, { sheet: sheet.update, summary: summary.update }),
      };
    };
    const stale = await report(a);
    await b.sheet.author(await edit(b, "r2", "k0", 50));
    const groups = await world.groups();
    const [sheet, summary] = [await a.value(), await a.value("summary")];
    await expect(stale.commit()).rejects.toSatisfy(refused);
    expect(await world.groups()).toBe(groups);
    expect(await a.value()).toEqual(sheet);
    expect(await a.value("summary")).toEqual(summary);

    await a.sync();
    const fresh = await report(a);
    await fresh.commit();
    await b.sync();
    expect(await b.value("summary")).toEqual({ total: fresh.sum });
    expect(await b.value("summary")).toEqual(world.component("summary"));
    expect(cells(await b.value())[cellKey("r7", "k0")]).toMatchObject({ value: fresh.sum });
    await a.close();
    await b.close();
  });

  test("counted cost of a cell edit, row insert and move, formula, and range read at 100, 1k and 10k rows", async () => {
    const costs: Record<number, Record<string, Cost>> = {};
    const checkpoints: Record<number, number> = {};
    const reads: Record<number, { calls: number; bytes: number }> = {};
    // The sheet is paged, so its rows are never one projected array and 10k rows is one sequence.
    // Identities decide which pages an operation reads, so each size draws the same actors.
    onTestFinished(() => seedActors());
    for (const size of [100, 1_000, 10_000]) {
      seedActors(1n);
      const world = new World();
      const device = await Device.open(`cost_${size}`, world);
      await seed(device, size, 2);
      await world.host.folds();
      // Cell edits past the fold threshold, then a fold: nothing the seed left stays unfolded, so a
      // requirement is judged on the arena and the same tail at every sheet size. The tail's own
      // cost is gated in tests/server/ranges.
      for (let filler = 0; filler < 4; filler += 1)
        await device.sheet.author(await edit(device, "r0", "k0", filler));
      await world.host.fold({ table: "sheets", rowId: hosted, field: "sheet" });
      checkpoints[size] = await world.checkpoint();
      const measure = async (operation: () => Promise<unknown>) => {
        await operation();
        return world.cost ?? fail();
      };
      const middle = Math.floor(size / 2);
      costs[size] = {
        edit: await measure(async () => device.sheet.author(await edit(device, "r1", "k1", 1))),
        insert: await measure(async () =>
          device.sheet.author(await insertRow(device, middle, "r900000")),
        ),
        move: await measure(async () =>
          device.sheet.author(
            await moveRow(device, (await device.page("rows", 3, 1))[0] ?? fail(), middle),
          ),
        ),
      };
      // Row identities are random, so which pages a range's ends fall in is too: the widest of
      // ranges spread through the sheet is the cost compared, at every size alike.
      const formulas: Cost[] = [];
      for (const eighth of [1, 3, 4, 5, 7]) {
        const from = Math.floor((size * eighth) / 8);
        formulas.push(
          await measure(async () =>
            device.sheet.author((await formula(device, from, from + 3, "k0", "r2")).plan),
          ),
        );
      }
      costs[size].formula = {
        queries: Math.max(...formulas.map((cost) => cost.queries)),
        documentsRead: Math.max(...formulas.map((cost) => cost.documentsRead)),
        bytesRead: Math.max(...formulas.map((cost) => cost.bytesRead)),
        documentsWritten: Math.max(...formulas.map((cost) => cost.documentsWritten)),
        bytesWritten: Math.max(...formulas.map((cost) => cost.bytesWritten)),
      };
      // A range read: sixty-four rows by rank from the middle, and each of their cells.
      const from = Math.max(0, middle - 32);
      await device.page("rows", from, 64);
      const [calls, bytes] = [device.counted.calls, device.counted.bytes];
      const page = await device.page("rows", from, 64);
      expect(page).toHaveLength(64);
      for (const { value } of page) await device.cell(label(value), "k0");
      reads[size] = { calls: device.counted.calls - calls, bytes: device.counted.bytes - bytes };
      await device.close();
    }
    console.table(
      Object.entries(costs).flatMap(([size, measured]) =>
        Object.entries(measured).map(([operation, cost]) => ({ size, operation, ...cost })),
      ),
    );
    console.table(reads);
    console.table(checkpoints);
    const small = costs[100] ?? fail();
    const large = costs[1_000] ?? fail();
    const largest = costs[10_000] ?? fail();
    for (const sized of [large, largest]) {
      for (const operation of ["edit", "insert", "move", "formula"]) {
        const [s, l] = [small[operation] ?? fail(), sized[operation] ?? fail()];
        expect(l.documentsWritten, operation).toBe(s.documentsWritten);
      }
      for (const operation of ["edit", "insert", "move"]) {
        const [s, l] = [small[operation] ?? fail(), sized[operation] ?? fail()];
        expect(l.documentsRead, operation).toBeLessThanOrEqual(s.documentsRead + 2);
        expect(l.bytesRead, operation).toBeLessThanOrEqual(s.bytesRead + 1_024);
      }
    }
    // A formula's range requirement is judged by folding a sheet whose checkpoint is small, and
    // otherwise from the rows' order in the arena, whose reads follow the order's depth and the
    // identities it locates, never the sheet (tests/server/ranges): at 100 rows it folds, and at
    // 1k it walks the order, reading less than the checkpoint a fold would read whole.
    const l = large.formula ?? fail();
    expect(l.bytesRead, "formula").toBeLessThan(checkpoints[1_000] ?? fail());
    // Past 1k both walk the order, whose pages read grow with its depth: a cost of the form
    // a + b log n with a >= 0 grows from 1k to 10k rows by at most log(10k) / log(1k). Bytes follow
    // the same pages, each bounded, though filling directory nodes widen them.
    const walked = largest.formula ?? fail();
    expect(walked.documentsRead, "formula").toBeLessThanOrEqual(
      (l.documentsRead * Math.log(10_000)) / Math.log(1_000),
    );
    expect(walked.bytesRead, "formula").toBeLessThanOrEqual(l.bytesRead * 2);
    const readSmall = reads[100] ?? fail();
    for (const readLarge of [reads[1_000] ?? fail(), reads[10_000] ?? fail()]) {
      expect(readLarge.calls).toBe(readSmall.calls);
      expect(readLarge.bytes).toBeLessThanOrEqual(readSmall.bytes * 1.25);
    }
  }, 1_200_000);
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
    table: "sheets",
    rowId: hosted,
    field,
    kind: "doc",
    paged: field === "sheet",
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}
