import { readFileSync } from "node:fs";

import { temporaryPath as tmp } from "../testkit/runtime";

import { describe, expect, test, vi } from "vitest";

import { commitTsPlaceholder } from "../../src/runtime/pending";
import { createWriter, toSchema } from "../../src/runtime/database";
import { openNativeFieldBackend } from "../../src/runtime/field";
import { FieldEngine } from "../../src/component/merge/engine";
import { bindField, type ContainerRef } from "../../src/merge/binding";
import {
  PENDING_COMMIT_TS,
  type DocWrite,
  type ResultEntry,
  type StorageBackend,
  type StoredDoc,
  type StoreSchema,
} from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";
import { StoreAdapter, type StoreBinding } from "../../src/storage/binding";
import { nativeModule, openNativeStore } from "../testkit/native";

const materializedReadContract = JSON.parse(
  readFileSync(
    new URL("../../../../protocol/merge/binding/materialized-read.json", import.meta.url),
    "utf8",
  ),
) as {
  reads: Array<{
    name: string;
    expected: { key?: string; text?: string; value?: { type: string; value: boolean } };
  }>;
  groupVisibility: {
    target: string;
    cases: Array<{ name: string; expected: boolean }>;
    winner: string;
    unknown: null;
    crossScope: string;
  };
};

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
      crdtFields: [
        { field: "doc", kind: "doc", projection: { type: "object", value: {} } },
        { field: "text", kind: "text" },
        { field: "count", kind: "count" },
        { field: "set", kind: "set", member: { type: "string" } },
      ],
    },
  ],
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

async function open(path: string): Promise<StoreAdapter> {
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

async function openRankedCache(path: string): Promise<StoreAdapter> {
  const store = await open(tmp(path));
  await store.setup(cacheSchema);
  await store.commit({
    deletes: [],
    docWrites: [ranked("r1", 1), ranked("r2", 2), ranked("r3", 3), ranked("r4", 4)],
  });
  return store;
}

/** Drives the adapter over a partial binding: each test supplies only the methods it exercises. */
function wrapBinding(inner: unknown): StoreAdapter {
  return new StoreAdapter(inner as StoreBinding);
}

describe("native storage details", () => {
  test("rejects an impossible upload lease from a native adapter", async () => {
    const store = wrapBinding({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      setup: async () => undefined,
      uploadRead: async () => [
        {
          localStorageId: "_storage|local",
          sha256: "sha256:abc",
          size: 3,
          state: "claimed",
          owner: null,
          leaseUntil: 10,
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });

    await expect(store.upload.read()).rejects.toThrow("Invalid upload lease for state claimed");
  });

  test("rejects an impossible scheduled lease from a native adapter", async () => {
    const store = wrapBinding({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      scheduleRead: async () => [
        {
          jobId: "_scheduled_functions|local",
          kind: "mutation",
          name: "tasks:run",
          args: "{}",
          dueTime: 1,
          state: "running",
          leaseUntil: null,
          createdTime: 1,
          updatedTime: 1,
        },
      ],
      setup: async () => undefined,
    });

    await expect(store.schedule.read()).rejects.toThrow(
      "Invalid scheduled lease for state running",
    );
  });

  test("rejects an impossible mapped ID from a native adapter", async () => {
    const store = wrapBinding({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      idRead: async () => ({
        table: "issues",
        localId: "issues|local",
        convexId: null,
        state: "mapped",
        createdTime: 1,
        updatedTime: 1,
      }),
      setup: async () => undefined,
    });

    await expect(store.id.read("issues", "issues|local")).rejects.toThrow(
      "mapped ID mapping requires convexId",
    );
  });

  test("the native store adapter satisfies the backend contract", async () => {
    const store = await open(tmp("native_backend_contract.db"));
    const backend: StorageBackend = store;
    expect(backend).toBe(store);
    expect(store.nativeField).toBeDefined();
    await store.close();
  });

  test("native authors carry every root's sealed bytes through merge.apply into storage", async () => {
    const store = await open(tmp("native_root_merge_apply.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000001";
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "roots",
          id: rowId,
          data: { count: 0, doc: {}, set: [], text: "" },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: "roots:server",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });

    const openField = async (kind: "doc" | "text" | "count" | "set", field: string) => {
      const published: ArrayBuffer[] = [];
      const committed: Array<{ kind: string; payload: string }> = [];
      const backend = await openNativeFieldBackend(
        store.nativeField!,
        { table: "roots", rowId, field, kind },
        async (update) => {
          published.push(update.slice(0));
          const writer = createWriter(store, toSchema(rootSchema));
          await writer.db.merge.apply("roots" as never, rowId as never, field, { update });
          const result = await store.commit(writer.toBatch());
          committed.push(
            ...(result.crdtOps ?? []).map((operation) => ({
              kind: operation.kind,
              payload: operation.payload,
            })),
          );
        },
      );
      return { backend, committed, published };
    };

    const doc = await openField("doc", "doc");
    const docHandle = bindField(doc.backend, "map");
    const docGroup = await docHandle.group.create((group) => {
      group.map.assign({ target: group.root, key: "title", value: "native" });
      return null;
    });

    const text = await openField("text", "text");
    const textHandle = bindField(text.backend, "text");
    const textGroup = await textHandle.group.create((group) => {
      group.text.insert({ target: group.root, at: { type: "start" }, text: "native" });
      return null;
    });

    const count = await openField("count", "count");
    const countHandle = bindField(count.backend, "count");
    const countGroup = await countHandle.group.create((group) => {
      group.count.add({ target: group.root, delta: 7n });
      return null;
    });

    const set = await openField("set", "set");
    const setHandle = bindField(set.backend, "set");
    const setGroup = await setHandle.group.create((group) => {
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
      const manifest = await store.crdt.manifest.read("roots", rowId, field);
      expect(manifest).toMatchObject({ kind });
      expect(committed).toHaveLength(1);
      expect(committed[0]).toMatchObject({ kind });
      expect(Uint8Array.from(Buffer.from(committed[0]!.payload, "base64"))).toEqual(
        new Uint8Array(published[0]!),
      );
      expect(await store.crdt.value.read("roots", rowId, field)).toBeDefined();
    }
    await docHandle.close();
    await textHandle.close();
    await countHandle.close();
    await setHandle.close();
    await store.close();
  });

  test("native field observation and empty recovery survive flush, close, and reopen", async () => {
    const recovery = JSON.parse(
      readFileSync(
        new URL("../../../../protocol/merge/binding/behavior.json", import.meta.url),
        "utf8",
      ),
    ).recovery as { terminalCodeSamples: string[] };
    expect(recovery.terminalCodeSamples).toContain("invalidGroup");

    const store = await open(tmp("native_field_observation_reopen.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000004";
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "roots",
          id: rowId,
          data: { count: 0, doc: {}, set: [], text: "" },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: "roots:observation",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });

    const apply = async (update: ArrayBuffer) => {
      const writer = createWriter(store, toSchema(rootSchema));
      await writer.db.merge.apply("roots" as never, rowId as never, "doc", { update });
      await store.commit(writer.toBatch());
    };
    const doc = bindField(
      await openNativeFieldBackend(
        store.nativeField!,
        { table: "roots", rowId, field: "doc", kind: "doc" },
        apply,
      ),
      "map",
    );
    const changes: number[] = [];
    const statuses: Array<{ lifecycle: string; dirty: boolean; refused: number }> = [];
    const stopChanges = doc.change.subscribe({ listener: () => changes.push(changes.length) });
    const stopStatuses = doc.status.subscribe({ listener: (status) => statuses.push(status) });

    const group = await doc.group.create((author) => {
      author.map.assign({ target: author.root, key: "title", value: "observed" });
      return null;
    });
    await doc.flush();
    await vi.waitFor(() => expect(changes).toEqual([0]));
    expect(doc.status.get()).toEqual({ lifecycle: "ready", dirty: true, error: null, refused: 0 });
    expect(statuses).toContainEqual({ lifecycle: "ready", dirty: true, error: null, refused: 0 });

    const changePage = await doc.change.list({ paginationOpts: { numItems: 64, cursor: null } });
    expect(changePage.page).not.toHaveLength(0);
    expect(changePage.page.some((change) => change.type === "map")).toBe(true);
    await expect(doc.refusal.get({ id: group.id })).resolves.toBeNull();
    await expect(
      doc.refusal.list({ paginationOpts: { numItems: 64, cursor: null } }),
    ).resolves.toEqual({
      page: [],
      isDone: true,
      continueCursor: "",
    });
    await expect(
      store.nativeField!.crdtRefusalRemove!({
        table: "roots",
        rowId,
        field: "doc",
        id: { bytes: new Uint8Array(group.id.bytes), key: group.id.key },
      }),
    ).resolves.toBe(false);
    await doc.refusal.remove({ id: group.id });
    expect(doc.status.get().refused).toBe(0);
    await new Promise<void>((resolve) => setTimeout(resolve, 0));
    expect(changes).toEqual([0]);

    await doc.close();
    expect(doc.status.get().lifecycle).toBe("closed");
    await expect(
      doc.change.list({ paginationOpts: { numItems: 1, cursor: null } }),
    ).rejects.toThrow("Field is closed");
    stopChanges();
    stopStatuses();

    const reopened = bindField(
      await openNativeFieldBackend(
        store.nativeField!,
        { table: "roots", rowId, field: "doc", kind: "doc" },
        apply,
      ),
      "map",
    );
    await expect(reopened.root.get({ key: "title" })).resolves.toMatchObject({ value: "observed" });
    await reopened.close();
    await store.close();
  });

  test("native doc authors round-trip an owned text container through materialized reads", async () => {
    const mark = materializedReadContract.reads.find(
      ({ name }) => name === "text mark get retains its winning operation",
    )?.expected;
    expect(mark).toMatchObject({ key: "bold", value: { type: "boolean", value: true } });

    const store = await open(tmp("native_dynamic_text_round_trip.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000002";
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "roots",
          id: rowId,
          data: { count: 0, doc: {}, set: [], text: "" },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: "roots:dynamic-text",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });

    const published: ArrayBuffer[] = [];
    const committed: string[] = [];
    const backend = await openNativeFieldBackend(
      store.nativeField!,
      { table: "roots", rowId, field: "doc", kind: "doc" },
      async (update) => {
        published.push(update.slice(0));
        const writer = createWriter(store, toSchema(rootSchema));
        await writer.db.merge.apply("roots" as never, rowId as never, "doc", { update });
        const result = await store.commit(writer.toBatch());
        committed.push(...(result.crdtOps ?? []).map((operation) => operation.payload));
      },
    );
    const doc = bindField(backend, "map");
    const authored = await doc.group.create((group) => {
      const dynamic = group.container.create("text");
      group.map.assign({ target: group.root, key: "body", value: dynamic });
      const insertion = group.text.insert({
        target: dynamic,
        at: { type: "start" },
        text: "abc",
      });
      group.text.mark.assign({
        target: dynamic,
        scalarIds: [{ operationId: insertion.id, scalarOffset: 0 }],
        key: mark!.key!,
        value: mark!.value!.value,
        affinity: { start: "fixed", end: "expand" },
      });
      return { body: dynamic, write: insertion.id };
    });
    await doc.group.create((group) => {
      group.text.insert({
        target: authored.result.body,
        at: { type: "after", anchor: { operationId: authored.result.write, scalarOffset: 0 } },
        text: "X",
      });
      return null;
    });

    expect(published).toHaveLength(2);
    expect(committed).toHaveLength(2);
    for (const [index, update] of published.entries())
      expect(Uint8Array.from(Buffer.from(committed[index]!, "base64"))).toEqual(
        new Uint8Array(update),
      );
    const component = new FieldEngine();
    component.import(published[0]!);
    expect(component.materialize("doc")).toEqual({ body: "abc" });
    component.import(published[1]!);
    expect(component.materialize("doc")).toEqual({ body: "aXbc" });

    const root = await doc.root.get({ key: "body" });
    expect(root?.value).toMatchObject({ kind: "text" });
    const dynamic = await doc.container.get({
      ref: root!.value as ContainerRef<unknown, "text">,
    });
    expect(dynamic?.state).toBe("active");
    if (!dynamic || dynamic.state !== "active") throw new Error("dynamic text is not active");

    const page = await dynamic.handle.list({ paginationOpts: { numItems: 64, cursor: null } });
    expect(page).toMatchObject({
      page: [{ text: "aXbc" }],
      isDone: true,
      continueCursor: "",
    });
    const scalar = page.page[0]!.scalarIds[0]!;
    await expect(
      dynamic.handle.mark.get({ scalarId: scalar, key: mark!.key! }),
    ).resolves.toMatchObject({
      key: mark!.key,
      value: mark!.value!.value,
    });
    const end = await dynamic.handle.position.capture({
      index: 4n,
      affinity: "right",
    });
    await expect(dynamic.handle.position.locate({ position: end })).resolves.toBe(4n);

    await doc.close();
    await store.close();
  });

  test("native doc fields retain every dynamic container through one publication and reopen", async () => {
    const path = tmp("native_dynamic_container_matrix.db");
    const rowId = "roots|00000000000040008000000000000005";
    let store = await open(path);
    await store.setup(rootSchema);
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "roots",
          id: rowId,
          data: { count: 0, doc: {}, set: [], text: "" },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: "roots:dynamic-matrix",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });

    const published: ArrayBuffer[] = [];
    const committed: string[] = [];
    const apply = async (update: ArrayBuffer) => {
      published.push(update.slice(0));
      const writer = createWriter(store, toSchema(rootSchema));
      await writer.db.merge.apply("roots" as never, rowId as never, "doc", { update });
      const result = await store.commit(writer.toBatch());
      committed.push(...(result.crdtOps ?? []).map((operation) => operation.payload));
    };
    const doc = bindField(
      await openNativeFieldBackend(
        store.nativeField!,
        { table: "roots", rowId, field: "doc", kind: "doc" },
        apply,
      ),
      "map",
    );

    await doc.group.create((group) => {
      const register = group.container.create("register");
      const count = group.container.create("count");
      const set = group.container.create("set");
      const map = group.container.create("map");
      const sequence = group.container.create("sequence");
      const text = group.container.create("text");
      const tree = group.container.create("tree");
      for (const [key, value] of [
        ["register", register],
        ["count", count],
        ["set", set],
        ["map", map],
        ["sequence", sequence],
        ["text", text],
        ["tree", tree],
      ] as const)
        group.map.assign({ target: group.root, key, value });

      group.register.assign({ target: register, value: "registered" });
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
    expect(Uint8Array.from(Buffer.from(committed[0]!, "base64"))).toEqual(
      new Uint8Array(published[0]!),
    );
    const component = new FieldEngine();
    component.import(published[0]!);
    expect(component.materialize("doc")).toEqual({
      register: "registered",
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
    await expect(doc.root.get({ key: "register" })).resolves.toMatchObject({
      value: { kind: "register" },
    });
    const sequenceState = await doc.container.get({
      ref: (await doc.root.get({ key: "sequence" }))!.value as ContainerRef<unknown, "sequence">,
    });
    if (!sequenceState || sequenceState.state !== "active")
      throw new Error("sequence is not active");
    const sequenceStart = await sequenceState.handle.position.capture({
      index: 0n,
      affinity: "right",
    });
    const treeState = await doc.container.get({
      ref: (await doc.root.get({ key: "tree" }))!.value as ContainerRef<unknown, "tree">,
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
          ref: (await doc.root.get({ key: "text" }))!.value as ContainerRef<unknown, "text">,
        })
      )?.state,
    ).toBe("active");
    await doc.close();
    await store.close();

    store = await open(path);
    await store.setup(rootSchema);
    const reopened = bindField(
      await openNativeFieldBackend(
        store.nativeField!,
        { table: "roots", rowId, field: "doc", kind: "doc" },
        async () => undefined,
      ),
      "map",
    );
    const active = async <
      Kind extends "register" | "count" | "set" | "map" | "sequence" | "text" | "tree",
    >(
      key: string,
      kind: Kind,
    ) => {
      const entry = await reopened.root.get({ key });
      expect(entry?.value).toMatchObject({ kind });
      const container = await reopened.container.get({
        ref: entry!.value as ContainerRef<unknown, Kind>,
      });
      expect(container?.state).toBe("active");
      if (!container || container.state !== "active") throw new Error(`${kind} is not active`);
      return container.handle;
    };

    const register = await active("register", "register");
    await expect(register.get()).resolves.toMatchObject({ value: "registered" });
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
    await expect(sequence.position.locate({ position: sequenceStart })).resolves.toBe(0n);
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
    await expect(tree.position.locate({ position: treeStart })).resolves.toEqual({
      parentNodeId: null,
      index: 0n,
    });

    await reopened.close();
    await store.close();
  });

  test("native group visibility reads its winning same-scope control", async () => {
    const contract = materializedReadContract.groupVisibility;
    expect(contract).toEqual({
      target: "ordinary-same-scope-group-token",
      cases: [
        { name: "uncontrolled", expected: true },
        { name: "winning-hidden-control", expected: false },
        { name: "winning-visible-control", expected: true },
      ],
      winner: "highest-priority-actor-scoped-control",
      unknown: null,
      crossScope: "refused",
    });

    const store = await open(tmp("native_group_visibility_read.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000003";
    await store.commit({
      deletes: [],
      docWrites: [
        {
          table: "roots",
          id: rowId,
          data: { count: 0, doc: {}, set: [], text: "" },
          cols: {},
          creationTime: 1,
        },
      ],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: "roots:visibility",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });

    const openField = async (kind: "doc" | "text", field: "doc" | "text") =>
      openNativeFieldBackend(
        store.nativeField!,
        { table: "roots", rowId, field, kind },
        async (update) => {
          const writer = createWriter(store, toSchema(rootSchema));
          await writer.db.merge.apply("roots" as never, rowId as never, field, { update });
          await store.commit(writer.toBatch());
        },
      );
    const doc = bindField(await openField("doc", "doc"), "map");
    const ordinary = await doc.group.create((group) => {
      group.map.assign({ target: group.root, key: "title", value: "visible" });
      return null;
    });
    await expect(doc.group.visibility.get({ id: ordinary.id })).resolves.toEqual({
      id: ordinary.id,
      visible: true,
    });

    await doc.group.visibility.assign({ targetGroupId: ordinary.id, visible: false });
    await expect(doc.group.visibility.get({ id: ordinary.id })).resolves.toEqual({
      id: ordinary.id,
      visible: false,
    });

    const text = bindField(await openField("text", "text"), "text");
    const foreign = await text.group.create((group) => {
      group.text.insert({ target: group.root, at: { type: "start" }, text: "foreign" });
      return null;
    });
    await expect(doc.group.visibility.get({ id: foreign.id as never })).rejects.toThrow("scope");

    await doc.close();
    await text.close();
    await store.close();
  });

  test("one-docWrite uses generic commit when the binding has no fast path", async () => {
    const genericCommits: Array<{ batch: unknown; options: unknown }> = [];
    const store = wrapBinding({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      commit: async (batch: unknown, options: unknown) => {
        genericCommits.push({ batch, options });
        return { changedTables: ["issues"], changes: [], commitSeq: 1 };
      },
      setup: async () => undefined,
    });

    const docWrite = issue("missing-fast-path", "missing", "open");
    await expect(
      store.commitOneDocWrite!(
        { fresh: true, dataOnly: true, docWrite },
        { changes: "omit", mutation: "none", source: "local" },
      ),
    ).resolves.toEqual({ changedTables: ["issues"], changes: [], commitSeq: 1 });
    expect(genericCommits).toHaveLength(1);
    expect(genericCommits[0]).toMatchObject({
      batch: {
        docWrites: [{ table: docWrite.table, id: docWrite.id }],
        deletes: [],
        freshIds: [{ table: docWrite.table, id: docWrite.id }],
        dataOnlyIds: [{ table: docWrite.table, id: docWrite.id }],
      },
      options: { includeChanges: false, source: "local" },
    });
  });

  test("completes a claimed upload through the atomic mapping path", async () => {
    const store = await open(tmp("native_upload_complete.db"));
    await store.setup(schema);
    await store.upload.write({
      contentType: "text/plain",
      createdTime: 10,
      localStorageId: "_storage|local",
      sha256: "sha256:abc",
      size: 3,
      lease: "pending",
      updatedTime: 10,
    });
    await store.id.write({
      createdTime: 10,
      localId: "_storage|local",
      mapping: "local",
      table: "_storage",
      updatedTime: 10,
    });

    expect(
      await store.upload.lease.write({
        lease: "claimed",
        owner: "remote",
        nowMs: 20,
        leaseUntil: 120,
      }),
    ).toMatchObject({
      localStorageId: "_storage|local",
      owner: "remote",
      lease: "claimed",
    });
    await expect(
      store.upload.complete("_storage|local", "other", "_storage|server", 30),
    ).resolves.toBe(false);

    await expect(
      store.upload.complete("_storage|local", "remote", "_storage|server", 30),
    ).resolves.toBe(true);

    expect(await store.upload.read()).toEqual([]);
    expect(await store.id.read("_storage", "_storage|local")).toMatchObject({
      convexId: "_storage|server",
      localId: "_storage|local",
      mapping: "mapped",
      table: "_storage",
    });
    expect(await store.id.read("_storage", "_storage|local")).toMatchObject({
      createdTime: 10,
      updatedTime: 30,
    });
    await expect(
      store.upload.lease.write({
        lease: "pending",
        owner: "remote",
        nowMs: 40,
      } as never),
    ).rejects.toThrow("invalid upload lease pending command payload");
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
      store.schedule.write({
        jobId: "_scheduled_functions|local",
        kind: "mutation",
        name: "tasks:run",
        args: "{}",
        dueTime: 1,
        state: "running",
        createdTime: 1,
        updatedTime: 1,
      } as never),
    ).rejects.toThrow("invalid scheduled job state: running");
    await store.close();
  });

  test("native commits reject partial terminal metadata", async () => {
    const store = await open(tmp("native_commit_exact_metadata.db"));
    await store.setup(schema);
    await expect(
      store.commit({ deletes: [], docWrites: [] }, {
        changes: "omit",
        mutation: "terminal",
        mutationArgs: "{}",
        mutationIsFresh: false,
        mutationId: "mutation:partial",
        mutationName: "issues:send",
        mutationResult: "null",
        push: { json: "{}" },
        source: "local",
      } as never),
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
    const last = first.docs.at(-1)!;
    const resumed = await store.doc.page.read({
      table: "issues",
      order: "asc",
      resumeAfterKey: [last._creationTime, last._id],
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
      (first as unknown as { status: string }).status = "mutated";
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

    const settled = store.readCacheStats().queryTableEpochs.issues ?? 0;
    await store.commit({
      docWrites: [issue("a", "A3", "closed")],
      deletes: [],
      dataOnlyIds: [{ table: "issues", id: "a" }],
    });
    const dataOnlyPage = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    expect(dataOnlyPage).not.toBe(page);
    expect(dataOnlyPage.docs[0]?.title).toBe("A3");
    expect(store.readCacheStats().queryTableEpochs.issues).toBe(settled);

    const stats = store.readCacheStats();
    expect(stats.hits.doc).toBeGreaterThanOrEqual(2);
    expect(stats.hits.page).toBeGreaterThanOrEqual(2);
    expect(stats.docTableEpochs.issues).toBeUndefined();
    expect(stats.docTableEpochs.notes).toBeUndefined();
    expect(stats.queryTableEpochs.issues).toBe(settled);

    await store.commit({ docWrites: [issue("b", "B", "closed")], deletes: [] });
    const invalidatedPage = await store.doc.page.read({
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq", value: "closed" }],
      order: "asc",
    });
    expect(invalidatedPage).not.toBe(page);
    expect(store.readCacheStats().queryTableEpochs.issues).toBe(settled + 1);

    await store.close();
  });

  test("refuses to cache a page whose read raced the commit that invalidated it", async () => {
    let releasePage: ((page: { text: string; cursor: null }) => void) | undefined;
    let pageReads = 0;
    const store = wrapBinding({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      commit: async () => ({ changedTables: ["issues"], changes: [], commitSeq: 1 }),
      docPageRead: async () => {
        pageReads += 1;
        return await new Promise<{ text: string; cursor: null }>((resolve) => {
          releasePage = resolve;
        });
      },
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
    expect(store.readCacheStats().pageEntries).toBe(1);

    await store.close();
  });

  test("serves a cached page across a commit that inserts past its end", async () => {
    const store = await openRankedCache("native_read_cache_retain_after.db");

    const page = await store.doc.page.read(rankSpec);
    expect(page.docs.map((doc) => doc.rank)).toEqual([1, 2]);
    expect(page.cursor).not.toBeNull();

    const before = store.readCacheStats();
    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    const served = await store.doc.page.read(rankSpec);
    const after = store.readCacheStats();

    expect(served).toBe(page);
    expect(after.hits.page).toBe(before.hits.page + 1);
    expect(after.misses.page).toBe(before.misses.page);
    expect(after.pagesRetained).toBe(before.pagesRetained + 1);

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

    const before = store.readCacheStats();
    await store.commit({
      deletes: [],
      docWrites: [issue("b", "B", "closed")],
      freshIds: [{ table: "issues", id: "b" }],
    });
    const served = await store.doc.page.read(spec);

    expect(served).toBe(page);
    expect(store.readCacheStats().pagesRetained).toBe(before.pagesRetained + 1);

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

    const before = store.readCacheStats();
    await store.commit({
      deletes: [],
      docWrites: [ranked("r0", 0, 9)],
      freshIds: [{ table: "ranked", id: "r0" }],
    });
    const served = await store.doc.page.read(spec);

    expect(served).toBe(page);
    expect(store.readCacheStats().pagesRetained).toBe(before.pagesRetained + 1);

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
    const pages = [
      { text: '[{"_id":"r1","_creationTime":1,"rank":1,"label":"r1"}]', cursor: "c" },
      { text: '[{"_id":"r2","_creationTime":2,"rank":2,"label":"stale"}]', cursor: "c" },
      { text: '[{"_id":"r2","_creationTime":2,"rank":2,"label":"fresh"}]', cursor: "c" },
    ];
    const store = wrapBinding({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      commit: async () => ({ changedTables: ["ranked"], changes: [], commitSeq: 1 }),
      docPageRead: async () => {
        const index = pageReads++;
        if (index === 0) return pages[0]!;
        return await new Promise<{ text: string; cursor: string | null }>((resolve) => {
          releasePage = resolve;
        });
      },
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
    releasePage!(pages[1]!);
    expect((await inflight).docs[0]?.label).toBe("stale");

    // The retained page survived the commit; the answer that raced it did not become an entry.
    expect(await store.doc.page.read(retained)).toBe(first);
    const settled = store.doc.page.read(racing);
    releasePage!(pages[2]!);
    expect((await settled).docs[0]?.label).toBe("fresh");
    expect(pageReads).toBe(3);

    await store.close();
  });

  test("keeps a page filled only when the store also minted a cursor for it", async () => {
    // The native store fetches one row past the page, so a live cursor there already implies a
    // filled page. This stand-in produces the shape that backend cannot: a short page carrying a
    // cursor, which the page-size half of the check is what refuses.
    let pageReads = 0;
    const store = wrapBinding({
      clear: async () => undefined,
      clockRead: () => 1,
      close: async () => undefined,
      commit: async () => ({ changedTables: ["ranked"], changes: [], commitSeq: 1 }),
      docPageRead: async () => {
        pageReads += 1;
        return {
          text: '[{"_id":"r1","_creationTime":1,"rank":1,"label":"r1"}]',
          cursor: "c",
        };
      },
      setup: async () => undefined,
    });
    await store.setup(cacheSchema);

    await store.doc.page.read(rankSpec);
    await store.commit({
      deletes: [],
      docWrites: [ranked("r9", 9, 9)],
      freshIds: [{ table: "ranked", id: "r9" }],
    });
    await store.doc.page.read(rankSpec);

    expect(pageReads).toBe(2);

    await store.close();
  });

  test("keeps query cache entries bounded under repeated invalidation", async () => {
    const store = await open(tmp("native_read_cache_bounded.db"));
    await store.setup(cacheSchema);
    await store.commit({ docWrites: [issue("a", "A", "open")], deletes: [] });

    const spec = {
      table: "issues",
      index: "by_status",
      bounds: [{ kind: "eq" as const, value: "open" }],
      order: "asc" as const,
    };
    for (let round = 0; round < 200; round += 1) {
      await store.doc.page.read(spec);
      await store.commit({ docWrites: [issue("a", `A${round}`, "open")], deletes: [] });
    }
    await store.doc.page.read(spec);

    const stats = store.readCacheStats();
    expect(stats.pageEntries).toBe(1);
    expect(stats.evictions).toBe(0);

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

    const before = store.readCacheStats();
    const served = await store.doc.page.read(issueSpec);
    const after = store.readCacheStats();
    expect(served).toBe(page);
    expect(after.hits.page).toBe(before.hits.page + 1);
    expect(after.misses.page).toBe(before.misses.page);
    expect(after.evictions).toBe(0);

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

    const first = (await store.doc.read("issues", "bytes")) as StoredDoc & {
      bytes: ArrayBuffer;
    };
    const second = (await store.doc.read("issues", "bytes")) as StoredDoc & {
      bytes: ArrayBuffer;
    };
    expect(second).not.toBe(first);
    new Uint8Array(first.bytes)[0] = 9;
    const third = (await store.doc.read("issues", "bytes")) as StoredDoc & {
      bytes: ArrayBuffer;
    };
    expect(new Uint8Array(third.bytes)).toEqual(new Uint8Array([1, 2, 3]));
    expect(store.readCacheStats().unshareableReturns).toBeGreaterThanOrEqual(3);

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

  test("the persisted manifest carries the document and local-field validators back", async () => {
    const store = await open(tmp("native_manifest_validators.db"));
    const declared: StoreSchema = {
      hash: "3".repeat(64),
      tables: [
        {
          name: "issues",
          placement: "replicated",
          columns: [{ name: "status" }],
          indexes: [{ name: "by_status", fields: ["status"] }],
          document: {
            type: "object",
            value: { status: { fieldType: { type: "string" }, optional: false } },
          },
          localFields: [{ field: "expanded", validator: { type: "boolean" } }],
        },
      ],
    };
    await store.setup(declared);

    const prepared = await store.candidate.prepare({ ...declared, hash: "4".repeat(64) });

    const table = prepared.sourceSchema.tables.find((entry) => entry.name === "issues");
    expect(table?.document).toEqual(declared.tables[0]!.document);
    expect(table?.localFields).toEqual([{ field: "expanded", validator: { type: "boolean" } }]);
    await store.close();
  });
});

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
