import type { GenericDataModel } from "convex/server";
import { describe, expect, test } from "vitest";

import type { TextEditor, DocEditor } from "../../src/merge/editor";
import { tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Staged } from "../../src/runtime/transaction";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { branded } from "../testkit/id";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";

const schema: StoreSchema = {
  hash: "a".repeat(64),
  tables: [
    {
      name: "documents",
      placement: "replicated",
      columns: [{ name: "title" }],
      indexes: [],
      mergeFields: [
        { field: "outline", kind: "doc", projection: { type: "object", value: {} } },
        { field: "body", kind: "text" },
      ],
    },
  ],
};
const rowId = "documents|00000000000040008000000000000001";
const row = branded("documents", rowId);

/**
 * One application mutation: its edits to both fields and its row patch, committed as one store
 * commit, the boundary a replicated mutation's handler commits at. `commit` returns the writer and
 * staging to commit, or leaves them uncommitted, as a handler that throws late does.
 */
class Mutation {
  readonly staged = new Staged();
  readonly writer: Writer<GenericDataModel>;

  constructor(private readonly store: Store<NativeStore>) {
    this.writer = new Writer(store, tables(schema), new Ids(), this.staged);
  }

  get body(): TextEditor {
    return this.writer.field("documents", row, "body");
  }

  get outline(): DocEditor {
    return this.writer.field("documents", row, "outline");
  }

  async commit(): Promise<void> {
    await this.writer.settle();
    await this.store.commit(this.staged.batch());
  }
}

async function open(path: string) {
  const store = await openNativeStore(nativeModule().Store, path);
  await store.setup(schema);
  return store;
}

async function created(store: Store<NativeStore>) {
  await store.commit({
    deletes: [],
    docWrites: [
      {
        table: "documents",
        id: rowId,
        data: { body: "", outline: {}, title: "before" },
        cols: { title: "before" },
        creationTime: 1,
      },
    ],
    freshIds: [{ table: "documents", id: rowId }],
    idMappings: [
      {
        table: "documents",
        localId: rowId,
        convexId: "documents:transaction",
        mapping: "mapped",
        createdTime: 1,
        updatedTime: 1,
      },
    ],
  });
}

async function read(store: Store<NativeStore>) {
  const reader = new Writer(store, tables(schema), new Ids(), new Staged());
  return await reader.get("documents", row);
}

const writers = async (store: Store<NativeStore>) => ({
  body: await store.merge.writer.read({ table: "documents", rowId, field: "body" }, "text"),
  outline: await store.merge.writer.read({ table: "documents", rowId, field: "outline" }, "doc"),
});

async function edited(mutation: Mutation, text: string, key: string, value: string) {
  const typed = await mutation.body.insert({ at: { type: "start" }, text });
  await mutation.outline.assign({ key, value });
  await mutation.writer.patch("documents", row, { title: text });
  return typed;
}

describe("a mutation edits several fields and a row as one commit", () => {
  test("commits both fields and the row together", async () => {
    const store = await open(tmp("action_commit.db"));
    await created(store);
    const mutation = new Mutation(store);
    const typed = await edited(mutation, "hello", "k", "v");
    expect(await read(store)).toMatchObject({ body: "", outline: {}, title: "before" });
    await mutation.commit();
    expect(await read(store)).toMatchObject({
      body: "hello",
      outline: { k: "v" },
      title: "hello",
    });
    expect(typed.id.bytes.byteLength).toBeGreaterThan(0);
    await store.close();
  });

  test("a refusal anywhere in the mutation leaves every field and the row untouched", async () => {
    const store = await open(tmp("action_refuse.db"));
    await created(store);
    const before = await writers(store);
    const refused = new Mutation(store);
    await edited(refused, "lost", "lost", "yes");
    await refused.writer.settle();
    const batch = refused.staged.batch();
    await expect(
      store.commit({
        ...batch,
        docWrites: [
          ...batch.docWrites,
          { table: "missing", id: rowId, data: {}, cols: {}, creationTime: 2 },
        ],
      }),
    ).rejects.toThrow();
    expect(await read(store)).toMatchObject({ body: "", outline: {}, title: "before" });
    expect(await writers(store)).toEqual(before);
    const kept = new Mutation(store);
    await edited(kept, "kept", "kept", "yes");
    await kept.commit();
    expect(await read(store)).toMatchObject({ body: "kept", outline: { kept: "yes" } });
    await store.close();
  });

  test("every edit of one field in one mutation is one group, through one editor", async () => {
    const store = await open(tmp("action_once.db"));
    await created(store);
    const before = await writers(store);
    const mutation = new Mutation(store);
    expect(mutation.outline).toBe(mutation.outline);
    await mutation.outline.assign({ key: "a", value: "1" });
    await mutation.outline.assign({ key: "b", value: "2" });
    await mutation.writer.settle();
    const batch = mutation.staged.batch();
    expect(batch.mergeOps).toHaveLength(1);
    await store.commit(batch);
    expect(await read(store)).toMatchObject({ outline: { a: "1", b: "2" } });
    const after = await writers(store);
    expect(after.outline.group).not.toEqual(before.outline.group);
    expect(after.body).toEqual(before.body);
    await store.close();
  });

  test("a mutation that never commits publishes nothing and spends no writer counter", async () => {
    const store = await open(tmp("action_abandon.db"));
    await created(store);
    const before = await writers(store);
    await edited(new Mutation(store), "abandoned", "abandoned", "yes");
    expect(await read(store)).toMatchObject({ body: "", outline: {} });
    expect(await writers(store)).toEqual(before);
    const after = new Mutation(store);
    await after.outline.assign({ key: "after", value: "yes" });
    await after.commit();
    expect(await read(store)).toMatchObject({ outline: { after: "yes" } });
    await store.close();
  });

  test("a store reopened between editing and commit holds nothing edited; a committed mutation survives", async () => {
    const path = tmp("action_reopen.db");
    const first = await open(path);
    await created(first);
    await edited(new Mutation(first), "crashed", "crashed", "yes");
    await first.close();
    const second = await open(path);
    expect(await read(second)).toMatchObject({ body: "", outline: {}, title: "before" });
    const mutation = new Mutation(second);
    await edited(mutation, "durable", "durable", "yes");
    await mutation.commit();
    await second.close();
    const third = await open(path);
    expect(await read(third)).toMatchObject({
      body: "durable",
      outline: { durable: "yes" },
      title: "durable",
    });
    await third.close();
  });

  test("one store commit whose second field names a group its writer does not author next lands neither field nor the row", async () => {
    const store = await open(tmp("action_torn.db"));
    await created(store);
    const mutation = new Mutation(store);
    await edited(mutation, "torn", "torn", "yes");
    await mutation.writer.settle();
    const batch = mutation.staged.batch();
    const skipped = (group: Uint8Array) => {
      const next = group.slice();
      next[23] = (next[23] ?? 0) + 5;
      return next;
    };
    await expect(
      store.commit({
        ...batch,
        mergeOps: (batch.mergeOps ?? []).map((op) =>
          op.field === "outline" ? { ...op, group: skipped(op.group) } : op,
        ),
      }),
    ).rejects.toThrow();
    expect(await read(store)).toMatchObject({ body: "", outline: {}, title: "before" });
    await store.close();
  });
});
