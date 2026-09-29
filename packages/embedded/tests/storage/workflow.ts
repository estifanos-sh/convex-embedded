import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import { describe, expect, onTestFinished, test } from "vitest";

import { hostedOf } from "../testkit/merge/lineage";
import { bytesHash } from "../../src/lib/hash";
import type { FieldValue } from "../../src/merge/binding";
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
 * The workflow/project workload: one project row whose task lists (`todo`, `done`) are sequences,
 * whose `board` holds a status cell and an assignee entry per task, and whose `notes` is the
 * comment text. Devices edit it concurrently; a job moves a task between lists as one
 * transaction; a status transition requires the status it saw; the application authorizes each
 * forwarded field update whole.
 */
const schema: StoreSchema = {
  hash: "e".repeat(64),
  tables: [
    {
      name: "projects",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "todo", kind: "doc", projection: { type: "any" } },
        { field: "done", kind: "doc", projection: { type: "any" } },
        { field: "board", kind: "doc", projection: { type: "any" } },
        { field: "notes", kind: "text" },
      ],
    },
  ],
};
const FIELDS = ["todo", "done", "board", "notes"] as const;
type FieldName = (typeof FIELDS)[number];
const KIND = { todo: "doc", done: "doc", board: "doc", notes: "text" } as const;
const rowId = "projects|00000000000040008000000000000001";
const hosted = "projects:p1";
const row = branded("projects", rowId);
/** Tasks per seed group: every project size seeds groups of the same size, so a cost compared across sizes is the field's and not a group's. */
const CHUNK = 100;

type Forwarded = Partial<Record<FieldName, ArrayBuffer>>;
const move = makeFunctionReference<"mutation", Forwarded, null>("projects:move");

type MapGroup = PlanGroup<"map", FieldValue<unknown>>;
type TextGroup = PlanGroup<"text", FieldValue<unknown>>;

/** Who may author what: a viewer may only comment. The rule authorizes each whole field update. */
type Role = "member" | "viewer";
function authorize(role: Role, field: FieldName): void {
  if (role === "viewer" && field !== "notes") throw new Error(`a viewer may not change ${field}`);
}

/**
 * The application mutation a device or job commits through: every forwarded update is authorized,
 * then all of them land in one store commit or none does.
 */
class Mutations implements TransactionClient {
  constructor(
    private readonly device: Device,
    private readonly role: Role,
  ) {}

  async mutation<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result> {
    expect(getFunctionName(mutation)).toBe(getFunctionName(move));
    const updates = forged<Forwarded>(args);
    for (const field of FIELDS) {
      const update = updates[field];
      if (update !== undefined) authorize(this.role, field);
    }
    await this.device.world.publish(this.device, updates);
    await this.device.land(updates);
    return forged<Result>(null);
  }
}

/**
 * The deployment: an update is acknowledged when the component applies it, and only then enters
 * the log every device syncs from. One publish is one commit request, all of it or none.
 */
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

  /** Each field's value as the component's engine folds the whole log. */
  component(): Record<FieldName, unknown> {
    const engines = Object.fromEntries(
      FIELDS.map((field) => [
        field,
        hostedOf(this.log.filter((entry) => entry.field === field).map(({ update }) => update)),
      ]),
    );
    for (const { field, update } of this.log) engines[field]?.replay(update);
    return Object.fromEntries(
      FIELDS.map((field) => [field, engines[field]?.materialize(KIND[field])]),
    ) as Record<FieldName, unknown>;
  }

  /** Groups the deployment holds per field. */
  async groups(): Promise<Record<string, number>> {
    return await this.host.convex.run(async (ctx) => {
      const out: Record<string, number> = {};
      for (const field of FIELDS) {
        const held = await ctx.db
          .query("fields")
          .withIndex("by_table_and_rowid_and_field", (q) =>
            q.eq("table", "projects").eq("rowId", hosted).eq("field", field),
          )
          .unique();
        out[field] =
          held === null
            ? 0
            : (
                await ctx.db
                  .query("groups")
                  .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
                    q.eq("fieldId", held._id).eq("epoch", held.epoch),
                  )
                  .collect()
              ).length;
      }
      return out;
    });
  }
}

class Device {
  #delivered = 0;

  private constructor(
    readonly store: Store<NativeStore>,
    readonly world: World,
    readonly fields: {
      todo: Field<unknown, "map">;
      done: Field<unknown, "map">;
      board: Field<unknown, "map">;
      notes: Field<unknown, "text">;
    },
  ) {}

  static async open(name: string, world: World): Promise<Device> {
    const store = await openNativeStore(nativeModule().Store, tmp(`workflow_${name}.db`));
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "projects",
          id: rowId,
          data: { board: {}, done: {}, notes: "", todo: {} },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "projects", id: rowId }],
      idMappings: [
        {
          table: "projects",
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
    const open = <K extends "map" | "text">(field: FieldName, kind: "doc" | "text") =>
      Field.open<unknown, K>(
        native(store),
        { table: "projects", rowId, field, kind },
        apply(field),
      );
    const device = new Device(store, world, {
      todo: await open<"map">("todo", "doc"),
      done: await open<"map">("done", "doc"),
      board: await open<"map">("board", "doc"),
      notes: await open<"text">("notes", "text"),
    });
    holder.device = device;
    return device;
  }

  /** One store commit forwarding every update: the boundary one application mutation commits at. */
  async land(updates: Forwarded): Promise<void> {
    const staged = new Staged();
    const writer = new Writer(this.store, tables(schema), new Ids(), staged);
    for (const field of FIELDS) {
      const update = updates[field];
      if (update !== undefined) await writer.field.merge("projects", row, field, { update });
    }
    await this.store.commit(staged.batch());
  }

  /** Everything the world acknowledged since this device last caught up, each update on its own. */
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
      out[field] = await this.store.merge.value.read({ table: "projects", rowId, field });
    return out as Record<FieldName, unknown>;
  }

  async bucket(key: string) {
    return ref((await this.fields.board.root.get({ key }))?.value, "map");
  }

  async list(field: "todo" | "done", key: string) {
    const doc = this.fields[field];
    const list = ref((await doc.root.get({ key }))?.value, "sequence");
    const held = await doc.container.get({ ref: list });
    if (!held || held.state !== "active") throw new Error(`${field} has no task list`);
    const entries: Array<{ id: unknown; value: unknown }> = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await held.handle.list({ paginationOpts: { numItems: 64, cursor } });
      entries.push(...page.page);
      if (page.isDone) break;
      cursor = page.continueCursor;
    }
    return { target: list, entries };
  }

  async close(): Promise<void> {
    for (const field of Object.values(this.fields)) await field.close();
    await this.store.close();
  }
}

const task = (index: number) => `t${index}`;
const status = (id: string) => `status:${id}`;
const assignee = (id: string) => `assignee:${id}`;
/**
 * Tasks are sharded across buckets because a field projects into its row as a Convex value, and
 * a Convex object holds at most 1024 fields and an array at most 8192 items.
 */
const BUCKETS = 64;
const bucket = (id: string) => `b${Number(id.slice(1)) % BUCKETS}`;

/** One device creates the buckets and `count` tasks, all in `todo`, each with status `todo`. */
async function seed(device: Device, count: number): Promise<void> {
  for (const field of ["todo", "done", "board"] as const) {
    await device.fields[field].author((group: MapGroup) => {
      for (let index = 0; index < BUCKETS; index += 1) {
        const container = field === "board" ? group.map() : group.sequence();
        group.map.assign({ target: group.root, key: `b${index}`, value: container });
      }
      return null;
    });
  }
  const lists = await Promise.all(
    Array.from({ length: BUCKETS }, (_, index) => device.list("todo", `b${index}`)),
  );
  const maps = await Promise.all(
    Array.from({ length: BUCKETS }, (_, index) => device.bucket(`b${index}`)),
  );
  for (let start = 0; start < count; start += CHUNK) {
    const end = Math.min(count, start + CHUNK);
    await device.fields.todo.author((group: MapGroup) => {
      for (let index = start; index < end; index += 1) {
        const list = lists[index % BUCKETS] ?? fail();
        group.sequence.insert({
          target: list.target.id,
          at: { type: "start" },
          value: task(index),
        });
      }
      return null;
    });
    await device.fields.board.author((group: MapGroup) => {
      for (let index = start; index < end; index += 1) {
        const map = maps[index % BUCKETS] ?? fail();
        group.map.assign({ target: map.id, key: status(task(index)), value: "todo" });
      }
      return null;
    });
  }
}

/** A status transition that stands only while the task's status is still the one observed. */
async function transition(device: Device, id: string, to: string) {
  const map = await device.bucket(bucket(id));
  const seen = await device.fields.board.observation.get({ map, key: status(id) });
  return (group: MapGroup) => {
    group.require(seen, "operation");
    group.map.assign({ target: map.id, key: status(id), value: to });
    return null;
  };
}

async function assign(device: Device, id: string, who: string) {
  const map = await device.bucket(bucket(id));
  return (group: MapGroup) => {
    group.map.assign({ target: map.id, key: assignee(id), value: who });
    return null;
  };
}

/** The job's move of task `id` from `todo` to `done`, with its status, as one transaction. */
async function moveDone(device: Device, id: string, role: Role = "member") {
  const from = await device.list("todo", bucket(id));
  const into = await device.list("done", bucket(id));
  const element = from.entries.find((entry) => entry.value === id)?.id;
  if (element === undefined) throw new Error(`${id} is not in todo`);
  const status = await transition(device, id, "done");
  const transaction = new Transaction(new Mutations(device, role));
  const todo = await transaction.stage(device.fields.todo, (group: MapGroup) => {
    group.sequence.retract({ target: from.target.id, element: forged(element) });
    return null;
  });
  const done = await transaction.stage(device.fields.done, (group: MapGroup) => {
    group.sequence.insert({ target: into.target.id, at: { type: "start" }, value: id });
    return null;
  });
  const board = await transaction.stage(device.fields.board, status);
  return {
    transaction,
    updates: { todo: todo.update, done: done.update, board: board.update },
    ids: { todo: todo.id, done: done.id, board: board.id },
    commit: () =>
      transaction.commit(move, { todo: todo.update, done: done.update, board: board.update }),
  };
}

const depends = (id: string) => `depends:${id}`;
const dependenciesOf = (board: unknown, id: string): string[] => {
  const held = entryOf(board, id, depends(id));
  return typeof held === "string" && held !== "" ? held.split(",") : [];
};

/**
 * Edit task `id`'s dependency list, standing on the list this device sees: of two concurrent
 * edits of one list, admission keeps the first and the second re-reads.
 */
async function dependencies(device: Device, id: string, edit: (held: string[]) => string[]) {
  const map = await device.bucket(bucket(id));
  const seen = await device.fields.board.observation.get({ map, key: depends(id) });
  const held = dependenciesOf((await device.values()).board, id);
  return (group: MapGroup) => {
    group.require(seen, "operation");
    group.map.assign({ target: map.id, key: depends(id), value: edit(held).join(",") });
    return null;
  };
}

/**
 * Complete task `id`, standing on its status, its dependency list, and each dependency's `done`
 * status as this device sees them; `undefined` while a dependency is not done.
 */
async function completion(device: Device, id: string) {
  const board = (await device.values()).board;
  const held = dependenciesOf(board, id);
  if (held.some((dependency) => entryOf(board, dependency, status(dependency)) !== "done"))
    return undefined;
  const map = await device.bucket(bucket(id));
  const seen = [
    await device.fields.board.observation.get({ map, key: status(id) }),
    await device.fields.board.observation.get({ map, key: depends(id) }),
  ];
  for (const dependency of held)
    seen.push(
      await device.fields.board.observation.get({
        map: await device.bucket(bucket(dependency)),
        key: status(dependency),
      }),
    );
  return (group: MapGroup) => {
    for (const observed of seen) group.require(observed, "operation");
    group.map.assign({ target: map.id, key: status(id), value: "done" });
    return null;
  };
}

const refused = (error: unknown) =>
  error instanceof ConvexError &&
  error.data.code === "EMBEDDED_INADMISSIBLE" &&
  error.data.refusal === "requirementNotHeld";

const tasksOf = (value: unknown): unknown[] =>
  Object.values((value ?? {}) as Record<string, unknown>).flatMap((tasks) =>
    Array.isArray(tasks) ? tasks : [],
  );
const entryOf = (value: unknown, id: string, key: string): unknown =>
  ((value as Record<string, Record<string, unknown> | undefined>)[bucket(id)] ?? {})[key];

const comment = (text: string) => (group: TextGroup) => {
  group.text.insert({ target: group.root, at: { type: "end" }, text });
  return null;
};

describe("workflow/project workload", () => {
  test("devices and a hosted job converge, and every acknowledged write survives", async () => {
    const world = new World();
    const a = await Device.open("converge_a", world);
    const b = await Device.open("converge_b", world);
    const job = await Device.open("converge_job", world);
    await seed(a, 100);
    await b.sync();
    await job.sync();

    // Concurrent: none of the three has seen the others' edits below.
    await a.fields.board.author(await transition(a, "t1", "doing"));
    await a.fields.board.author(await assign(a, "t1", "ana"));
    await a.fields.notes.author(comment("[ana] started t1\n"));
    await b.fields.board.author(await assign(b, "t1", "bo"));
    await b.fields.board.author(await transition(b, "t2", "doing"));
    await b.fields.notes.author(comment("[bo] took t2\n"));
    await (await moveDone(job, "t3")).commit();

    for (const device of [a, b, job]) await device.sync();
    const [left, right, third] = await Promise.all([a.values(), b.values(), job.values()]);
    expect(right).toEqual(left);
    expect(third).toEqual(left);
    expect(world.component()).toEqual(left);

    expect(entryOf(left.board, "t1", status("t1"))).toBe("doing");
    expect(entryOf(left.board, "t2", status("t2"))).toBe("doing");
    expect(entryOf(left.board, "t3", status("t3"))).toBe("done");
    expect(["ana", "bo"]).toContain(entryOf(left.board, "t1", assignee("t1")));
    expect(tasksOf(left.todo)).not.toContain("t3");
    expect(tasksOf(left.todo)).toHaveLength(99);
    expect(tasksOf(left.done)).toEqual(["t3"]);
    expect(left.notes).toContain("[ana] started t1\n");
    expect(left.notes).toContain("[bo] took t2\n");

    // Audit: the losing assignment is retained beside the winner, the same on every device.
    for (const device of [a, b, job]) {
      const map = await device.bucket(bucket("t1"));
      const held = await device.fields.board.container.get({ ref: map });
      if (!held || held.state !== "active") throw new Error("board bucket is not active");
      const history = await held.handle.operation.list({
        key: assignee("t1"),
        paginationOpts: { numItems: 8, cursor: null },
      });
      expect(history.total).toBe(2n);
      expect(new Set(history.page.map(({ value }) => value))).toEqual(new Set(["ana", "bo"]));
      expect(new Set(history.page.map(({ disposition }) => disposition))).toEqual(
        new Set(["concurrent", "current"]),
      );
    }
    for (const device of [a, b, job]) await device.close();
  });

  test("a transition whose observed status moved on is refused, and no field of it lands anywhere", async () => {
    const world = new World();
    const a = await Device.open("stale_a", world);
    const job = await Device.open("stale_job", world);
    await seed(a, 8);
    await job.sync();

    await a.fields.board.author(await transition(a, "t4", "blocked"));
    const groups = await world.groups();
    const before = await job.values();
    const stale = await moveDone(job, "t4");
    await expect(stale.commit()).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError &&
        error.data.code === "EMBEDDED_INADMISSIBLE" &&
        error.data.refusal === "requirementNotHeld",
    );
    expect(await world.groups()).toEqual(groups);
    expect(await job.values()).toEqual(before);

    await job.sync();
    await (await moveDone(job, "t4")).commit();
    await a.sync();
    expect(entryOf((await a.values()).board, "t4", status("t4"))).toBe("done");
    expect(await a.values()).toEqual(await job.values());
    await a.close();
    await job.close();
  });

  test("a concurrent completion and reopen of one task: the first wins, the second resolves by re-reading", async () => {
    const world = new World();
    const a = await Device.open("race_a", world);
    const b = await Device.open("race_b", world);
    await seed(a, 8);
    await b.sync();
    const complete = await transition(a, "t5", "done");
    const reopen = await transition(b, "t5", "reopened");
    await a.fields.board.author(complete);
    const groups = await world.groups();
    await expect(b.fields.board.author(reopen)).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof ConvexError && error.data.refusal === "requirementNotHeld",
    );
    expect(await world.groups()).toEqual(groups);

    await b.sync();
    expect(entryOf((await b.values()).board, "t5", status("t5"))).toBe("done");
    await b.fields.board.author(await transition(b, "t5", "reopened"));
    await a.sync();
    expect(entryOf((await a.values()).board, "t5", status("t5"))).toBe("reopened");
    expect(await a.values()).toEqual(await b.values());
    expect(world.component()).toEqual(await a.values());
    await a.close();
    await b.close();
  });

  test("a dependency edit and a completion standing on the list: the first wins, the second lands nothing and re-reads", async () => {
    const world = new World();
    const a = await Device.open("depends_a", world);
    const b = await Device.open("depends_b", world);
    await seed(a, 8);
    await a.fields.board.author(await dependencies(a, "t1", () => ["t2"]));
    await a.fields.board.author(await transition(a, "t2", "done"));
    await b.sync();

    const complete = (await completion(a, "t1")) ?? fail();
    const add = await dependencies(b, "t1", (held) => [...held, "t3"]);
    const drop = await dependencies(a, "t1", (held) => held.filter((each) => each !== "t2"));
    await b.fields.board.author(add);
    const groups = await world.groups();
    const before = await a.values();
    await expect(a.fields.board.author(complete)).rejects.toSatisfy(refused);
    await expect(a.fields.board.author(drop)).rejects.toSatisfy(refused);
    expect(await world.groups()).toEqual(groups);
    expect(await a.values()).toEqual(before);

    await a.sync();
    expect(dependenciesOf((await a.values()).board, "t1")).toEqual(["t2", "t3"]);
    expect(await completion(a, "t1")).toBeUndefined();
    await b.fields.board.author(await transition(b, "t3", "done"));
    const stale = (await completion(b, "t1")) ?? fail();
    await a.sync();
    await a.fields.board.author(await transition(a, "t3", "reopened"));
    await expect(b.fields.board.author(stale)).rejects.toSatisfy(refused);
    await b.sync();
    expect(await completion(b, "t1")).toBeUndefined();
    await b.fields.board.author(await transition(b, "t3", "done"));
    await b.fields.board.author((await completion(b, "t1")) ?? fail());

    for (const device of [a, b]) await device.sync();
    const value = await a.values();
    expect(await b.values()).toEqual(value);
    expect(world.component()).toEqual(value);
    expect(entryOf(value.board, "t1", status("t1"))).toBe("done");
    await a.close();
    await b.close();
  });

  test("undo hides exactly the group it undoes: a transition, and a three-field move", async () => {
    const world = new World();
    const a = await Device.open("undo_a", world);
    const b = await Device.open("undo_b", world);
    await seed(a, 8);
    await b.sync();
    const start = await a.values();

    const started = await a.fields.board.author(await transition(a, "t1", "doing"));
    await b.sync();
    const standing = await transition(b, "t1", "done");
    await a.fields.board.author(await assign(a, "t2", "ana"));
    await a.fields.board.group.visibility.assign({ targetGroupId: started.id, visible: false });
    const groups = await world.groups();
    await expect(b.fields.board.author(standing)).rejects.toSatisfy(refused);
    expect(await world.groups()).toEqual(groups);
    await b.sync();
    expect(entryOf((await b.values()).board, "t1", status("t1"))).toBe("todo");

    const moved = await moveDone(b, "t4");
    await moved.commit();
    for (const field of ["todo", "done", "board"] as const)
      await b.fields[field].group.visibility.assign({
        targetGroupId: moved.ids[field],
        visible: false,
      });

    for (const device of [a, b]) await device.sync();
    const value = await a.values();
    expect(await b.values()).toEqual(value);
    expect(world.component()).toEqual(value);
    const board = structuredClone(start.board) as Record<string, Record<string, unknown>>;
    (board[bucket("t2")] ?? fail())[assignee("t2")] = "ana";
    expect(value).toEqual({ ...start, board });
    await a.close();
    await b.close();
  });

  test("the role rule refuses a viewer's status change and lands nothing, but admits a comment", async () => {
    const world = new World();
    const viewer = await Device.open("viewer", world);
    await seed(viewer, 4);
    const groups = await world.groups();
    const before = await viewer.values();
    const attempt = await moveDone(viewer, "t0", "viewer");
    await expect(attempt.commit()).rejects.toThrow(/viewer may not change/);
    expect(await viewer.values()).toEqual(before);
    expect(await world.groups()).toEqual(groups);

    const transaction = new Transaction(new Mutations(viewer, "viewer"));
    const noted = await transaction.stage(viewer.fields.notes, comment("looks good\n"));
    await transaction.commit(move, { notes: noted.update });
    expect((await viewer.values()).notes).toBe("looks good\n");
    await viewer.close();
  });

  test("hosted counted cost per operation does not follow the project's size", async () => {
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
        transition: await measure(async () =>
          device.fields.board.author(await transition(device, "t1", "doing")),
        ),
        assign: await measure(async () =>
          device.fields.board.author(await assign(device, "t1", "ana")),
        ),
        comment: await measure(() => device.fields.notes.author(comment("note\n"))),
        move: await measure(async () => (await moveDone(device, "t2")).commit()),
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
    for (const operation of ["assign", "comment", "transition", "move"]) {
      const [s, l] = [small[operation] ?? fail(), large[operation] ?? fail()];
      expect(l.documentsRead, operation).toBeLessThanOrEqual(s.documentsRead + 2);
      expect(l.bytesRead, operation).toBeLessThanOrEqual(s.bytesRead + 1_024);
      expect(l.documentsWritten, operation).toBe(s.documentsWritten);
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
    table: "projects",
    rowId: hosted,
    field,
    kind: KIND[field],
    paged: false,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}
