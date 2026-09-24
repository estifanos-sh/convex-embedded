import type { Value } from "convex/values";
import { commitTsPlaceholder } from "../../src/runtime/value";

import { temporaryPath as tmp } from "../testkit/runtime";

import { describe, expect, test, vi } from "vitest";

import { tables, Writer } from "../../src/runtime/database";
import { Staged } from "../../src/runtime/transaction";
import { Ids } from "../../src/runtime/doc";
import { Field } from "../../src/runtime/field";
import type { PlanValue } from "../../src/merge/plan";
import type { ContainerRef, PointObservation } from "../../src/merge/binding";
import { FieldEngine } from "../../src/component/merge/engine";
import { Frame, Update, operationText } from "../../src/merge/frame";
import {
  PENDING_COMMIT_TS,
  type DocWrite,
  type ResultEntry,
  type StoreSchema,
} from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import { adapter, native, nativeModule, openNativeStore } from "../testkit/native";
import { branded } from "../testkit/id";
import { ref } from "../testkit/merge/container";
import { ACTOR, OTHER, frame, holds, ladder, operationId } from "../testkit/merge/requirement";
import { mergeFixtures, readMergeFixture } from "../testkit/merge/fixture";
import type { Scenario } from "../../src/merge/model";
import { State } from "../../src/merge/state";
import { emptyMergeValue } from "../../src/schema/field";
import {
  carried,
  code as refusalCode,
  hostedPaths,
  miss,
  semanticCases,
  update as joined,
  type Outcome,
  type Path,
} from "../testkit/merge/verdict";
import { Value as RuntimeValue } from "../../src/runtime/value";
import {
  applicationJson,
  treeScenario,
  treeSummary,
  type ProjectionCase,
} from "../testkit/merge/projection";
import { at, bytes, fields, first, forged, last } from "../testkit/value";

const schema: StoreSchema = {
  hash: "0".repeat(64),
  tables: [
    {
      name: "issues",
      placement: "replicated",
      columns: [{ name: "status" }],
      indexes: [{ name: "by_status", fields: ["status"] }],
    },
  ],
};

const rootSchema: StoreSchema = {
  hash: "3".repeat(64),
  tables: [
    {
      name: "roots",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [
        { field: "doc", kind: "doc", projection: { type: "object", value: {} } },
        { field: "text", kind: "text" },
        { field: "count", kind: "count" },
        { field: "set", kind: "set", member: { type: "string" } },
        { field: "bag", kind: "set", member: { type: "any" } },
      ],
    },
  ],
};

/**
 * The schema the protocol harness delivers into. Protocol cases judge merge law over arbitrary
 * member values; member schema is the device's and the hosted mutation's check, never the
 * component's, so the bare component the harness compares against would accept what a narrower
 * validator refuses.
 */
const protocolSchema: StoreSchema = {
  ...rootSchema,
  tables: rootSchema.tables.map((table) => ({
    ...table,
    mergeFields: table.mergeFields?.map((field) =>
      field.kind === "set" ? { ...field, member: { type: "any" } } : field,
    ),
  })),
};

const aliasSchema: StoreSchema = {
  hash: "1".repeat(64),
  tables: [
    {
      name: "users",
      placement: "replicated",
      columns: [{ name: "idx_profile_email", field: "profile.email" }],
      indexes: [
        {
          name: "by_email",
          fields: ["profile.email", "_creationTime"],
          columns: ["idx_profile_email", "creation_time_ms"],
        },
        { name: "by_creation_time", fields: ["_creationTime"], columns: ["creation_time_ms"] },
        { name: "by_id", fields: ["_id"], columns: ["id"] },
      ],
    },
  ],
};

const cacheSchema: StoreSchema = {
  hash: "2".repeat(64),
  tables: [
    {
      name: "issues",
      placement: "replicated",
      columns: [{ name: "status" }],
      indexes: [{ name: "by_status", fields: ["status"] }],
    },
    {
      name: "notes",
      placement: "replicated",
      columns: [{ name: "kind" }],
      indexes: [{ name: "by_kind", fields: ["kind"] }],
    },
    {
      name: "ranked",
      placement: "replicated",
      columns: [{ name: "rank" }],
      indexes: [{ name: "by_rank", fields: ["rank"] }],
    },
  ],
};

async function open(path: string): Promise<Store<NativeStore>> {
  return openNativeStore(nativeModule().Store, path);
}

function issue(id: string, title: string, status: string): DocWrite {
  return {
    table: "issues",
    id,
    data: { title, status },
    cols: { status },
    creationTime: getTimerTime(),
  };
}

function ranked(id: string, rank: number, creationTime = rank): DocWrite {
  return {
    table: "ranked",
    id,
    data: { label: `r${rank}`, rank },
    cols: { rank },
    creationTime,
  };
}

const rankSpec = {
  table: "ranked",
  index: "by_rank",
  order: "asc" as const,
  pageSize: 2,
};

async function openRankedCache(path: string): Promise<Store<NativeStore>> {
  const store = await open(tmp(path));
  await store.setup(cacheSchema);
  await store.commit({
    deletes: [],
    docWrites: [ranked("r1", 1), ranked("r2", 2), ranked("r3", 3), ranked("r4", 4)],
  });
  return store;
}

async function commitRoot(
  store: Store<NativeStore>,
  rowId: string,
  convexId: string,
): Promise<void> {
  await store.commit({
    deletes: [],
    docWrites: [
      {
        table: "roots",
        id: rowId,
        data: { bag: [], count: 0, doc: {}, set: [], text: "" },
        cols: {},
        creationTime: 1,
      },
    ],
    freshIds: [{ table: "roots", id: rowId }],
    idMappings: [
      {
        table: "roots",
        localId: rowId,
        convexId,
        mapping: "mapped",
        createdTime: 1,
        updatedTime: 1,
      },
    ],
  });
}

describe("native storage details", () => {
  test("a remotely discovered required empty field opens before its first causal operation", async () => {
    const store = await open(tmp("native_remote_empty_field.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000005";
    await store.commit(
      {
        deletes: [],
        docWrites: [
          {
            table: "roots",
            id: rowId,
            data: {},
            cols: {},
            creationTime: 1,
          },
        ],
        idMappings: [
          {
            table: "roots",
            localId: rowId,
            convexId: "roots:remote-empty",
            mapping: "mapped",
            createdTime: 1,
            updatedTime: 1,
          },
        ],
      },
      { changes: "omit", source: "remote" },
    );
    await expect(
      store.merge.manifest.read({ table: "roots", rowId, field: "doc" }),
    ).resolves.toBeUndefined();

    const field = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async () => undefined,
    );
    await expect(field.root.get({ key: "title" })).resolves.toBeNull();
    await expect(
      store.merge.manifest.read({ table: "roots", rowId, field: "doc" }),
    ).resolves.toMatchObject({
      epoch: 0,
      kind: "doc",
    });
    await field.close();
    await store.close();
  });

  test("native authors carry every root's sealed bytes through field.merge into storage", async () => {
    const store = await open(tmp("native_root_field_merge.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000001";
    await commitRoot(store, rowId, "roots:server");

    const openField = async <K extends "map" | "text" | "count" | "set">(
      kind: "doc" | "text" | "count" | "set",
      field: string,
    ) => {
      const published: ArrayBuffer[] = [];
      const committed: Array<{ kind: string; payload: string }> = [];
      const handle = await Field.open<unknown, K>(
        native(store),
        { table: "roots", rowId, field, kind },
        async (update) => {
          published.push(update.slice(0));
          const staged = new Staged();
          const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
          await writer.field.merge("roots", branded("roots", rowId), field, { update });
          const result = await store.commit(staged.batch());
          committed.push(
            ...(result.mergeOps ?? []).map((operation) => ({
              kind: operation.kind,
              payload: operation.payload,
            })),
          );
        },
      );
      return { handle, committed, published };
    };

    const doc = await openField<"map">("doc", "doc");
    const docHandle = doc.handle;
    const docGroup = await docHandle.author((group) => {
      group.map.assign({ target: group.root, key: "title", value: "native" });
      return null;
    });

    const text = await openField<"text">("text", "text");
    const textHandle = text.handle;
    const textGroup = await textHandle.author((group) => {
      group.text.insert({ target: group.root, at: { type: "start" }, text: "native" });
      return null;
    });

    const count = await openField<"count">("count", "count");
    const countHandle = count.handle;
    const countGroup = await countHandle.author((group) => {
      group.count.add({ target: group.root, delta: 7n });
      return null;
    });

    const set = await openField<"set">("set", "set");
    const setHandle = set.handle;
    const setGroup = await setHandle.author((group) => {
      group.set.add({ target: group.root, value: "native" });
      return null;
    });

    for (const [field, kind, published, committed, group] of [
      ["doc", "doc", doc.published, doc.committed, docGroup],
      ["text", "text", text.published, text.committed, textGroup],
      ["count", "count", count.published, count.committed, countGroup],
      ["set", "set", set.published, set.committed, setGroup],
    ] as const) {
      expect(group.id.bytes.byteLength).toBeGreaterThan(0);
      expect(published).toHaveLength(1);
      const manifest = await store.merge.manifest.read({ table: "roots", rowId, field });
      expect(manifest).toMatchObject({ kind });
      expect(committed).toHaveLength(1);
      expect(committed[0]).toMatchObject({ kind });
      expect(Uint8Array.from(Buffer.from(first(committed).payload, "base64"))).toEqual(
        new Uint8Array(first(published)),
      );
      expect(await store.merge.value.read({ table: "roots", rowId, field })).toBeDefined();
    }
    await docHandle.close();
    await textHandle.close();
    await countHandle.close();
    await setHandle.close();
    await store.close();
  });

  test("a plan that throws or answers a promise authors nothing and spends no counter", async () => {
    const store = await open(tmp("native_planned.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000031";
    await commitRoot(store, rowId, "roots:planned");
    const published: Uint8Array[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(new Uint8Array(update.slice(0)));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );

    await expect(
      doc.author(() => {
        throw new Error("plan refused");
      }),
    ).rejects.toThrow("plan refused");
    await expect(
      doc.author((group) => {
        group.map.assign({ target: group.root, key: "k", value: "v" });
        return forged<null>(Promise.resolve(null));
      }),
    ).rejects.toThrow(/synchronous/);
    expect(published).toHaveLength(0);

    await doc.author((group) => {
      group.map.assign({ target: group.root, key: "k", value: "v" });
      return null;
    });
    expect(published).toHaveLength(1);
    expect(first(Update.decode(first(published)).frames).group.counter).toBe("0");

    await doc.close();
    await store.close();
  });

  test("a native group requires the contribution it observed, not the value", async () => {
    const store = await open(tmp("native_requirement.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000003";
    await commitRoot(store, rowId, "roots:requirement");
    const published: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );

    await doc.author((group) => {
      group.map.assign({ target: group.root, key: "fill", value: "red" });
      group.map.assign({ target: group.root, key: "stroke", value: "black" });
      return null;
    });
    const fill = await doc.observation.get({ map: null, key: "fill" });
    const stroke = await doc.observation.get({ map: null, key: "stroke" });
    const absent = await doc.observation.get({ map: null, key: "opacity" });
    expect(fill.operationId).not.toBeNull();
    expect(absent.operationId).toBeNull();

    await doc.author((group) => {
      group.map.retract({ target: group.root, key: "fill" });
      group.map.assign({ target: group.root, key: "fill", value: "red" });
      return null;
    });
    await doc.author((group) => {
      group.require(fill, "operation");
      group.map.assign({ target: group.root, key: "fill", value: "blue" });
      return null;
    });
    await doc.author((group) => {
      group.require(stroke, "operation");
      group.require(absent, "operation");
      group.map.assign({ target: group.root, key: "stroke", value: "blue" });
      return null;
    });

    const [, , stale, unrelated] = published.map(
      (bytes) => Update.decode(new Uint8Array(bytes)).frames,
    );
    expect(first(stale).requirements).toHaveLength(1);
    expect(first(unrelated).requirements).toHaveLength(2);
    const component = new FieldEngine(0n);
    component.replay(first(published));
    // The stale group stands on the reassignment, so it waits for it rather than being judged.
    expect(component.admit("doc", stale)).toEqual({ deferred: true });
    component.replay(last(published.slice(0, 2)));
    expect(component.materialize("doc")).toEqual({ fill: "red", stroke: "black" });
    expect(holds(component, "doc", stale)).toBe(false);
    component.replay(last(published.slice(0, 3)));
    expect(holds(component, "doc", unrelated)).toBe(true);

    await doc.close();
    await store.close();
  });

  test("a native set group requires the add it observed, not the membership", async () => {
    const store = await open(tmp("native_requirement_set.db"));
    await store.setup(rootSchema);
    const rows = [
      "roots|00000000000040008000000000000006",
      "roots|00000000000040008000000000000007",
    ];
    const published: ArrayBuffer[] = [];
    const sets = [];
    for (const rowId of rows) {
      await commitRoot(store, rowId, `roots:${rowId}`);
      sets.push(
        await Field.open<unknown, "set", Value>(
          native(store),
          { table: "roots", rowId, field: "set", kind: "set" },
          async (update) => {
            if (rowId === rows[0]) published.push(update.slice(0));
            const staged = new Staged();
            const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
            await writer.field.merge("roots", branded("roots", rowId), "set", { update });
            await store.commit(staged.batch());
          },
        ),
      );
    }
    const [set, other] = sets;
    if (set === undefined || other === undefined) throw new Error("both sets open");

    const first = await set.author((group) => group.set.add({ target: group.root, value: "a" }));
    const second = await set.author((group) => group.set.add({ target: group.root, value: "a" }));
    const seen = await set.observation.get({ set: null, member: "a" });
    const absent = await set.observation.get({ set: null, member: "b" });
    expect(seen).toMatchObject({ kind: "set", target: null, member: "a" });
    expect(seen.operationId?.key).toBe(first.result.key);
    expect(seen.operationId?.key).not.toBe(second.result.key);
    expect(await set.root.has({ value: "a" })).toBe(true);
    expect(await set.root.has({ value: "b" })).toBe(false);
    expect(absent.operationId).toBeNull();

    await set.author((group) => {
      group.set.retract({ target: group.root, value: "a" });
      group.set.add({ target: group.root, value: "a" });
      return null;
    });
    await set.author((group) => {
      group.require(seen, "operation");
      group.set.add({ target: group.root, value: "z" });
      return null;
    });
    await set.author((group) => {
      group.require(absent, "operation");
      group.set.add({ target: group.root, value: "y" });
      return null;
    });
    const frames = published.map((bytes) => Update.decode(new Uint8Array(bytes)).frames);
    const [, , , stale, unrelated] = frames;
    if (stale === undefined || unrelated === undefined) throw new Error("five groups published");
    const [firstAdd, secondAdd, reAdded] = published;
    if (!firstAdd || !secondAdd || !reAdded) throw new Error("adds published");
    const component = new FieldEngine(0n);
    component.replay(firstAdd);
    component.replay(secondAdd);
    expect(component.admit("set", stale)).toEqual({ deferred: true });
    component.replay(reAdded);
    expect(component.materialize("set")).toEqual(["a"]);
    expect(holds(component, "set", stale)).toBe(false);
    const staleBytes = published[3];
    if (staleBytes === undefined) throw new Error("the stale group was published");
    component.replay(staleBytes);
    expect(holds(component, "set", unrelated)).toBe(true);

    await expect(
      other.author((group) => group.set.add({ target: group.root, value: { b: 1, a: 2 } })),
    ).rejects.toThrow(/memberSchemaMismatch/);
    expect(await other.root.has({ value: { a: 2, b: 1 } })).toBe(false);
    const bag = await Field.open<unknown, "set", Value>(
      native(store),
      { table: "roots", rowId: rows[1] ?? "", field: "bag", kind: "set" },
      async (update) => {
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rows[1] ?? ""), "bag", { update });
        await store.commit(staged.batch());
      },
    );
    const spelled = await bag.author((group) =>
      group.set.add({ target: group.root, value: { b: 1, a: 2 } }),
    );
    const respelled = await bag.observation.get({ set: null, member: { a: 2, b: 1 } });
    expect(respelled.operationId?.key).toBe(spelled.result.key);
    expect(await bag.root.has({ value: { a: 2, b: 1 } })).toBe(true);
    await bag.close();

    await other.author((group) => {
      group.set.add({ target: group.root, value: "a" });
      return null;
    });
    const foreign = await other.observation.get({ set: null, member: "a" });
    await expect(
      set.author((group) => {
        group.require(foreign, "operation");
        group.set.add({ target: group.root, value: "x" });
        return null;
      }),
    ).rejects.toThrow(/scopeMismatch/);

    for (const each of sets) await each.close();
    await store.close();
  });

  test("a native plan refuses evidence from another field and a selector of the wrong kind", async () => {
    const store = await open(tmp("native_requirement_scope.db"));
    await store.setup(rootSchema);
    const rows = [
      "roots|00000000000040008000000000000004",
      "roots|00000000000040008000000000000005",
    ];
    const docs = [];
    for (const rowId of rows) {
      await commitRoot(store, rowId, `roots:${rowId}`);
      docs.push(
        await Field.open<unknown, "map">(
          native(store),
          { table: "roots", rowId, field: "doc", kind: "doc" },
          async (update) => {
            const staged = new Staged();
            const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
            await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
            await store.commit(staged.batch());
          },
        ),
      );
    }
    const [mine, theirs] = docs;
    if (mine === undefined || theirs === undefined) throw new Error("both fields open");
    for (const doc of docs) {
      await doc.author((group) => {
        group.map.assign({ target: group.root, key: "fill", value: "red" });
        return null;
      });
    }
    const foreign = await theirs.observation.get({ map: null, key: "fill" });
    const own = await mine.observation.get({ map: null, key: "fill" });
    const write = (observation: typeof own) =>
      mine.author((group) => {
        group.require(observation, "operation");
        group.map.assign({ target: group.root, key: "fill", value: "blue" });
        return null;
      });

    await expect(write(foreign)).rejects.toThrow(/scopeMismatch/);
    await expect(
      write(forged<typeof own>({ kind: "cell", target: null, operationId: own.operationId })),
    ).rejects.toThrow();
    await expect(mine.observation.get({ cell: null })).rejects.toThrow();
    await expect(mine.observation.get({ set: null, member: "fill" })).rejects.toThrow();
    await expect(
      write(forged<typeof own>({ kind: "set", target: null, member: "fill", operationId: null })),
    ).rejects.toThrow();
    await expect(write(own)).resolves.toMatchObject({ result: null });

    for (const doc of docs) await doc.close();
    await store.close();
  });

  test("a native group requires the placement of the sequence element it observed", async () => {
    const store = await open(tmp("native_requirement_sequence.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000006";
    await commitRoot(store, rowId, "roots:requirement-sequence");
    const published: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );

    const { result: elements } = await doc.author((group) => {
      const sequence = group.sequence();
      group.map.assign({ target: group.root, key: "list", value: sequence });
      const a = group.sequence.insert({ target: sequence, at: { type: "start" }, value: "a" });
      const b = group.sequence.insert({
        target: sequence,
        at: { type: "after", anchor: a.positionId },
        value: "b",
      });
      return { a: a.positionId, b: b.id };
    });
    const list = ref((await doc.root.get({ key: "list" }))?.value, "sequence");
    const held = await doc.container.get({ ref: list });
    if (!held || held.state !== "active") throw new Error("sequence is not active");

    const seen = await doc.observation.get({ sequence: list, element: elements.b });
    const read = await held.handle.get({ id: elements.b });
    expect(seen.kind).toBe("sequence");
    expect(seen.positionId?.key).toBe(read?.positionId.key);

    await doc.author((group) => {
      group.sequence.move({ target: list.id, element: elements.b, at: { type: "start" } });
      return null;
    });
    await doc.author((group) => {
      group.sequence.move({
        target: list.id,
        element: elements.b,
        at: { type: "after", anchor: elements.a },
      });
      return null;
    });
    const fresh = await doc.observation.get({ sequence: list, element: elements.b });
    expect(fresh.positionId?.key).toBe((await held.handle.get({ id: elements.b }))?.positionId.key);
    expect(fresh.positionId?.key).not.toBe(seen.positionId?.key);

    const guarded = (observation: typeof seen) =>
      doc.author((group) => {
        group.require(observation, "operation");
        group.map.assign({ target: group.root, key: "stroke", value: "blue" });
        return null;
      });
    await guarded(seen);
    await guarded(fresh);
    const [, , , stale, current] = published.map(
      (bytes) => Update.decode(new Uint8Array(bytes)).frames,
    );
    const component = new FieldEngine(0n);
    for (const update of published.slice(0, 3)) component.replay(update);
    expect(holds(component, "doc", stale)).toBe(false);
    component.replay(last(published.slice(0, 4)));
    expect(holds(component, "doc", current)).toBe(true);

    await doc.author((group) => {
      group.sequence.retract({ target: list.id, element: elements.b });
      return null;
    });
    expect(
      (await doc.observation.get({ sequence: list, element: elements.b })).positionId,
    ).toBeNull();

    await expect(
      doc.observation.get({
        map: forged<ContainerRef<unknown, "map">>({ id: list.id, kind: "map" }),
        key: "x",
      }),
    ).rejects.toThrow();
    await expect(guarded(forged<typeof seen>({ ...fresh, target: null }))).rejects.toThrow();

    await doc.close();
    await store.close();
  });

  test("a native range requirement guards the members between two captured gaps", async () => {
    const store = await open(tmp("native_requirement_range.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000009";
    await commitRoot(store, rowId, "roots:requirement-range");
    const published: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );
    const { result: placed } = await doc.author((group) => {
      const sequence = group.sequence();
      group.map.assign({ target: group.root, key: "list", value: sequence });
      const other = group.sequence();
      group.map.assign({ target: group.root, key: "other", value: other });
      group.sequence.insert({ target: other, at: { type: "start" }, value: "z" });
      const text = group.text();
      group.map.assign({ target: group.root, key: "text", value: text });
      group.text.insert({ target: text, at: { type: "start" }, text: "abcd" });
      let anchor = group.sequence.insert({ target: sequence, at: { type: "start" }, value: 0 });
      const positions = [anchor.positionId];
      for (let value = 1; value < 70; value += 1) {
        anchor = group.sequence.insert({
          target: sequence,
          at: { type: "after", anchor: anchor.positionId },
          value,
        });
        positions.push(anchor.positionId);
      }
      return positions;
    });
    const handle = async <K extends "sequence" | "text">(key: string, kind: K) => {
      const target = ref((await doc.root.get({ key }))?.value, kind);
      const held = await doc.container.get({ ref: target });
      if (!held || held.state !== "active") throw new Error(`${key} is not active`);
      return { target, handle: held.handle };
    };
    const list = await handle("list", "sequence");
    const other = await handle("other", "sequence");
    const text = await handle("text", "text");
    const gap = (index: bigint, affinity: "left" | "right") =>
      list.handle.position.capture({ index, affinity });

    const range = { from: await gap(1n, "left"), to: await gap(3n, "right") };
    const seen = await doc.observation.get({ sequence: list.target, range });
    const page = await list.handle.list({ paginationOpts: { numItems: 4, cursor: null } });
    expect(seen.kind).toBe("sequenceRange");
    expect(seen.members.map(({ key }) => key)).toEqual(
      page.page.slice(1, 3).map(({ positionId }) => positionId.key),
    );
    const typed = {
      from: await text.handle.position.capture({ index: 1n, affinity: "left" }),
      to: await text.handle.position.capture({ index: 3n, affinity: "right" }),
    };
    const letters = await doc.observation.get({ text: text.target, range: typed });
    expect(letters.members.map(({ scalarOffset }) => scalarOffset)).toEqual([1, 2]);

    const guarded = (observation: typeof seen | typeof letters) =>
      doc.author((group) => {
        group.require(observation, "members");
        group.map.assign({ target: group.root, key: "stroke", value: "blue" });
        return null;
      });
    /** A group requiring `observation`, judged against exactly the history it was authored on. */
    const judged = async (observation: typeof seen | typeof letters) => {
      const before = published.length;
      await guarded(observation);
      const component = new FieldEngine(0n);
      for (const update of published.slice(0, before)) component.replay(update);
      const candidate = published[before];
      if (candidate === undefined) throw new Error("the requiring group was published");
      return holds(component, "doc", Update.decode(new Uint8Array(candidate)).frames);
    };
    expect(await judged(seen)).toBe(true);
    expect(await judged(letters)).toBe(true);

    await doc.author((group) => {
      group.sequence.insert({
        target: list.target.id,
        at: { type: "after", anchor: first(placed.slice(1)) },
        value: "x",
      });
      return null;
    });
    expect(await judged(seen)).toBe(false);
    expect(await judged(letters)).toBe(true);

    const after = await doc.observation.get({ sequence: list.target, range });
    await doc.author((group) => {
      group.sequence.insert({
        target: list.target.id,
        at: { type: "after", anchor: first(placed.slice(5)) },
        value: "y",
      });
      group.text.insert({ target: text.target.id, at: { type: "end" }, text: "!" });
      return null;
    });
    expect(await judged(after)).toBe(true);
    expect(await judged(letters)).toBe(true);

    const wide = { from: await gap(0n, "left"), to: await gap(65n, "right") };
    await expect(doc.observation.get({ sequence: list.target, range: wide })).rejects.toThrow(
      /member bound/,
    );
    const page64 = { from: await gap(0n, "left"), to: await gap(64n, "left") };
    expect(
      (await doc.observation.get({ sequence: list.target, range: page64 })).members,
    ).toHaveLength(64);
    await expect(
      doc.observation.get({
        sequence: list.target,
        range: { from: range.to, to: range.from },
      }),
    ).rejects.toThrow(/reversed/);
    await expect(doc.observation.get({ sequence: other.target, range })).rejects.toThrow();
    await expect(guarded({ ...seen, target: other.target })).rejects.toThrow();
    await expect(guarded(forged<typeof seen>({ ...seen, kind: "textRange" }))).rejects.toThrow();

    await doc.close();
    await store.close();
  });

  test("a move anchors on a placement its element has since left, on both engines", async () => {
    const store = await open(tmp("native_superseded_anchor.db"));
    await store.setup(rootSchema);
    const rowId = "roots|0000000000004000800000000000000a";
    await commitRoot(store, rowId, "roots:superseded-anchor");
    const published: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );
    const { result: seeded } = await doc.author((group) => {
      const list = group.sequence();
      group.map.assign({ target: group.root, key: "list", value: list });
      const a = group.sequence.insert({ target: list, at: { type: "start" }, value: "a" });
      const b = group.sequence.insert({
        target: list,
        at: { type: "after", anchor: a.positionId },
        value: "b",
      });
      const c = group.sequence.insert({
        target: list,
        at: { type: "after", anchor: b.positionId },
        value: "c",
      });
      const tree = group.tree();
      group.map.assign({ target: group.root, key: "tree", value: tree });
      const p = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "start" },
        value: "p",
      });
      const q = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "after", anchor: p.positionId },
        value: "q",
      });
      const n = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "after", anchor: q.positionId },
        value: "n",
      });
      const m = group.tree.insert({ target: tree, parent: null, at: { type: "end" }, value: "m" });
      return {
        a: a.id,
        aPlaced: a.positionId,
        b: b.id,
        c: c.id,
        bPlaced: b.positionId,
        q: q.id,
        qPlaced: q.positionId,
        n: n.id,
        m: m.id,
        mPlaced: m.positionId,
        p: p.id,
      };
    });
    const list = ref((await doc.root.get({ key: "list" }))?.value, "sequence");
    const tree = ref((await doc.root.get({ key: "tree" }))?.value, "tree");

    await doc.author((group) => {
      group.sequence.move({ target: list.id, element: seeded.b, at: { type: "end" } });
      group.tree.move({ target: tree.id, node: seeded.q, parent: seeded.p, at: { type: "start" } });
      return null;
    });
    await doc.author((group) => {
      group.sequence.move({
        target: list.id,
        element: seeded.c,
        at: { type: "after", anchor: seeded.bPlaced },
      });
      group.tree.move({
        target: tree.id,
        node: seeded.n,
        parent: null,
        at: { type: "after", anchor: seeded.qPlaced },
      });
      return null;
    });
    await doc.author((group) => {
      group.sequence.move({
        target: list.id,
        element: seeded.c,
        at: { type: "before", anchor: seeded.bPlaced },
      });
      group.tree.move({
        target: tree.id,
        node: seeded.m,
        parent: null,
        at: { type: "before", anchor: seeded.qPlaced },
      });
      return null;
    });

    await doc.author((group) => {
      group.sequence.move({ target: list.id, element: seeded.a, at: { type: "end" } });
      group.sequence.move({
        target: list.id,
        element: seeded.b,
        at: { type: "after", anchor: seeded.aPlaced },
      });
      group.tree.move({ target: tree.id, node: seeded.m, parent: null, at: { type: "start" } });
      group.tree.move({
        target: tree.id,
        node: seeded.n,
        parent: null,
        at: { type: "after", anchor: seeded.mPlaced },
      });
      return null;
    });

    const component = new FieldEngine(0n);
    for (const update of published) component.import(update);
    expect(await store.merge.value.read({ table: "roots", rowId, field: "doc" })).toEqual(
      component.materialize("doc"),
    );
    const order = await doc.container.get({ ref: list });
    if (order?.state !== "active") throw new Error("list is active");
    const page = await order.handle.list({ paginationOpts: { numItems: 8, cursor: null } });
    expect(page.page.map(({ value }) => value)).toEqual(["b", "c", "a"]);

    await doc.close();
    await store.close();
  });

  test("the device's sequence evidence is what admission judges held", async () => {
    const store = await open(tmp("native_requirement_sequence_parity.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000007";
    await commitRoot(store, rowId, "roots:requirement-sequence-parity");
    const published: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );
    const { result: seeded } = await doc.author((group) => {
      const sequence = group.sequence();
      group.map.assign({ target: group.root, key: "list", value: sequence });
      const a = group.sequence.insert({ target: sequence, at: { type: "start" }, value: "a" });
      const b = group.sequence.insert({
        target: sequence,
        at: { type: "after", anchor: a.positionId },
        value: "b",
      });
      const c = group.sequence.insert({
        target: sequence,
        at: { type: "after", anchor: b.positionId },
        value: "c",
      });
      return { a: a.id, b: b.id, c: c.id };
    });
    const list = ref((await doc.root.get({ key: "list" }))?.value, "sequence");
    const agrees = async (element: typeof seeded.b) => {
      const seen = await doc.observation.get({ sequence: list, element });
      const before = published.length;
      await doc.author((group) => {
        group.require(seen, "operation");
        group.map.assign({ target: group.root, key: "probe", value: before });
        return null;
      });
      const component = new FieldEngine(0n);
      for (const update of published.slice(0, before)) component.import(update);
      const frames = Update.decode(new Uint8Array(published[before] ?? new ArrayBuffer(0))).frames;
      return holds(component, "doc", frames);
    };

    await doc.author((group) => {
      group.sequence.move({ target: list.id, element: seeded.b, at: { type: "start" } });
      group.sequence.move({ target: list.id, element: seeded.b, at: { type: "end" } });
      return null;
    });
    expect(await agrees(seeded.b)).toBe(true);

    await doc.author((group) => {
      group.sequence.move({ target: list.id, element: seeded.a, at: { type: "end" } });
      return null;
    });
    const bPlaced = (await doc.observation.get({ sequence: list, element: seeded.b })).positionId;
    if (bPlaced === null) throw new Error("b is placed");
    await doc.author((group) => {
      group.sequence.move({
        target: list.id,
        element: seeded.c,
        at: { type: "after", anchor: bPlaced },
      });
      return null;
    });
    expect(await agrees(seeded.c)).toBe(true);
    expect(await agrees(seeded.a)).toBe(true);

    await doc.author((group) => {
      group.sequence.retract({ target: list.id, element: seeded.b });
      return null;
    });
    await doc
      .author((group) => {
        group.sequence.move({ target: list.id, element: seeded.b, at: { type: "start" } });
        return null;
      })
      .catch(() => undefined);
    expect(await agrees(seeded.b)).toBe(true);
    expect(
      (await doc.observation.get({ sequence: list, element: seeded.b })).positionId,
    ).toBeNull();

    await doc.close();
    await store.close();
  });

  test("a sequence requirement refuses an element another sequence holds", async () => {
    const store = await open(tmp("native_requirement_sequence_foreign.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000008";
    await commitRoot(store, rowId, "roots:requirement-sequence-foreign");
    const published: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );
    const { result: foreign } = await doc.author((group) => {
      const first = group.sequence();
      const second = group.sequence();
      group.map.assign({ target: group.root, key: "first", value: first });
      group.map.assign({ target: group.root, key: "second", value: second });
      group.sequence.insert({ target: first, at: { type: "start" }, value: "a" });
      return group.sequence.insert({ target: second, at: { type: "start" }, value: "f" }).id;
    });
    const first = ref((await doc.root.get({ key: "first" }))?.value, "sequence");
    const second = ref((await doc.root.get({ key: "second" }))?.value, "sequence");
    const there = await doc.observation.get({ sequence: second, element: foreign });
    const here = await doc.observation.get({ sequence: first, element: foreign });
    expect(there.positionId).not.toBeNull();
    expect(here.positionId).toBeNull();
    const guarded = (observation: typeof here) =>
      doc.author((group) => {
        group.require(observation, "operation");
        group.map.assign({ target: group.root, key: "probe", value: 1 });
        return null;
      });

    await expect(guarded({ ...there, target: first })).rejects.toThrow(/InvalidReference/);
    const before = published.length;
    await guarded(here);
    const component = new FieldEngine(0n);
    for (const update of published.slice(0, before)) component.import(update);
    const frames = Update.decode(new Uint8Array(published[before] ?? new ArrayBuffer(0))).frames;
    expect(holds(component, "doc", frames)).toBe(false);

    await doc.close();
    await store.close();
  });

  test("a native tree requirement holds a node's placement, not its location", async () => {
    const store = await open(tmp("native_tree_requirement.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000006";
    await commitRoot(store, rowId, "roots:tree-requirement");
    const published: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );
    const component = new FieldEngine(0n);
    const admitted = () => {
      for (const update of published.splice(0)) component.replay(update);
    };
    const held = async (observation: PointObservation<unknown>) => {
      admitted();
      await doc.author((group) => {
        group.require(observation, "operation");
        group.map.assign({ target: group.root, key: "x", value: "1" });
        return null;
      });
      const [candidate] = published.splice(0);
      if (candidate === undefined) throw new Error("the requiring group was published");
      const verdict = holds(component, "doc", Update.decode(new Uint8Array(candidate)).frames);
      // The device holds what it authored, and its next groups stand on it.
      component.replay(candidate);
      return verdict;
    };

    const { result: nodes } = await doc.author((group) => {
      const tree = group.tree();
      group.map.assign({ target: group.root, key: "t", value: tree });
      const p = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "start" },
        value: "p",
      });
      const n = group.tree.insert({
        target: tree,
        parent: p.id,
        at: { type: "start" },
        value: "n",
      });
      const q = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "after", anchor: p.positionId },
        value: "q",
      });
      return { p: p.id, n: n.id, q: q.id };
    });
    const tree = ref((await doc.root.get({ key: "t" }))?.value, "tree");
    const handle = await doc.container.get({ ref: tree });
    if (handle?.state !== "active") throw new Error("the tree is active");
    const observe = (node: typeof nodes.n) => doc.observation.get({ tree, node });

    const seen = await observe(nodes.n);
    expect(seen.positionId?.key).toBe((await handle.handle.get({ id: nodes.n }))?.positionId.key);
    expect(await held(seen)).toBe(true);

    await doc.author((group) => {
      group.tree.move({ target: tree.id, node: nodes.n, parent: nodes.q, at: { type: "start" } });
      return null;
    });
    await doc.author((group) => {
      group.tree.move({ target: tree.id, node: nodes.n, parent: nodes.p, at: { type: "start" } });
      return null;
    });
    expect((await handle.handle.get({ id: nodes.n }))?.parentNodeId?.key).toBe(nodes.p.key);
    expect(await held(seen)).toBe(false);
    expect(await held(await observe(nodes.n))).toBe(true);

    const { id: sheltering, result: parent } = await doc.author((group) => {
      const r = group.tree.insert({
        target: tree.id,
        parent: null,
        at: { type: "end" },
        value: "r",
      });
      return r.id;
    });
    const { result: child } = await doc.author((group) => {
      const c = group.tree.insert({ target: tree.id, parent, at: { type: "start" }, value: "c" });
      return c.id;
    });
    const sheltered = await observe(child);
    expect(sheltered.positionId).not.toBeNull();
    await doc.group.visibility.assign({ targetGroupId: sheltering, visible: false });
    expect(await handle.handle.get({ id: child })).toBeNull();
    const orphan = await observe(child);
    expect(orphan.positionId).toBeNull();
    expect(await held(orphan)).toBe(true);
    expect(await held(sheltered)).toBe(false);

    await doc.author((group) => {
      group.tree.retract({ target: tree.id, node: nodes.p });
      return null;
    });
    expect(await handle.handle.get({ id: nodes.n })).toBeNull();
    const gone = await observe(nodes.n);
    expect(gone.positionId).toBeNull();
    expect(await held(gone)).toBe(true);
    expect(await held(await observe(nodes.q))).toBe(true);

    const { id: groupId } = await doc.author((group) => {
      group.map.assign({ target: group.root, key: "y", value: "1" });
      return null;
    });
    const operationId = (await doc.root.get({ key: "y" }))?.operationId;
    const naming = (node: unknown) =>
      doc.author((group) => {
        group.require(forged({ ...gone, node }), "operation");
        group.map.assign({ target: group.root, key: "x", value: "2" });
        return null;
      });
    await expect(naming(groupId)).rejects.toThrow(/unknownIdentity/);
    await expect(naming(operationId)).rejects.toThrow(/wrongIdentityKind/);
    await expect(doc.observation.get({ tree: null, node: nodes.n })).rejects.toThrow();

    await doc.close();
    await store.close();
  });

  test("a native field refuses a self-republishing insert and keeps reading", async () => {
    const store = await open(tmp("native_inert_cycle.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000009";
    await commitRoot(store, rowId, "roots:inert");
    const merge = async (update: Uint8Array) => {
      const staged = new Staged();
      const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
      await writer.field.merge("roots", branded("roots", rowId), "doc", {
        update: update.slice().buffer,
      });
      await store.commit(staged.batch());
    };
    const list = operationId(ACTOR, 0n, 0);
    const reference = { kind: "container", operationId: list } as const;
    await merge(
      frame(
        ACTOR,
        0n,
        [],
        [
          { type: "containerCreate", kind: 4 },
          {
            type: "mapAssign",
            address: null,
            key: new TextEncoder().encode("list"),
            value: reference,
          },
        ],
      ).bytes,
    );
    await expect(
      merge(
        frame(
          ACTOR,
          1n,
          [{ actor: ACTOR, counter: 0n, height: 1n }],
          [{ type: "sequenceInsert", address: list, after: null, value: reference }],
        ).bytes,
      ),
    ).rejects.toThrow(/refused ownerNotUnique/);
    expect(await store.merge.value.read({ table: "roots", rowId, field: "doc" })).toEqual({
      list: [],
    });
    await store.close();
  });

  test("a device reads the collaborative field of a row it just inserted and has not pushed", async () => {
    const store = await open(tmp("native_pushed_insert_lineage.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000011";
    const mutationId = crypto.randomUUID();
    await store.commit(
      {
        deletes: [],
        docWrites: [
          {
            table: "roots",
            id: rowId,
            data: { bag: [], count: 0, doc: {}, set: [], text: "" },
            cols: {},
            creationTime: 1,
          },
        ],
        freshIds: [{ table: "roots", id: rowId }],
      },
      {
        changes: "omit",
        source: "local",
        mutation: "push",
        mutationId,
        push: { json: JSON.stringify({ mutationId, merge: [] }), nowMs: 1 },
      },
    );
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async () => undefined,
    );
    await expect(doc.root.get({ key: "missing" })).resolves.toBeNull();
    await doc.close();
    await store.close();
  });

  test("an empty field on a fresh local row reads as its kind's empty value before any group", async () => {
    const store = await open(tmp("native_fresh_local_empty.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000013";
    const mutationId = crypto.randomUUID();
    await store.commit(
      {
        deletes: [],
        docWrites: [
          {
            table: "roots",
            id: rowId,
            data: { bag: [], count: 0, doc: {}, set: [], text: "" },
            cols: {},
            creationTime: 1,
          },
        ],
        freshIds: [{ table: "roots", id: rowId }],
      },
      {
        changes: "omit",
        source: "local",
        mutation: "push",
        mutationId,
        push: { json: JSON.stringify({ mutationId, merge: [] }), nowMs: 1 },
      },
    );
    const mapped = "roots|00000000000040008000000000000015";
    await commitRoot(store, mapped, "roots:fresh-mapped");
    const empty = [
      ["doc", {}],
      ["text", ""],
      ["count", 0],
      ["set", []],
    ] as const;
    for (const row of [rowId, mapped]) {
      for (const [field, value] of empty) {
        const opened = await Field.open(
          native(store),
          { table: "roots", rowId: row, field, kind: field },
          async () => undefined,
        );
        expect(await store.merge.value.read({ table: "roots", rowId: row, field })).toEqual(value);
        await opened.close();
      }
      const doc = await Field.open<unknown, "map">(
        native(store),
        { table: "roots", rowId: row, field: "doc", kind: "doc" },
        async () => undefined,
      );
      await expect(doc.root.get({ key: "title" })).resolves.toBeNull();
      await doc.close();
    }
    await store.close();
  });

  test("a field whose history arrives only by a local foreign merge reads the merged value", async () => {
    const author = await open(tmp("native_foreign_merge_author.db"));
    const reader = await open(tmp("native_foreign_merge_reader.db"));
    const rowId = "roots|00000000000040008000000000000014";
    for (const store of [author, reader]) {
      await store.setup(rootSchema);
      await commitRoot(store, rowId, "roots:foreign-merge");
    }
    const updates: ArrayBuffer[] = [];
    const doc = await Field.open<unknown, "map">(
      native(author),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        updates.push(update.slice(0));
      },
    );
    await doc.author((group) => {
      group.map.assign({ target: group.root, key: "title", value: "shipped" });
      return null;
    });
    const [update] = updates;
    if (update === undefined) throw new Error("the group was published");
    const staged = new Staged();
    const writer = new Writer(reader, tables(rootSchema), new Ids(), staged);
    await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
    await reader.commit(staged.batch());

    const merged = await Field.open<unknown, "map">(
      native(reader),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async () => undefined,
    );
    expect((await merged.root.get({ key: "title" }))?.value).toBe("shipped");
    expect(await reader.merge.value.read({ table: "roots", rowId, field: "doc" })).toEqual({
      title: "shipped",
    });
    await merged.close();
    await doc.close();
    await author.close();
    await reader.close();
  });

  test("the component re-derives a device's text seed longer than one insertion", async () => {
    const store = await open(tmp("native_long_text_seed.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000012";
    await commitRoot(store, rowId, "roots:long-seed");
    const seed = "é".repeat(70_000) + "end";
    const result = await store.commit({
      deletes: [],
      docWrites: [],
      mergeOps: [
        {
          table: "roots",
          id: rowId,
          field: "text",
          seed,
          kind: "text.splice",
          index: 0,
          delete: 0,
          insert: "x",
        },
      ],
    });
    const [effect] = result.mergeOps ?? [];
    if (effect === undefined) throw new Error("the splice wrote no merge effect");
    const engine = new FieldEngine(0n);
    await expect(
      engine.verify(
        {
          kind: "text",
          actorId: effect.actorId,
          intent: { ...JSON.parse(effect.intentJson), seed },
        },
        Uint8Array.from(Buffer.from(effect.payload, "base64")).buffer,
      ),
    ).resolves.toBe("admitted");
    await store.close();
  });

  test("native field observation and empty recovery survive flush, close, and reopen", async () => {
    const store = await open(tmp("native_field_observation_reopen.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000004";
    await commitRoot(store, rowId, "roots:observation");

    const apply = async (update: ArrayBuffer) => {
      const staged = new Staged();
      const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
      await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
      await store.commit(staged.batch());
    };
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      apply,
    );
    const changes: number[] = [];
    const statuses: Array<{ lifecycle: string; draft: boolean }> = [];
    const stopChanges = doc.change.subscribe({ listener: () => changes.push(changes.length) });
    const stopStatuses = doc.status.subscribe({ listener: (status) => statuses.push(status) });

    await doc.author((author) => {
      author.map.assign({ target: author.root, key: "title", value: "observed" });
      return null;
    });
    await doc.flush();
    await vi.waitFor(() => expect(changes).toEqual([0]));
    expect(doc.status.get()).toEqual({ lifecycle: "ready", draft: true, error: null });
    expect(statuses).toContainEqual({ lifecycle: "ready", draft: true, error: null });
    await expect(doc.root.get({ key: "title" })).resolves.toMatchObject({ value: "observed" });

    const changePage = await doc.change.list({ paginationOpts: { numItems: 64, cursor: null } });
    expect(changePage.page).not.toHaveLength(0);
    expect(changePage.page.some((change) => change.type === "map")).toBe(true);

    await doc.close();
    expect(doc.status.get().lifecycle).toBe("closed");
    await expect(doc.root.get({ key: "title" })).rejects.toThrow("Field is closed");
    await expect(
      doc.change.list({ paginationOpts: { numItems: 1, cursor: null } }),
    ).rejects.toThrow("Field is closed");
    stopChanges();
    stopStatuses();

    const reopened = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      apply,
    );
    await expect(reopened.root.get({ key: "title" })).resolves.toMatchObject({ value: "observed" });
    await reopened.close();
    await store.close();
  });

  // Waits on main 663bd0a1 (scalar selections spelled as runs) landing in the plan and binding.
  test("native doc authors round-trip an owned text container through materialized reads", async () => {
    const markKey = "bold";
    const markValue = true;
    const store = await open(tmp("native_dynamic_text_round_trip.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000002";
    await commitRoot(store, rowId, "roots:dynamic-text");

    const published: ArrayBuffer[] = [];
    const committed: string[] = [];
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        const result = await store.commit(staged.batch());
        committed.push(...(result.mergeOps ?? []).map((operation) => operation.payload));
      },
    );
    const authored = await doc.author((group) => {
      const dynamic = group.text();
      group.map.assign({ target: group.root, key: "body", value: dynamic });
      const insertion = group.text.insert({
        target: dynamic,
        at: { type: "start" },
        text: "abc",
      });
      group.text.mark.assign({
        target: dynamic,
        scalars: [{ operationId: insertion.id, scalarOffset: 0, count: 1 }],
        key: markKey,
        value: markValue,
        affinity: { start: "fixed", end: "expand" },
      });
      return { body: dynamic, write: insertion.id };
    });
    await doc.author((group) => {
      group.text.insert({
        target: authored.result.body,
        at: { type: "after", anchor: { operationId: authored.result.write, scalarOffset: 0 } },
        text: "X",
      });
      return null;
    });

    expect(published).toHaveLength(2);
    expect(committed).toHaveLength(2);
    expect(committed.map((payload) => Uint8Array.from(Buffer.from(payload, "base64")))).toEqual(
      published.map((update) => new Uint8Array(update)),
    );
    const component = new FieldEngine(0n);
    component.import(first(published));
    expect(component.materialize("doc")).toEqual({ body: "abc" });
    component.import(last(published));
    expect(component.materialize("doc")).toEqual({ body: "aXbc" });

    const root = await doc.root.get({ key: "body" });
    expect(root?.value).toMatchObject({ kind: "text" });
    const dynamic = await doc.container.get({ ref: ref(root?.value, "text") });
    expect(dynamic?.state).toBe("active");
    if (!dynamic || dynamic.state !== "active") throw new Error("dynamic text is not active");

    const page = await dynamic.handle.list({ paginationOpts: { numItems: 64, cursor: null } });
    // The mark expands at its end, so the insertion after `a` joins its run.
    expect(page).toMatchObject({
      page: [
        { text: "aX", marks: [{ key: markKey, value: markValue }] },
        { text: "bc", marks: [] },
      ],
      isDone: true,
      continueCursor: "",
    });
    const scalar = first(first(page.page).scalars);
    await expect(
      dynamic.handle.mark.list({ scalarId: scalar, paginationOpts: { numItems: 8, cursor: null } }),
    ).resolves.toMatchObject({ page: [{ key: markKey, value: markValue }], isDone: true });
    const end = await dynamic.handle.position.capture({
      index: 4n,
      affinity: "right",
    });
    await expect(
      dynamic.handle.list({ position: end, paginationOpts: { numItems: 64, cursor: null } }),
    ).resolves.toMatchObject({ page: [], isDone: true });

    await doc.close();
    await store.close();
  });

  // The native executor once returned a group's result still encoded; a result is decoded like a
  // read's, so the binding splices what a group wrote in from it without reading the text back.
  test("a group's result resolves its primitives, and a text write it names anchors the next group", async () => {
    const store = await open(tmp("native_result.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000011";
    await commitRoot(store, rowId, "roots:result");
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );
    const { result } = await doc.author((group) => {
      const text = group.text();
      group.map.assign({ target: group.root, key: "text", value: text });
      const write = group.text.insert({ target: text, at: { type: "start" }, text: "ac" });
      return {
        count: write.scalarCount,
        offset: 1,
        label: "first",
        write: write.id,
        text,
        none: null,
      };
    });
    expect(result).toMatchObject({ count: 2, offset: 1, label: "first", none: null });
    expect(result.write).toMatchObject({ key: expect.any(String) });

    await doc.author((group) => {
      group.text.insert({
        target: result.text,
        at: {
          type: "after",
          anchor: { operationId: result.write, scalarOffset: result.offset - 1 },
        },
        text: "b",
      });
      return null;
    });
    const text = await doc.container.get({ ref: { id: result.text, kind: "text" } });
    if (text?.state !== "active") throw new Error("text is not active");
    const page = await text.handle.list({ paginationOpts: { numItems: 8, cursor: null } });
    expect(page.page.map((run) => run.text).join("")).toBe("abc");
    await doc.close();
    await store.close();
  });

  test("native doc fields retain every dynamic container through one publication and reopen", async () => {
    const path = tmp("native_dynamic_container_matrix.db");
    const rowId = "roots|00000000000040008000000000000005";
    let store = await open(path);
    await store.setup(rootSchema);
    await commitRoot(store, rowId, "roots:dynamic-matrix");

    const published: ArrayBuffer[] = [];
    const committed: string[] = [];
    const apply = async (update: ArrayBuffer) => {
      published.push(update.slice(0));
      const staged = new Staged();
      const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
      await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
      const result = await store.commit(staged.batch());
      committed.push(...(result.mergeOps ?? []).map((operation) => operation.payload));
    };
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      apply,
    );

    await doc.author((group) => {
      const cell = group.cell();
      const count = group.count();
      const set = group.set();
      const map = group.map();
      const sequence = group.sequence();
      const text = group.text();
      const tree = group.tree();
      for (const [key, value] of [
        ["cell", cell],
        ["count", count],
        ["set", set],
        ["map", map],
        ["sequence", sequence],
        ["text", text],
        ["tree", tree],
      ] as const)
        group.map.assign({ target: group.root, key, value });

      group.cell.assign({ target: cell, value: "registered" });
      group.count.add({ target: count, delta: 3n });
      group.set.add({ target: set, value: "kept" });
      group.map.assign({ target: map, key: "live", value: "mapped" });

      const first = group.sequence.insert({
        target: sequence,
        at: { type: "start" },
        value: "first",
      });
      const second = group.sequence.insert({
        target: sequence,
        at: { type: "after", anchor: first.positionId },
        value: "second",
      });
      group.sequence.move({
        target: sequence,
        element: first.id,
        at: { type: "after", anchor: second.positionId },
      });
      group.sequence.retract({ target: sequence, element: second.id });

      group.text.insert({ target: text, at: { type: "start" }, text: "text" });

      const firstNode = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "start" },
        value: "first",
      });
      const secondNode = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "after", anchor: firstNode.positionId },
        value: "second",
      });
      group.tree.move({
        target: tree,
        node: firstNode.id,
        parent: null,
        at: { type: "after", anchor: secondNode.positionId },
      });
      group.tree.retract({ target: tree, node: secondNode.id });
      return null;
    });
    await doc.flush();
    expect(published).toHaveLength(1);
    expect(committed).toHaveLength(1);
    expect(Uint8Array.from(Buffer.from(first(committed), "base64"))).toEqual(
      new Uint8Array(first(published)),
    );
    const component = new FieldEngine(0n);
    component.import(first(published));
    expect(component.materialize("doc")).toEqual({
      cell: "registered",
      count: 3,
      set: ["kept"],
      map: { live: "mapped" },
      sequence: ["first"],
      text: "text",
      tree: [
        {
          id: expect.any(String),
          value: "first",
          children: [],
        },
      ],
    });
    await expect(doc.root.get({ key: "cell" })).resolves.toMatchObject({
      value: { kind: "cell" },
    });
    const sequenceState = await doc.container.get({
      ref: ref((await doc.root.get({ key: "sequence" }))?.value, "sequence"),
    });
    if (!sequenceState || sequenceState.state !== "active")
      throw new Error("sequence is not active");
    const sequenceStart = await sequenceState.handle.position.capture({
      index: 0n,
      affinity: "right",
    });
    const treeState = await doc.container.get({
      ref: ref((await doc.root.get({ key: "tree" }))?.value, "tree"),
    });
    if (!treeState || treeState.state !== "active") throw new Error("tree is not active");
    const treeStart = await treeState.handle.position.capture({
      parentNodeId: null,
      index: 0n,
      affinity: "right",
    });
    expect(
      (
        await doc.container.get({
          ref: ref((await doc.root.get({ key: "text" }))?.value, "text"),
        })
      )?.state,
    ).toBe("active");
    await doc.close();
    await store.close();

    store = await open(path);
    await store.setup(rootSchema);
    const reopened = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async () => undefined,
    );
    const active = async <
      Kind extends "cell" | "count" | "set" | "map" | "sequence" | "text" | "tree",
    >(
      key: string,
      kind: Kind,
    ) => {
      const entry = await reopened.root.get({ key });
      expect(entry?.value).toMatchObject({ kind });
      const container = await reopened.container.get({ ref: ref(entry?.value, kind) });
      expect(container?.state).toBe("active");
      if (!container || container.state !== "active") throw new Error(`${kind} is not active`);
      return container.handle;
    };

    const cell = await active("cell", "cell");
    await expect(cell.get()).resolves.toMatchObject({ value: "registered" });
    const count = await active("count", "count");
    await expect(count.get()).resolves.toBe(3n);
    const set = await active("set", "set");
    await expect(set.has({ value: "kept" })).resolves.toBe(true);
    await expect(set.list({ paginationOpts: { numItems: 1, cursor: null } })).resolves.toEqual({
      page: ["kept"],
      isDone: true,
      continueCursor: "",
    });
    const map = await active("map", "map");
    await expect(
      map.list({ paginationOpts: { numItems: 1, cursor: null } }),
    ).resolves.toMatchObject({
      page: [{ key: "live", value: "mapped" }],
      isDone: true,
      continueCursor: "",
    });
    const sequence = await active("sequence", "sequence");
    await expect(
      sequence.list({ paginationOpts: { numItems: 1, cursor: null } }),
    ).resolves.toMatchObject({
      page: [{ value: "first" }],
      isDone: true,
      continueCursor: "",
    });
    await expect(
      sequence.list({ position: sequenceStart, paginationOpts: { numItems: 1, cursor: null } }),
    ).resolves.toMatchObject({ page: [{ value: "first" }] });
    const text = await active("text", "text");
    await expect(
      text.list({ paginationOpts: { numItems: 4, cursor: null } }),
    ).resolves.toMatchObject({
      page: [{ text: "text" }],
      isDone: true,
      continueCursor: "",
    });
    const tree = await active("tree", "tree");
    await expect(
      tree.list({ parentNodeId: null, paginationOpts: { numItems: 1, cursor: null } }),
    ).resolves.toMatchObject({ page: [{ value: "first" }], isDone: true, continueCursor: "" });
    await expect(
      tree.list({
        parentNodeId: null,
        position: treeStart,
        paginationOpts: { numItems: 1, cursor: null },
      }),
    ).resolves.toMatchObject({ page: [{ value: "first" }] });

    await reopened.close();
    await store.close();
  });

  test("binds fresh params per call instead of reusing the cached plan", async () => {
    const store = await open(tmp("native_cache.db"));
    await store.setup(schema);
    await store.commit({
      docWrites: [issue("a", "A", "open"), issue("b", "B", "closed")],
      deletes: [],
    });
    const byStatus = (value: string) =>
      store.doc.page.read({
        table: "issues",
        index: "by_status",
        bounds: [{ kind: "eq", value }],
        order: "asc",
      });
    expect((await byStatus("open")).docs.map((doc) => doc._id)).toEqual(["a"]);
    expect((await byStatus("closed")).docs.map((doc) => doc._id)).toEqual(["b"]);
    await store.close();
  });

  test("native schedule writes reject running jobs without a lease", async () => {
    const store = await open(tmp("native_schedule_exact_state.db"));
    await store.setup(schema);
    await expect(
      store.schedule.write(
        forged({
          jobId: "_scheduled_functions|local",
          kind: "mutation",
          name: "tasks:run",
          args: "{}",
          dueTime: 1,
          state: "running",
          createdTime: 1,
          updatedTime: 1,
        }),
      ),
    ).rejects.toThrow("invalid scheduled job state: running");
    await store.close();
  });

  test("native commits reject partial terminal metadata", async () => {
    const store = await open(tmp("native_commit_exact_metadata.db"));
    await store.setup(schema);
    await expect(
      store.commit(
        { deletes: [], docWrites: [] },
        forged({
          changes: "omit",
          mutation: "terminal",
          mutationArgs: "{}",
          mutationIsFresh: false,
          mutationId: "mutation:partial",
          mutationName: "issues:send",
          mutationResult: "null",
          push: { json: "{}" },
          source: "local",
        }),
      ),
    ).rejects.toThrow("invalid exact commit metadata");
    await store.close();
  });

  test("plans Convex field paths through storage column aliases", async () => {
    const store = await open(tmp("native_aliases.db"));
    await store.setup(aliasSchema);
    const first = store.clock.read();
    await store.commit({
      docWrites: [
        {
          table: "users",
          id: "users|a",
          data: { profile: { email: "a@example.com" } },
          cols: { idx_profile_email: "a@example.com" },
          creationTime: first,
        },
        {
          table: "users",
          id: "users|b",
          data: { profile: { email: "b@example.com" } },
          cols: { idx_profile_email: "b@example.com" },
          creationTime: store.clock.read(),
        },
      ],
      deletes: [],
    });

    expect(
      (
        await store.doc.page.read({
          table: "users",
          index: "by_email",
          bounds: [{ kind: "eq", value: "b@example.com" }],
          order: "asc",
        })
      ).docs.map((doc) => doc._id),
    ).toEqual(["users|b"]);
    expect(
      (
        await store.doc.page.read({
          table: "users",
          index: "by_creation_time",
          bounds: [{ kind: "range", lower: first, lowerInclusive: true }],
          order: "asc",
        })
      ).docs.map((doc) => doc._id),
    ).toEqual(["users|a", "users|b"]);
    expect(
      (
        await store.doc.page.read({
          table: "users",
          index: "by_id",
          bounds: [{ kind: "eq", value: "users|a" }],
          order: "asc",
        })
      ).docs.map((doc) => doc._id),
    ).toEqual(["users|a"]);
    await store.close();
  });

  test("resumes a scan strictly after an explicit key tuple", async () => {
    const store = await open(tmp("native_resume_key.db"));
    await store.setup(schema);
    await store.commit({
      docWrites: [issue("a", "A", "open"), issue("b", "B", "open"), issue("c", "C", "open")],
      deletes: [],
    });
    const first = await store.doc.page.read({ table: "issues", order: "asc", pageSize: 2 });
    expect(first.cursor).not.toBeNull();
    const boundary = last(first.docs);
    const resumed = await store.doc.page.read({
      table: "issues",
      order: "asc",
      resumeAfterKey: [boundary._creationTime, boundary._id],
    });
    expect(resumed.docs.map((doc) => doc._id)).toEqual(["c"]);

    await expect(
      store.doc.page.read({ table: "issues", order: "desc", cursor: first.cursor! }),
    ).rejects.toThrow("cursor");
    await store.close();
  });

  test("rejects more bounds than the index has columns", async () => {
    const store = await open(tmp("native_too_many_bounds.db"));
    await store.setup(schema);

    await expect(
      store.doc.page.read({
        table: "issues",
        index: "by_status",
        bounds: [
          { kind: "eq", value: "open" },
          { kind: "eq", value: 1 },
          { kind: "eq", value: 2 },
        ],
        order: "asc",
      }),
    ).rejects.toThrow(/more bounds than indexed columns/);
    await store.close();
  });

  test("rejects bounds for unknown tables and indexes", async () => {
    const store = await open(tmp("native_unknown_bound_schema.db"));
    await store.setup(schema);

    await expect(
      store.doc.page.read({
        table: "missing",
        index: "by_status",
        bounds: [{ kind: "eq", value: "open" }],
        order: "asc",
      }),
    ).rejects.toThrow(/missing/);

    await expect(
      store.doc.count.read({
        table: "issues",
        index: "missing",
        bounds: [{ kind: "eq", value: "open" }],
      }),
    ).rejects.toThrow(/unknown index/);

    await store.close();
  });

  test("shares immutable cached docs and invalidates precise cache entries", async () => {
    const store = await open(tmp("native_read_cache_epoch.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });

    const first = await store.doc.read("issues", "a");
    expect(first).toBeDefined();
    const second = await store.doc.read("issues", "a");
    expect(second).toBe(first);
    expect(Object.isFrozen(first)).toBe(true);
    expect(() => {
      fields(first).status = "mutated";
    }).toThrow(TypeError);

    await store.commit({
      docWrites: [
        {
          table: "notes",
          id: "n",
          data: { kind: "memo" },
          cols: { kind: "memo" },
          creationTime: getTimerTime(),
        },
      ],
      deletes: [],
    });
    expect(await store.doc.read("issues", "a")).toBe(first);

    await store.commit({ docWrites: [issue("a", "A2", "closed")], deletes: [] });
    const changed = await store.doc.read("issues", "a");
    expect(changed).not.toBe(first);
    expect(changed?.status).toBe("closed");

    const page = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    const cachedPage = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    expect(cachedPage).toBe(page);
    expect(cachedPage.docs[0]).toBe(page.docs[0]);
    expect(Object.isFrozen(cachedPage)).toBe(true);
    expect(Object.isFrozen(cachedPage.docs[0])).toBe(true);

    await store.commit({
      docWrites: [issue("a", "A3", "closed")],
      deletes: [],
      dataOnlyIds: [{ table: "issues", id: "a" }],
    });
    const closedSpec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "closed" }],
      order: "asc" as const,
    };
    const dataOnlyPage = await store.doc.page.read(closedSpec);
    expect(dataOnlyPage).not.toBe(page);
    expect(dataOnlyPage.docs[0]?.title).toBe("A3");
    expect(await store.doc.page.read(closedSpec)).toBe(dataOnlyPage);

    await store.commit({ docWrites: [issue("b", "B", "closed")], deletes: [] });
    const invalidatedPage = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    expect(invalidatedPage).not.toBe(page);

    await store.close();
  });

  test("refuses to cache a page whose read raced the commit that invalidated it", async () => {
    let releasePage: ((page: { text: string; cursor: null }) => void) | undefined;
    let pageReads = 0;
    const store = adapter({
      clear: async () => undefined,
      clock: () => ({ read: () => 1 }),
      close: async () => undefined,
      commit: async () => ({ changedTables: ["issues"], changes: [], commitSeq: 1 }),
      doc: () => ({
        pageRead: async () => {
          pageReads += 1;
          return await new Promise<{ text: string; cursor: null }>((resolve) => {
            releasePage = resolve;
          });
        },
      }),
      setup: async () => undefined,
    });

    const spec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
    };
    const racing = store.doc.page.read(spec);
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });
    releasePage!({
      text: '[{"_id":"a","_creationTime":1,"status":"open","title":"stale"}]',
      cursor: null,
    });
    expect((await racing).docs[0]?.title).toBe("stale");

    const settled = store.doc.page.read(spec);
    releasePage!({
      text: '[{"_id":"a","_creationTime":1,"status":"open","title":"fresh"}]',
      cursor: null,
    });
    expect(pageReads).toBe(2);
    expect((await settled).docs[0]?.title).toBe("fresh");

    await store.close();
  });

  test("serves a cached page across a commit that inserts past its end", async () => {
    const store = await openRankedCache("native_read_cache_retain_after.db");

    const page = await store.doc.page.read(rankSpec);
    expect(page.docs.map((doc) => doc.rank)).toEqual([1, 2]);
    expect(page.cursor).not.toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const served = await store.doc.page.read(rankSpec);

    expect(served).toBe(page);

    await store.close();
  });

  test("invalidates a page an inserted row lands inside", async () => {
    const store = await openRankedCache("native_read_cache_retain_inside.db");
    const page = await store.doc.page.read(rankSpec);

    await store.commit({
      deletes: [],
      docWrites: [ranked("r0", 0, 9)],
      freshIds: [{ table: "ranked", id: "r0" }],
    });
    const reread = await store.doc.page.read(rankSpec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc.rank)).toEqual([0, 1]);

    await store.close();
  });

  test("invalidates a page whose scan ended exactly at its own boundary", async () => {
    const store = await open(tmp("native_read_cache_retain_exhausted.db"));
    await store.setup(cacheSchema);
    await store.commit({ deletes: [], docWrites: [ranked("r1", 1), ranked("r2", 2)] });

    const page = await store.doc.page.read(rankSpec);
    expect(page.docs.map((doc) => doc.rank)).toEqual([1, 2]);
    expect(page.cursor).toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const reread = await store.doc.page.read(rankSpec);

    // The rows are unchanged; the cursor is not, and serving the cached `null` would tell the
    // query layer the scan is over and drop the row that follows it.
    expect(reread.docs.map((doc) => doc.rank)).toEqual([1, 2]);
    expect(reread.cursor).not.toBeNull();

    await store.close();
  });

  test("serves a short page whose bounds exclude the inserted row", async () => {
    const store = await open(tmp("native_read_cache_retain_bounds.db"));
    await store.setup(cacheSchema);
    await store.commit({ deletes: [], docWrites: [issue("a", "A", "open")] });

    const spec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
      pageSize: 4,
    };
    const page = await store.doc.page.read(spec);
    expect(page.docs).toHaveLength(1);
    expect(page.cursor).toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [issue("b", "B", "closed")],
      freshIds: [{ table: "issues", id: "b" }],
    });
    const served = await store.doc.page.read(spec);

    expect(served).toBe(page);

    await store.close();
  });

  test("invalidates a short page an in-bounds insert would extend", async () => {
    const store = await open(tmp("native_read_cache_retain_short.db"));
    await store.setup(cacheSchema);
    await store.commit({ deletes: [], docWrites: [issue("a", "A", "open")] });

    const spec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
      pageSize: 4,
    };
    const page = await store.doc.page.read(spec);

    await store.commit({
      deletes: [],
      docWrites: [issue("b", "B", "open")],
      freshIds: [{ table: "issues", id: "b" }],
    });
    const reread = await store.doc.page.read(spec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc._id)).toEqual(["a", "b"]);

    await store.close();
  });

  test("serves a descending page across an insert that sorts below it", async () => {
    const store = await openRankedCache("native_read_cache_retain_desc.db");

    const spec = { ...rankSpec, order: "desc" as const };
    const page = await store.doc.page.read(spec);
    expect(page.docs.map((doc) => doc.rank)).toEqual([4, 3]);

    await store.commit({
      deletes: [],
      docWrites: [ranked("r0", 0, 9)],
      freshIds: [{ table: "ranked", id: "r0" }],
    });
    const served = await store.doc.page.read(spec);

    expect(served).toBe(page);

    await store.close();
  });

  test("invalidates a descending page an insert sorts to the head of", async () => {
    const store = await openRankedCache("native_read_cache_retain_desc_head.db");

    const spec = { ...rankSpec, order: "desc" as const };
    const page = await store.doc.page.read(spec);

    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const reread = await store.doc.page.read(spec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc.rank)).toEqual([9, 4]);

    await store.close();
  });

  test("invalidates a page when an order key moves across its boundary either way", async () => {
    const store = await openRankedCache("native_read_cache_retain_moved.db");

    const outward = await store.doc.page.read(rankSpec);
    expect(outward.docs.map((doc) => doc._id)).toEqual(["r1", "r2"]);
    await store.commit({ deletes: [], docWrites: [{ ...ranked("r2", 9, 2) }] });
    const afterOutward = await store.doc.page.read(rankSpec);
    expect(afterOutward).not.toBe(outward);
    expect(afterOutward.docs.map((doc) => doc._id)).toEqual(["r1", "r3"]);

    await store.commit({ deletes: [], docWrites: [{ ...ranked("r4", 0, 4) }] });
    const afterInward = await store.doc.page.read(rankSpec);
    expect(afterInward).not.toBe(afterOutward);
    expect(afterInward.docs.map((doc) => doc._id)).toEqual(["r4", "r1"]);

    await store.close();
  });

  test("invalidates a page for a commit that deletes beside its insert", async () => {
    const store = await openRankedCache("native_read_cache_retain_delete.db");
    const page = await store.doc.page.read(rankSpec);

    await store.commit({
      deletes: [{ table: "ranked", id: "r1" }],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const reread = await store.doc.page.read(rankSpec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc._id)).toEqual(["r2", "r3"]);

    await store.close();
  });

  test("orders an inserted string key by the store's collation, not by JS string order", async () => {
    const store = await open(tmp("native_read_cache_retain_collation.db"));
    await store.setup(cacheSchema);
    // "\u{10000}" is a surrogate pair, so JS orders it below "\uFFFF" while the store — which
    // compares UTF-8 bytes — orders it above. The inserted row lands inside the page under the
    // store's order and after it under the JS one.
    await store.commit({
      deletes: [],
      docWrites: [issue("a", "A", "\u{10000}"), issue("b", "B", "\u{10001}")],
    });

    const spec = { table: "issues", index: "by_status", order: "asc" as const, pageSize: 1 };
    const page = await store.doc.page.read(spec);
    expect(page.docs.map((doc) => doc.status)).toEqual(["\u{10000}"]);
    expect(page.cursor).not.toBeNull();

    await store.commit({
      deletes: [],
      docWrites: [issue("c", "C", "\uFFFF")],
      freshIds: [{ table: "issues", id: "c" }],
    });
    const reread = await store.doc.page.read(spec);

    expect(reread).not.toBe(page);
    expect(reread.docs.map((doc) => doc.status)).toEqual(["\uFFFF"]);

    await store.close();
  });

  test("refuses to cache a page whose read raced a commit that retained another page", async () => {
    let releasePage: ((page: { text: string; cursor: string | null }) => void) | undefined;
    let pageReads = 0;
    const firstPage = {
      text: '[{"_id":"r1","_creationTime":1,"rank":1,"label":"r1"}]',
      cursor: "c",
    };
    const stalePage = {
      text: '[{"_id":"r2","_creationTime":2,"rank":2,"label":"stale"}]',
      cursor: "c",
    };
    const freshPage = {
      text: '[{"_id":"r2","_creationTime":2,"rank":2,"label":"fresh"}]',
      cursor: "c",
    };
    const release = (page: { text: string; cursor: string | null }): void => {
      if (!releasePage) throw new Error("no page read is in flight");
      releasePage(page);
    };
    const store = adapter({
      clear: async () => undefined,
      clock: () => ({ read: () => 1 }),
      close: async () => undefined,
      commit: async () => ({ changedTables: ["ranked"], changes: [], commitSeq: 1 }),
      doc: () => ({
        pageRead: async () => {
          const index = pageReads++;
          if (index === 0) return firstPage;
          return await new Promise<{ text: string; cursor: string | null }>((resolve) => {
            releasePage = resolve;
          });
        },
      }),
      setup: async () => undefined,
    });
    await store.setup(cacheSchema);

    const retained = { ...rankSpec, pageSize: 1 };
    const racing = { ...rankSpec, pageSize: 1, bounds: [{ kind: "eq" as const, value: 2 }] };
    const first = await store.doc.page.read(retained);

    const inflight = store.doc.page.read(racing);
    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    release(stalePage);
    expect((await inflight).docs[0]?.label).toBe("stale");

    // The retained page survived the commit; the answer that raced it did not become an entry.
    expect(await store.doc.page.read(retained)).toBe(first);
    const settled = store.doc.page.read(racing);
    release(freshPage);
    expect((await settled).docs[0]?.label).toBe("fresh");
    expect(pageReads).toBe(3);

    await store.close();
  });

  test("serves a cached page a churning table can no longer evict", async () => {
    const store = await open(tmp("native_read_cache_eviction.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });
    const body = "x".repeat(200_000);
    await store.commit({
      deletes: [],
      docWrites: Array.from({ length: 40 }, (_, index) => ({
        table: "notes",
        id: `bulk-${index}`,
        data: { body, kind: "bulk" },
        cols: { kind: "bulk" },
        creationTime: index + 1,
      })),
    });

    const issueSpec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
    };
    const page = await store.doc.page.read(issueSpec);

    for (let round = 0; round < 6; round += 1) {
      await store.doc.page.read({
        table: "notes",
        index: "by_kind",
        bounds: [{ kind: "eq", value: "bulk" }],
        order: "asc",
        pageSize: 40,
      });
      await store.commit({
        deletes: [],
        docWrites: [
          {
            table: "notes",
            id: "churn",
            data: { kind: "memo" },
            cols: { kind: "memo" },
            creationTime: 1,
          },
        ],
      });
    }

    const served = await store.doc.page.read(issueSpec);
    expect(served).toBe(page);

    await store.close();
  });

  test("does not share byte-containing docs with cache readers", async () => {
    const store = await open(tmp("native_read_cache_bytes.db"));
    await store.setup(schema);
    await store.commit({
      docWrites: [
        {
          table: "issues",
          id: "bytes",
          data: { bytes: new Uint8Array([1, 2, 3]).buffer, status: "open" },
          cols: { status: "open" },
          creationTime: getTimerTime(),
        },
      ],
      deletes: [],
    });

    const first = await store.doc.read("issues", "bytes");
    const second = await store.doc.read("issues", "bytes");
    expect(second).not.toBe(first);
    new Uint8Array(bytes(at(first, "bytes")))[0] = 9;
    const third = await store.doc.read("issues", "bytes");
    expect(new Uint8Array(bytes(at(third, "bytes")))).toEqual(new Uint8Array([1, 2, 3]));

    await store.close();
  });

  test("resolves timestamped cache rows before updating primed doc and page caches", async () => {
    const store = await open(tmp("native_read_cache_commit_timestamp.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("a", "before", "open")], deletes: [] });
    await store.doc.read("issues", "a");
    await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "open" }],
      order: "asc",
    });

    const committed = await store.commit(
      {
        docWrites: [
          {
            table: "issues",
            id: "a",
            data: { status: commitTsPlaceholder, title: "after" },
            cols: [["status", PENDING_COMMIT_TS]],
            creationTime: 1,
            pendingCommitTs: true,
          },
        ],
        deletes: [],
        pendingCommitTs: true,
      },
      { changes: "include", source: "remote", commitTs: true },
    );
    expect(committed.commitTs).toBeTypeOf("bigint");
    expect(await store.doc.read("issues", "a")).toMatchObject({
      status: committed.commitTs,
      title: "after",
    });
    const page = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: committed.commitTs }],
      order: "asc",
    });
    expect(page.docs).toMatchObject([{ status: committed.commitTs, title: "after" }]);
    await store.close();
  });

  test("serves a page's device fields across a data-only rewrite of one of its rows", async () => {
    const store = await open(tmp("native_read_cache_device_fields.db"));
    await store.setup({
      hash: "5".repeat(64),
      tables: [
        {
          name: "issues",
          placement: "replicated",
          columns: [{ name: "status" }],
          indexes: [{ name: "by_status", fields: ["status"] }],
          localFields: [{ field: "expanded" }],
        },
      ],
    });
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });
    await store.commit(
      {
        docWrites: [],
        deletes: [],
        localFieldWrites: [{ table: "issues", id: "a", field: "expanded", value: true }],
      },
      { changes: "omit", source: "device" },
    );
    const spec = { table: "issues", index: "by_status", order: "asc" as const };
    expect((await store.doc.page.read(spec)).deviceFields).toEqual({ a: { expanded: true } });

    await store.commit({
      docWrites: [issue("a", "A2", "open")],
      deletes: [],
      dataOnlyIds: [{ table: "issues", id: "a" }],
    });
    const page = await store.doc.page.read(spec);

    expect(page.docs.map((doc) => doc.title)).toEqual(["A2"]);
    expect(page.deviceFields).toEqual({ a: { expanded: true } });
    await store.close();
  });

  test("clear empties the retained-result surface with the rest of the scope", async () => {
    const store = await open(tmp("native_clear_results.db"));
    await store.setup(schema);
    await store.result.write(resultEntry("retained-across-clear"));
    expect(await store.result.read("retained-across-clear")).toBeDefined();

    await store.clear();

    expect(await store.result.read("retained-across-clear")).toBeUndefined();
    await store.close();
  });

  test("a closed store refuses a read it had already cached", async () => {
    const store = await open(tmp("native_closed_cached_read.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("cached", "A", "open")], deletes: [] });
    expect(await store.doc.read("issues", "cached")).toBeDefined();

    await store.close();

    // The control: a row the cache never held reaches the binding and hits its closed guard, so a
    // rejection here is what the cached read must also produce.
    await expect(store.doc.read("issues", "uncached")).rejects.toThrow();
    await expect(store.doc.read("issues", "cached")).rejects.toThrow();
  });
});

interface InertCase extends Scenario {
  readonly name: string;
  readonly deliveries: readonly (readonly string[])[];
  readonly expected: {
    readonly projection: unknown;
    readonly inert: readonly { readonly containerId: string; readonly reason: string }[];
    readonly sameAsWithout?: readonly string[];
    readonly table?: unknown;
    readonly operations?: readonly { readonly operationId: string; readonly reason: string }[];
  };
}

function resultEntry(key: string): ResultEntry {
  return {
    key,
    function: "issues:list",
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: new TextEncoder().encode("[]"),
    paths: new TextEncoder().encode(JSON.stringify({ rows: [], members: [] })),
    skeletonHash: "test",
    clock: 1,
  };
}

type FieldKind = "count" | "doc" | "set" | "text";

/** A device field on one fresh row, and the path that merges an update into it as a push does. */
const deviceField = async <K extends "map" | "text" = "map">(name: string, kind: FieldKind) => {
  const store = await open(tmp(`native_protocol_${name}.db`));
  await store.setup(protocolSchema);
  const rowId = "roots|000000000000400080000000000000a1";
  await store.commit({
    deletes: [],
    docWrites: [{ table: "roots", id: rowId, data: {}, cols: {}, creationTime: 1 }],
    freshIds: [{ table: "roots", id: rowId }],
    idMappings: [
      {
        table: "roots",
        localId: rowId,
        convexId: `roots:${name}`,
        mapping: "mapped",
        createdTime: 1,
        updatedTime: 1,
      },
    ],
  });
  const merge = async (update: ArrayBuffer) => {
    const staged = new Staged();
    const writer = new Writer(store, tables(protocolSchema), new Ids(), staged);
    await writer.field.merge("roots", branded("roots", rowId), kind, { update });
    await store.commit(staged.batch());
  };
  const handle = await Field.open<unknown, K>(
    native(store),
    { table: "roots", rowId, field: kind, kind },
    merge,
  );
  await handle.inert.list({ paginationOpts: { numItems: 1, cursor: null } });
  return { store, handle, merge, rowId };
};

/**
 * Every production frame into the hosted component and the device, with the refusal code each side
 * gave each frame it refused. Frames of `epoch` move to the device row's generation; a frame of
 * another epoch keeps its own, so it stays foreign on both sides.
 */
const deliverEverywhere = async (
  kind: FieldKind,
  groups: readonly string[],
  name: string,
  epoch?: bigint,
) => {
  const device = await deviceField(name, kind);
  const hosted = new FieldEngine(0n);
  const refused: { device: string[]; hosted: string[] } = { device: [], hosted: [] };
  const code = (error: unknown) => /(\w+)$/.exec(String(error))?.[1] ?? String(error);
  for (const hex of groups) {
    const raw = Uint8Array.from(Buffer.from(hex, "hex"));
    const update =
      epoch === undefined || Frame.decode(raw).epoch === epoch
        ? Update.decode(raw).rekey(0n).buffer
        : raw.buffer;
    await device.merge(update.slice(0)).catch((error) => refused.device.push(code(error)));
    try {
      hosted.import(update.slice(0), kind);
    } catch (error) {
      refused.hosted.push(code(error));
    }
  }
  return { ...device, hosted, refused };
};

type CaseFrames = {
  readonly field: FieldKind;
  readonly groups: readonly string[];
  readonly expected: Record<string, unknown>;
  /** Each symbolic container's production key; the field's root is `""`. */
  readonly containers: Record<string, string>;
};

/**
 * The path from a field's projected value to one of its containers: the root is the value itself,
 * and a fixture root that had to live inside a document is published at the document's `root` key.
 */
const containerValue = (projected: unknown, production: string): unknown =>
  production === "" ? projected : (projected as Record<string, unknown>).root;

/**
 * One harness over every engine path. Each semantic case is rendered by the TypeScript `State` from
 * its symbolic groups under every declared delivery and prefix, and by the hosted component and
 * the device from the same groups' production frames; every path must reach the case's expected
 * state. The Rust engine is held to the same cases, and to every delivery order and prefix, by
 * `engine_differential`.
 */

describe("protocol equivalence", () => {
  const frames = readMergeFixture<Record<string, CaseFrames>>("cases-frames.json");
  test.each(mergeFixtures("cases"))("%s", async (path) => {
    const scenario = readMergeFixture<
      Scenario & {
        deliveries: string[][];
        prefixes?: { delivery: string[]; expected: unknown }[];
        expected: unknown;
      }
    >(path);
    for (const delivery of scenario.deliveries) {
      expect(new State(scenario).materialize(delivery).table, delivery.join(",")).toEqual(
        scenario.expected,
      );
    }
    for (const prefix of scenario.prefixes ?? []) {
      expect(
        new State(scenario).materialize(prefix.delivery).table,
        `prefix ${prefix.delivery.join(",")}`,
      ).toEqual(prefix.expected);
    }
    const production = at(frames, path.slice("cases/".length)) as
      | CaseFrames
      | { readonly inadmissible: string };
    // A symbolic-only regression pin: no replica can receive its groups.
    if ("inadmissible" in production) return;
    const name = path.replace(/[^a-z0-9]+/gi, "_");
    const { store, handle, hosted, rowId, refused } = await deliverEverywhere(
      production.field,
      production.groups,
      name,
      BigInt(scenario.epoch),
    );
    expect(refused.device, "the device refuses what the component refuses").toEqual(refused.hosted);
    const row = (await store.doc.read("roots", rowId)) as Record<string, unknown> | undefined;
    expect(row?.[production.field], "device").toEqual(hosted.materialize(production.field));
    const table = hosted.materialized(production.field).table as Record<string, unknown>;
    for (const [container, state] of Object.entries(production.expected)) {
      expect(table[container], `hosted ${container}`).toEqual(state);
    }
    await handle.close();
    await store.close();
  });
});

describe("projection and observation", () => {
  const frames = readMergeFixture<Record<string, CaseFrames>>("cases-frames.json");
  const projections = mergeFixtures("projection").flatMap(
    (path) => readMergeFixture<{ cases: ProjectionCase[] }>(path).cases,
  );

  test.each(projections.map((projection) => [projection.name, projection] as const))(
    "projection: %s",
    async (_, projection) => {
      if (projection.type === "generatedTree") {
        const scenario = treeScenario(projection.depth, projection.operationsPerGroup);
        const materialized = new State(scenario).materialize(scenario.deliveries[0]!);
        const { renderedDepth, ...leaf } = projection.expected;
        expect(treeSummary(materialized.project("generated"))).toEqual({
          depth: renderedDepth,
          ...leaf,
        });
        return;
      }
      const scenario = readMergeFixture<Scenario & { readonly deliveries: readonly string[][] }>(
        projection.scenario,
      );
      expect(scenario.containers.map(({ id }) => id)).toEqual([projection.containerId]);
      const encoded = (value: unknown) =>
        projection.encoding === "convexJson" ? applicationJson(value) : value;
      const owned = (value: unknown, where: string) => {
        for (const key of projection.ownKeys ?? []) {
          expect(Object.getPrototypeOf(value), where).toBe(Object.prototype);
          expect(Object.hasOwn(value as object, key), `${where} ${key}`).toBe(true);
        }
      };
      for (const delivery of scenario.deliveries) {
        const projected = new State(scenario).materialize(delivery).project(projection.containerId);
        owned(projected, "symbolic");
        expect(encoded(projected), `symbolic ${delivery.join(",")}`).toEqual(projection.expected);
      }
      const production = at(frames, projection.scenario.slice("cases/".length)) as CaseFrames;
      const container = at(production.containers, projection.containerId) as string;
      const { store, handle, hosted, rowId } = await deliverEverywhere(
        production.field,
        production.groups,
        `projection_${projection.containerId}`,
        BigInt(scenario.epoch),
      );
      const component = containerValue(hosted.materialize(production.field), container);
      const row = (await store.doc.read("roots", rowId)) as Record<string, unknown>;
      const device = containerValue(row[production.field], container);
      owned(component, "hosted");
      owned(device, "device");
      // Tree identities travel as production identities: the actor's name as sixteen bytes and
      // its counters numbered from zero. Spelled back, the value is the symbolic one.
      const symbolic = (actor: string, counter: string, ordinal: string): string => {
        const name = Buffer.from(actor, "hex").toString("latin1").replace(/\0+$/, "");
        const counters = [
          ...new Set(
            scenario.groups
              .filter((group) => group.actorId === name)
              .map((group) => BigInt(group.counter)),
          ),
        ].sort((left, right) => (left < right ? -1 : 1));
        return `${name}:${counters[Number(counter)]}:${ordinal}`;
      };
      const identities = (value: unknown): unknown =>
        JSON.parse(
          JSON.stringify(value).replaceAll(
            /"([0-9a-f]{32}):(\d+):(\d+)"/g,
            (_, actor: string, counter: string, ordinal: string) =>
              `"${symbolic(actor, counter, ordinal)}"`,
          ),
        );
      expect(identities(encoded(component)), "hosted").toEqual(projection.expected);
      expect(RuntimeValue.convexJson(device), "device").toEqual(RuntimeValue.convexJson(component));
      await handle.close();
      await store.close();
    },
  );

  // The observation vectors' frame is the one production encoding of a semantic group (held to it
  // by `tests/unit/merge/observation.ts`); the component and the device must render it alike.
  test.each(
    readMergeFixture<{ cases: { name: string; kind: "doc"; expectedGroupHex: string }[] }>(
      "observation/cases.json",
    ).cases.map((vector) => [vector.name, vector] as const),
  )("observation: %s", async (_, vector) => {
    const { store, handle, hosted, rowId, refused } = await deliverEverywhere(
      vector.kind,
      [vector.expectedGroupHex],
      "observation",
    );
    // The vector's group is counter 1 with no counter 0 before it, so admission refuses it
    // (`actorChain`); the Rust engine renders it unadmitted in `crates/merge/tests/observation.rs`.
    expect(refused.device).toEqual(refused.hosted);
    const row = (await store.doc.read("roots", rowId)) as Record<string, unknown>;
    // Nothing was admitted, so the device row still holds no field state: this raw row was
    // written without the empty value an insert through the runtime fills in.
    expect(row[vector.kind] ?? emptyMergeValue(vector.kind), "device").toEqual(
      hosted.materialize(vector.kind),
    );
    await handle.close();
    await store.close();
  });
});

/**
 * The device's ingest paths for the semantic corpus: the structural merge an application forwards
 * (`field.merge`), and pull, checkpoint and hydrate admission, which the native artifact reaches
 * through its testkit hook (`CONVEX_EMBEDDED_NATIVE_FEATURES=testkit`).
 */
const devicePaths: readonly Path[] = [
  {
    name: "device merge",
    async run(production) {
      const { accepted, attempt } = carried(production);
      const { store, handle, merge, rowId } = await deviceField(
        `verdict_${Math.random().toString(36).slice(2)}`,
        production.field,
      );
      const read = async () =>
        ((await store.doc.read("roots", rowId)) as Record<string, unknown>)[production.field] ??
        emptyMergeValue(production.field);
      try {
        for (const frame of accepted) await merge(frame.slice().buffer);
      } catch (error) {
        return `accepted prefix refused: ${String(error)}`;
      }
      const before = await read();
      let refusal: string | undefined;
      const admission = await merge(joined(attempt)).then(
        () => "admitted" as const,
        (error: unknown) => {
          refusal = refusalCode(error) ?? /refused (\w+)$/.exec(String(error))?.[1];
          return "refused" as const;
        },
      );
      const after = await read();
      await handle.close();
      await store.close();
      return { admission, before, after, code: refusal } satisfies Outcome;
    },
  },
  ...(["pull", "checkpoint", "hydrate"] as const).map((name): Path => ({
    name: `device ${name}`,
    async run(production) {
      const hook = (
        nativeModule() as unknown as {
          testkitSemanticAttempt?: (
            kind: string,
            path: string,
            accepted: string[],
            attempt: string[],
          ) => string;
        }
      ).testkitSemanticAttempt;
      if (hook === undefined) {
        return "the native artifact has no testkit hooks: build it with CONVEX_EMBEDDED_NATIVE_FEATURES=testkit";
      }
      const outcome = JSON.parse(
        hook(production.field, name, [...production.accepted], [...production.attempt]),
      ) as { error?: string; admission: "admitted" | "refused"; code: string | null } & Outcome;
      if (outcome.error !== undefined) return outcome.error;
      return { ...outcome, code: outcome.code ?? undefined };
    },
  })),
];

/**
 * Every semantic-invalid case through every ingest path — the hosted component's structural
 * commit, fold import, checkpoint import and restore, and the device's merge, pull, checkpoint and
 * hydrate — held to one judge, and every path that refuses names the same refusal.
 */
describe("semantic verdicts", () => {
  test.each(semanticCases.map((entry) => [entry.key, entry] as const))(
    "%s",
    async (_, { verdict, production }) => {
      const refusals = new Map<string, string | undefined>();
      const misses: string[] = [];
      for (const path of [...hostedPaths, ...devicePaths]) {
        const outcome = await path.run(production);
        const reason = miss(verdict, outcome);
        if (reason !== undefined) misses.push(`${path.name}: ${reason}`);
        if (typeof outcome !== "string" && outcome.admission === "refused") {
          refusals.set(path.name, outcome.code);
        }
      }
      expect(misses).toEqual([]);
      const paths = [...hostedPaths, ...devicePaths].map(({ name }) => name);
      expect(Object.fromEntries(refusals), "every path names the case's refusal").toEqual(
        "refused" in verdict
          ? Object.fromEntries(paths.map((name) => [name, verdict.refused]))
          : {},
      );
    },
  );
});

describe("object keys are data", () => {
  // `cell/projection-values` assigns an object whose keys are `__proto__`, `constructor` and
  // `prototype`, and one nesting an object under `__proto__`. Every path must hold them as own
  // data, and no prototype anywhere may change.
  test("prototype-named keys round-trip as own data on the device and the component", async () => {
    const production = at(
      readMergeFixture<Record<string, CaseFrames>>("cases-frames.json"),
      "cell/projection-values.json",
    ) as CaseFrames;
    const { store, handle, hosted, rowId } = await deliverEverywhere(
      production.field,
      production.groups,
      "own_keys",
      1n,
    );
    const row = (await store.doc.read("roots", rowId)) as Record<string, unknown>;
    for (const value of [row[production.field], hosted.materialize(production.field)]) {
      const root = (value as { root: Record<string, unknown> }).root;
      expect(Object.getPrototypeOf(root)).toBe(Object.prototype);
      for (const key of ["__proto__", "constructor", "prototype"]) {
        expect(Object.hasOwn(root, key), key).toBe(true);
      }
      expect(Object.getOwnPropertyDescriptor(root, "__proto__")?.value).toBe("data");
      const nested = root.nested as Record<string, unknown>;
      expect(Object.getPrototypeOf(nested)).toBe(Object.prototype);
      expect(Object.getOwnPropertyDescriptor(nested, "__proto__")?.value).toEqual({
        polluted: true,
      });
    }
    expect(({} as { polluted?: unknown }).polluted).toBeUndefined();
    expect(Object.prototype).not.toHaveProperty("polluted");
    await handle.close();
    await store.close();
  });

  test("a stored document keeps prototype-named keys through write, reopen and read", async () => {
    const path = tmp("native_own_keys_doc.db");
    const writer = await open(path);
    await writer.setup(cacheSchema);
    const data = JSON.parse(
      '{"title":"t","status":"s","__proto__":{"polluted":true},"constructor":"c","prototype":"p"}',
    ) as Record<string, unknown>;
    await writer.commit({
      docWrites: [{ table: "issues", id: "own", data, cols: {}, creationTime: 1 }],
      deletes: [],
    });
    await writer.close();
    // A fresh store has no write cache: the read decodes the bytes storage kept.
    const store = await open(path);
    await store.setup(cacheSchema);
    const read = (await store.doc.read("issues", "own")) as Record<string, unknown>;
    expect(Object.getPrototypeOf(read)).toBe(Object.prototype);
    expect(Object.getOwnPropertyDescriptor(read, "__proto__")?.value).toEqual({ polluted: true });
    expect(read.constructor).toBe("c");
    expect(read.prototype).toBe("p");
    expect(({} as { polluted?: unknown }).polluted).toBeUndefined();
    await store.close();
  });
});

describe("inert operations", () => {
  const frames =
    readMergeFixture<Record<string, { field: "doc" | "text"; groups: string[] }>>(
      "inert-frames.json",
    );
  const text = (token: { bytes: ArrayBuffer }): string =>
    operationText(new Uint8Array(token.bytes).slice(41));

  /** The fixture's own symbolic groups through the TypeScript `State`, under every delivery. */
  const symbolic = (name: string) => {
    const scenario = readMergeFixture<InertCase>(`inert/${name}`);
    const [root] = scenario.containers;
    if (root === undefined) throw new Error(`${name} names no root`);
    for (const delivery of scenario.deliveries) {
      const materialized = new State(scenario).materialize(delivery);
      expect(materialized.project(root.id), delivery.join(",")).toEqual(
        scenario.expected.projection,
      );
      expect(materialized.inert(root.id), delivery.join(",")).toEqual(scenario.expected.inert);
      expect(new State(scenario).discarded(delivery), delivery.join(",")).toEqual(
        scenario.expected.operations ?? [],
      );
      if (scenario.expected.table !== undefined) {
        expect(materialized.table, delivery.join(",")).toEqual(scenario.expected.table);
      }
      const dropped = new Set(scenario.expected.sameAsWithout ?? []);
      if (dropped.size === 0) continue;
      const kept = delivery.filter((id) => !dropped.has(id));
      expect(materialized.table).toEqual(new State(scenario).materialize(kept).table);
    }
  };

  const listed = async (handle: Pick<Field<unknown, "map">, "inert">) => {
    const all: { operationId: { bytes: ArrayBuffer; key: string }; reason: string }[] = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await handle.inert.list({ paginationOpts: { numItems: 2, cursor } });
      all.push(...page.page);
      if (page.isDone) return all;
      cursor = page.continueCursor;
    }
  };

  const agree = async (name: string) => {
    symbolic(name);
    const { field: kind, groups } = at(frames, name) as { field: "doc" | "text"; groups: string[] };
    const { store, handle, hosted } = await deliverEverywhere(
      kind,
      groups,
      `inert_${name.replace(".json", "")}`,
    );
    const device = await listed(handle);
    expect(device.map((entry) => [text(entry.operationId), entry.reason])).toEqual(
      hosted.inert(kind).map((entry) => [entry.operationId, entry.reason]),
    );
    if (name === "dormant-target.json") {
      expect(device.map((entry) => entry.reason)).toContain("targetNotLive");
    }
    const oracle = readMergeFixture<{ expected: { operations?: readonly { reason: string }[] } }>(
      `inert/${name}`,
    ).expected.operations;
    if (oracle !== undefined) {
      expect(device.map((entry) => entry.reason)).toEqual(oracle.map((entry) => entry.reason));
    }
    expect(await listed(handle)).toEqual(device);
    await handle.close();
    await store.close();
  };

  test.each(Object.keys(frames).filter((name) => name !== "owner-depth.json"))(
    "%s: the device lists exactly what the component renders inert",
    agree,
  );

  test("owner-depth.json: the device and the component admit the same nesting", () =>
    agree("owner-depth.json"));

  test.each([
    [14, "admitted"],
    [15, "admitted"],
    [16, "limitExceeded"],
    [63, "limitExceeded"],
  ] as const)(
    "a group nesting %i maps below the root is %s on the device and the component alike",
    async (levels, expected) => {
      const { store, handle, merge } = await deviceField(`ladder${levels}`, "doc");
      const bytes = ladder(levels).bytes;
      const device = await merge(bytes.slice().buffer).then(
        () => "admitted",
        (error: unknown) => /refused (\w+)/.exec(String(error))?.[1] ?? String(error),
      );
      const judged = new FieldEngine(0n).admit("doc", [first(Update.decode(bytes).frames)]);
      const hosted = "refused" in judged ? judged.refused : "admitted";
      expect([device, hosted]).toEqual([expected, expected]);
      await handle.close();
      await store.close();
    },
  );

  test("a field with no inert operation lists none; pages are bounded; tokens name their field", async () => {
    const empty = await deviceField("empty", "doc");
    expect(
      await empty.handle.inert.list({ paginationOpts: { numItems: 64, cursor: null } }),
    ).toEqual({ page: [], isDone: true, continueCursor: "" });
    const depth = await deviceField("depth", "doc");
    for (const hex of at(frames, "dormant-target.json", "groups") as string[]) {
      await depth.merge(Update.decode(Uint8Array.from(Buffer.from(hex, "hex"))).rekey(0n).buffer);
    }
    for (const numItems of [0, 65]) {
      await expect(
        empty.handle.inert.list({ paginationOpts: { numItems, cursor: null } }),
      ).rejects.toThrow();
    }
    const [entry] = await listed(depth.handle);
    if (entry === undefined) throw new Error("dormant-target lists an inert edit");
    await expect(
      empty.handle.author((group) => {
        group.require(
          forged({ kind: "map", target: null, key: "k", operationId: entry.operationId }),
          "operation",
        );
        group.map.assign({ target: group.root, key: "k", value: 1 });
        return null;
      }),
    ).rejects.toThrow(/scopeMismatch/);
    for (const each of [empty, depth]) {
      await each.handle.close();
      await each.store.close();
    }
  });

  test("an author reads that its edit became inert when a concurrent group retired the target", async () => {
    const { store, handle, merge } = await deviceField("author", "doc");
    const created = await handle.author((group) => {
      const inner = group.map();
      group.map.assign({ target: group.root, key: "m", value: inner });
      return null;
    });
    const entry = await handle.root.get({ key: "m" });
    const { result: edit } = await handle.author((group) =>
      group.map.assign({ target: ref(entry?.value, "map").id, key: "x", value: 1 }),
    );
    const raw = new Uint8Array(created.id.bytes).slice(44);
    const actor = raw.slice(0, 16);
    await merge(
      frame(
        OTHER,
        0n,
        [{ actor, counter: 0n, height: 1n }],
        [
          {
            type: "mapAssign",
            address: null,
            key: new TextEncoder().encode("m"),
            value: { kind: "string", value: "replaced" },
          },
        ],
      ).bytes.slice().buffer,
    );
    const inert = await listed(handle);
    expect(inert.map((each) => [each.operationId.key, each.reason])).toEqual([
      [edit.key, "targetNotLive"],
    ]);
    await handle.close();
    await store.close();
  });
});

describe("operation provenance", () => {
  const field = async (name: string, rowId: string) => {
    const store = await open(tmp(`native_operation_${name}.db`));
    await store.setup(rootSchema);
    await commitRoot(store, rowId, `roots:${name}`);
    const handle = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
        await store.commit(staged.batch());
      },
    );
    const title = (value: string) =>
      handle.author((group) => {
        group.map.assign({ target: group.root, key: "title", value });
        return null;
      });
    return { store, handle, title };
  };

  test("a slot's contributions page with provenance, independent dispositions and one basis", async () => {
    const { store, handle, title } = await field(
      "provenance",
      "roots|000000000000400080000000000000c1",
    );
    const earlier = await title("first");
    const later = await title("second");
    const listing = (cursor: string | null) =>
      handle.root.operation.list({ key: "title", paginationOpts: { numItems: 1, cursor } });
    const head = await listing(null);
    expect(head).toMatchObject({ isDone: false, total: 2n });
    expect(first(head.page)).toMatchObject({
      key: "title",
      value: "second",
      disposition: "current",
    });
    expect(first(head.page).groupId.key).toBe(later.id.key);
    const tail = await listing(head.continueCursor);
    expect(tail).toMatchObject({ isDone: true, total: 2n, basis: head.basis });
    expect(first(tail.page)).toMatchObject({ value: "first", disposition: "replaced" });
    expect(first(tail.page).groupId.key).toBe(earlier.id.key);
    for (const entry of [...head.page, ...tail.page]) {
      await expect(handle.operation.get({ id: entry.operationId })).resolves.toMatchObject({
        disposition: entry.disposition,
        value: entry.value,
      });
    }
    const conflict = await handle.root.operation.list({
      key: "title",
      maximal: true,
      paginationOpts: { numItems: 64, cursor: null },
    });
    expect(conflict).toMatchObject({ isDone: true, total: 1n });
    expect(conflict.basis).toBe(head.basis);
    await expect(
      handle.root.operation.list({
        key: "title",
        paginationOpts: { numItems: 65, cursor: null },
      }),
    ).rejects.toThrow();
    await expect(
      handle.root.operation.list({
        key: "title",
        maximal: true,
        paginationOpts: { numItems: 1, cursor: head.continueCursor },
      }),
    ).rejects.toThrow();
    await handle.close();
    await store.close();
  });

  test("a resolution holds only against the basis it read", async () => {
    const { store, handle, title } = await field(
      "resolve",
      "roots|000000000000400080000000000000c4",
    );
    await title("first");
    const second = await title("second");
    const basis = async () =>
      (
        await handle.root.operation.list({
          key: "title",
          maximal: true,
          paginationOpts: { numItems: 64, cursor: null },
        })
      ).basis;
    const read = await basis();
    await handle.author((group) => {
      group.map.assign({ target: group.root, key: "elsewhere", value: 1 });
      return null;
    });
    expect(await basis()).toBe(read);
    const resolved = await handle.author((group) => {
      group.map.assign({ target: group.root, key: "title", value: "resolved", basis: read });
      return null;
    });
    const conflict = await handle.root.operation.list({
      key: "title",
      maximal: true,
      paginationOpts: { numItems: 64, cursor: null },
    });
    expect(conflict.total).toBe(1n);
    expect(first(conflict.page).groupId.key).toBe(resolved.id.key);
    const replaced = await handle.root.operation.list({
      key: "title",
      paginationOpts: { numItems: 64, cursor: null },
    });
    const secondEntry = first(replaced.page.filter((entry) => entry.groupId.key === second.id.key));
    const links = await handle.operation.replacement.list({
      id: secondEntry.operationId,
      paginationOpts: { numItems: 64, cursor: null },
    });
    expect(links.page.map((entry) => entry.groupId.key)).toEqual([resolved.id.key]);

    await expect(
      handle.author((group) => {
        group.map.assign({ target: group.root, key: "title", value: "stale", basis: read });
        return null;
      }),
    ).rejects.toThrow(/basis/);
    await handle.close();
    await store.close();
  });

  test("a resolution re-creates a nested value and never republishes an existing container", async () => {
    const { store, handle } = await field("nested", "roots|000000000000400080000000000000c5");
    await handle.author((group) => {
      group.map.assign({ target: group.root, key: "page", value: group.map() });
      return null;
    });
    const existing = first(
      [await handle.root.get({ key: "page" })].flatMap((entry) => entry ?? []),
    );
    const read = (
      await handle.root.operation.list({
        key: "page",
        maximal: true,
        paginationOpts: { numItems: 64, cursor: null },
      })
    ).basis;
    await expect(
      handle.author((group) => {
        group.map.assign({
          target: group.root,
          key: "page",
          value: forged<PlanValue>(existing.value),
          basis: read,
        });
        return null;
      }),
    ).rejects.toThrow();
    await handle.author((group) => {
      const page = group.map();
      group.map.assign({ target: page, key: "title", value: "kept" });
      group.map.assign({ target: group.root, key: "page", value: page, basis: read });
      return null;
    });
    const conflict = await handle.root.operation.list({
      key: "page",
      maximal: true,
      paginationOpts: { numItems: 64, cursor: null },
    });
    expect(conflict.total).toBe(1n);
    await handle.close();
    await store.close();
  });

  test("an element's and a node's placements list with their dispositions and one basis", async () => {
    const { store, handle } = await field("placements", "roots|000000000000400080000000000000c6");
    const { result: seeded } = await handle.author((group) => {
      const list = group.sequence();
      group.map.assign({ target: group.root, key: "list", value: list });
      const a = group.sequence.insert({ target: list, at: { type: "start" }, value: "a" });
      const b = group.sequence.insert({
        target: list,
        at: { type: "after", anchor: a.positionId },
        value: "b",
      });
      const tree = group.tree();
      group.map.assign({ target: group.root, key: "tree", value: tree });
      const p = group.tree.insert({
        target: tree,
        parent: null,
        at: { type: "start" },
        value: "p",
      });
      const q = group.tree.insert({ target: tree, parent: null, at: { type: "end" }, value: "q" });
      return { a: a.id, b: b.id, p: p.id, q: q.id };
    });
    const list = ref((await handle.root.get({ key: "list" }))?.value, "sequence");
    const tree = ref((await handle.root.get({ key: "tree" }))?.value, "tree");
    const moved = await handle.author((group) => {
      group.sequence.move({ target: list.id, element: seeded.a, at: { type: "end" } });
      group.tree.move({ target: tree.id, node: seeded.q, parent: seeded.p, at: { type: "start" } });
      return null;
    });
    const sequence = await handle.container.get({ ref: list });
    const nodes = await handle.container.get({ ref: tree });
    if (sequence?.state !== "active" || nodes?.state !== "active")
      throw new Error("containers are not active");
    const paginationOpts = { numItems: 64, cursor: null };
    for (const listing of [
      await sequence.handle.operation.list({ id: seeded.a, paginationOpts }),
      await nodes.handle.operation.list({ id: seeded.q, paginationOpts }),
    ]) {
      expect(listing).toMatchObject({ isDone: true, total: 2n });
      expect(listing.page.map((entry) => entry.disposition)).toEqual(["current", "replaced"]);
      expect(first(listing.page)).toMatchObject({ key: null, value: null });
      expect(first(listing.page).groupId.key).toBe(moved.id.key);
      expect(last(listing.page).value).not.toBeNull();
      await expect(
        handle.operation.get({ id: first(listing.page).operationId }),
      ).resolves.toMatchObject({ disposition: "current" });
      const links = await handle.operation.replacement.list({
        id: last(listing.page).operationId,
        paginationOpts,
      });
      expect(links.page.map((entry) => entry.groupId.key)).toEqual([moved.id.key]);
    }
    const conflict = await sequence.handle.operation.list({
      id: seeded.a,
      maximal: true,
      paginationOpts,
    });
    expect(conflict.total).toBe(1n);
    expect(conflict.basis).toBe(
      (await sequence.handle.operation.list({ id: seeded.a, paginationOpts })).basis,
    );
    await expect(
      sequence.handle.operation.list({ id: seeded.b, paginationOpts }),
    ).resolves.toMatchObject({ total: 1n, page: [{ disposition: "current" }] });
    await handle.author((group) => {
      group.sequence.retract({ target: list.id, element: seeded.a });
      return null;
    });
    const retracted = await sequence.handle.operation.list({ id: seeded.a, paginationOpts });
    expect(retracted.page.map((entry) => entry.disposition)).toEqual(["retracted", "retracted"]);
    await handle.close();
    await store.close();
  });

  test("a scalar's marks list per scalar, and a mark resolution holds only against its basis", async () => {
    const store = await open(tmp("native_operation_marks.db"));
    await store.setup(rootSchema);
    const rowId = "roots|000000000000400080000000000000c7";
    await commitRoot(store, rowId, "roots:marks");
    const handle = await Field.open<unknown, "text">(
      native(store),
      { table: "roots", rowId, field: "text", kind: "text" },
      async (update) => {
        const staged = new Staged();
        const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
        await writer.field.merge("roots", branded("roots", rowId), "text", { update });
        await store.commit(staged.batch());
      },
    );
    const affinity = { start: "fixed", end: "fixed" } as const;
    const { result: write } = await handle.author(
      (group) => group.text.insert({ target: group.root, at: { type: "start" }, text: "abcd" }).id,
    );
    const page = await handle.root.list({ paginationOpts: { numItems: 64, cursor: null } });
    const operationId = first(first(page.page).scalars).operationId;
    const scalar = (scalarOffset: number) => ({ operationId, scalarOffset });
    const wide = await handle.author((group) =>
      group.text.mark.assign({
        target: group.root,
        scalars: [{ operationId: write, scalarOffset: 0, count: 4 }],
        key: "bold",
        value: true,
        affinity,
      }),
    );
    const narrow = await handle.author((group) =>
      group.text.mark.assign({
        target: group.root,
        scalars: [{ ...scalar(1), count: 2 }],
        key: "bold",
        value: false,
        affinity,
      }),
    );
    const paginationOpts = { numItems: 64, cursor: null };
    const marks = (scalarOffset: number, maximal = false) =>
      handle.root.operation.list({
        scalarId: scalar(scalarOffset),
        key: "bold",
        maximal,
        paginationOpts,
      });
    const middle = await marks(1);
    expect(middle).toMatchObject({ isDone: true, total: 2n });
    expect(middle.page).toMatchObject([
      { key: "bold", value: false, disposition: "current" },
      { key: "bold", value: true, disposition: "replaced" },
    ]);
    expect(middle.page.map((entry) => entry.operationId.key)).toEqual([
      narrow.result.key,
      wide.result.key,
    ]);
    await expect(marks(0)).resolves.toMatchObject({
      total: 1n,
      page: [{ disposition: "current" }],
    });
    await expect(
      handle.operation.get({ id: wide.result, scalarId: scalar(0) }),
    ).resolves.toMatchObject({ disposition: "current" });
    await expect(
      handle.operation.get({ id: wide.result, scalarId: scalar(1) }),
    ).resolves.toMatchObject({ disposition: "replaced" });
    await expect(handle.operation.get({ id: wide.result })).rejects.toThrow(/per scalar/);
    const links = await handle.operation.replacement.list({
      id: wide.result,
      scalarId: scalar(2),
      paginationOpts,
    });
    expect(links.page.map((entry) => entry.groupId.key)).toEqual([narrow.id.key]);
    await expect(
      handle.root.operation.list({ scalarId: scalar(1), key: "italic", paginationOpts }),
    ).resolves.toMatchObject({ total: 0n, page: [] });

    const read = (await marks(1, true)).basis;
    expect((await marks(2, true)).basis).toBe(read);
    await expect(
      handle.author((group) =>
        group.text.mark.assign({
          target: group.root,
          scalars: [{ ...scalar(0), count: 2 }],
          key: "bold",
          value: true,
          affinity,
          basis: read,
        }),
      ),
    ).rejects.toThrow(/basis/);
    const resolved = await handle.author((group) =>
      group.text.mark.assign({
        target: group.root,
        scalars: [{ ...scalar(1), count: 2 }],
        key: "bold",
        value: true,
        affinity,
        basis: read,
      }),
    );
    expect(first((await marks(2, true)).page).operationId.key).toBe(resolved.result.key);
    await expect(
      handle.author((group) =>
        group.text.mark.assign({
          target: group.root,
          scalars: [{ ...scalar(1), count: 1 }],
          key: "bold",
          value: false,
          affinity,
          basis: read,
        }),
      ),
    ).rejects.toThrow(/basis/);
    await handle.close();
    await store.close();
  });

  test("an operation token of another field rejects", async () => {
    const one = await field("provenance_one", "roots|000000000000400080000000000000c2");
    const two = await field("provenance_two", "roots|000000000000400080000000000000c3");
    await one.title("one");
    await two.title("two");
    const listed = await two.handle.root.operation.list({
      key: "title",
      paginationOpts: { numItems: 1, cursor: null },
    });
    await expect(
      one.handle.operation.get({ id: first(listed.page).operationId }),
    ).rejects.toThrow();
    for (const { handle, store } of [one, two]) {
      await handle.close();
      await store.close();
    }
  });
});
