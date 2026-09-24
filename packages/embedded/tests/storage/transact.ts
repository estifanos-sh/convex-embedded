import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";
import { describe, expect, test } from "vitest";

import type { FieldValue } from "../../src/merge/binding";
import { Frame } from "../../src/merge/frame";
import type { PlanGroup } from "../../src/merge/plan";
import { Transaction, type TransactionClient } from "../../src/runtime/transact";
import { tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Field } from "../../src/runtime/field";
import { Staged } from "../../src/runtime/transaction";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { branded } from "../testkit/id";
import { native, nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";
import { relineage } from "../testkit/merge/lineage";
import { ACTOR, frame } from "../testkit/merge/requirement";
import { forged } from "../testkit/value";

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

type Edit = { body: ArrayBuffer; outline: ArrayBuffer; title: string };
const edit = makeFunctionReference<"mutation", Edit, null>("documents:edit");
const refuse = makeFunctionReference<"mutation", Edit, null>("documents:refuse");

/**
 * The application mutation a transaction commits through: both fields forwarded and the row patched in
 * one store commit, the same boundary a replicated mutation's handler commits at. `refuse` throws
 * after staging everything, as a handler refusing late does.
 */
class Mutations implements TransactionClient {
  constructor(private readonly store: Store<NativeStore>) {}

  async mutation<Args extends Record<string, unknown>, Result>(
    mutation: FunctionReference<"mutation", "public", Args, Result>,
    args: Args,
  ): Promise<Result> {
    const { body, outline, title } = forged<Edit>(args);
    const staged = new Staged();
    const writer = new Writer(this.store, tables(schema), new Ids(), staged);
    await writer.field.merge("documents", row, "body", { update: body });
    await writer.field.merge("documents", row, "outline", { update: outline });
    await writer.patch("documents", row, { title });
    if (getFunctionName(mutation) === getFunctionName(refuse))
      throw new Error("refused by the application");
    await this.store.commit(staged.batch());
    return forged<Result>(null);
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

async function fields(store: Store<NativeStore>) {
  const apply = (field: string) => async (update: ArrayBuffer) => {
    const staged = new Staged();
    const writer = new Writer(store, tables(schema), new Ids(), staged);
    await writer.field.merge("documents", row, field, { update });
    await store.commit(staged.batch());
  };
  const text = await Field.open<unknown, "text">(
    native(store),
    { table: "documents", rowId, field: "body", kind: "text" },
    apply("body"),
  );
  const doc = await Field.open<unknown, "map">(
    native(store),
    { table: "documents", rowId, field: "outline", kind: "doc" },
    apply("outline"),
  );
  return { text, doc };
}

async function read(store: Store<NativeStore>) {
  const reader = new Writer(store, tables(schema), new Ids(), new Staged());
  return await reader.get("documents", row);
}

const hello = (text: string) => (group: PlanGroup<"text", FieldValue<unknown>>) => {
  group.text.insert({ target: group.root, at: { type: "start" }, text });
  return null;
};
const key = (name: string, value: string) => (group: PlanGroup<"map", FieldValue<unknown>>) => {
  group.map.assign({ target: group.root, key: name, value });
  return null;
};

describe("a transaction authors several fields and a row as one settlement", () => {
  test("commits both fields and the row together", async () => {
    const store = await open(tmp("action_commit.db"));
    await created(store);
    const { text, doc } = await fields(store);
    const transaction = new Transaction(new Mutations(store));
    const typed = await transaction.stage(text, hello("hello"));
    const keyed = await transaction.stage(doc, key("k", "v"));
    expect(await read(store)).toMatchObject({ body: "", outline: {}, title: "before" });
    await transaction.commit(edit, { body: typed.update, outline: keyed.update, title: "after" });
    expect(await read(store)).toMatchObject({
      body: "hello",
      outline: { k: "v" },
      title: "after",
    });
    expect(typed.id.bytes.byteLength).toBeGreaterThan(0);
    await text.close();
    await doc.close();
    await store.close();
  });

  test("a refusal anywhere in the mutation leaves every field and the row untouched", async () => {
    const store = await open(tmp("action_refuse.db"));
    await created(store);
    const { text, doc } = await fields(store);
    const transaction = new Transaction(new Mutations(store));
    const typed = await transaction.stage(text, hello("lost"));
    const keyed = await transaction.stage(doc, key("lost", "yes"));
    await expect(
      transaction.commit(refuse, { body: typed.update, outline: keyed.update, title: "no" }),
    ).rejects.toThrow("refused by the application");
    expect(await read(store)).toMatchObject({ body: "", outline: {}, title: "before" });
    expect(text.status.get().draft).toBe(false);
    expect(doc.status.get().draft).toBe(false);
    await text.author(hello("kept"));
    await doc.author(key("kept", "yes"));
    expect(await read(store)).toMatchObject({ body: "kept", outline: { kept: "yes" } });
    await text.close();
    await doc.close();
    await store.close();
  });

  test("a field is staged at most once per transaction, and nothing else authors on it meanwhile", async () => {
    const store = await open(tmp("action_once.db"));
    await created(store);
    const { doc } = await fields(store);
    {
      await using transaction = new Transaction(new Mutations(store));
      await transaction.stage(doc, key("a", "1"));
      await expect(transaction.stage(doc, key("b", "2"))).rejects.toThrow();
      await expect(doc.author(key("c", "3"))).rejects.toThrow();
    }
    expect(await read(store)).toMatchObject({ outline: {} });
    await doc.close();
    await store.close();
  });

  test("a transaction closed without commit publishes nothing and frees its fields", async () => {
    const store = await open(tmp("action_abandon.db"));
    await created(store);
    const { text, doc } = await fields(store);
    {
      await using transaction = new Transaction(new Mutations(store));
      await transaction.stage(text, hello("abandoned"));
      await transaction.stage(doc, key("abandoned", "yes"));
    }
    expect(await read(store)).toMatchObject({ body: "", outline: {} });
    await doc.author(key("after", "yes"));
    expect(await read(store)).toMatchObject({ outline: { after: "yes" } });
    await text.close();
    await doc.close();
    await store.close();
  });

  test("a store reopened between staging and commit holds nothing staged; a committed transaction survives", async () => {
    const path = tmp("action_reopen.db");
    const first = await open(path);
    await created(first);
    {
      const { text, doc } = await fields(first);
      const transaction = new Transaction(new Mutations(first));
      await transaction.stage(text, hello("crashed"));
      await transaction.stage(doc, key("crashed", "yes"));
      await first.close();
    }
    const second = await open(path);
    expect(await read(second)).toMatchObject({ body: "", outline: {}, title: "before" });
    const { text, doc } = await fields(second);
    const transaction = new Transaction(new Mutations(second));
    const typed = await transaction.stage(text, hello("durable"));
    const keyed = await transaction.stage(doc, key("durable", "yes"));
    await transaction.commit(edit, { body: typed.update, outline: keyed.update, title: "d" });
    await text.close();
    await doc.close();
    await second.close();
    const third = await open(path);
    expect(await read(third)).toMatchObject({
      body: "durable",
      outline: { durable: "yes" },
      title: "d",
    });
    await third.close();
  });

  test("one store commit whose second field is inadmissible lands neither field nor the row", async () => {
    const store = await open(tmp("action_torn.db"));
    await created(store);
    const { text, doc } = await fields(store);
    let update: ArrayBuffer;
    let outline: ArrayBuffer;
    {
      await using transaction = new Transaction(new Mutations(store));
      update = (await transaction.stage(text, hello("torn"))).update;
      outline = (await transaction.stage(doc, key("torn", "yes"))).update;
    }
    const scope = Frame.decode(new Uint8Array(outline)).lineage;
    const gap = frame(
      ACTOR,
      5n,
      [],
      [
        {
          type: "mapAssign",
          address: null,
          key: new TextEncoder().encode("gap"),
          value: { kind: "string", value: "gap" },
        },
      ],
    );
    const staged = new Staged();
    const writer = new Writer(store, tables(schema), new Ids(), staged);
    await writer.field.merge("documents", row, "body", { update });
    await writer.patch("documents", row, { title: "torn" });
    await expect(
      (async () => {
        await writer.field.merge("documents", row, "outline", {
          update: relineage(gap.bytes, scope).buffer,
        });
        await store.commit(staged.batch());
      })(),
    ).rejects.toThrow(/actorChain/);
    expect(await read(store)).toMatchObject({ body: "", outline: {}, title: "before" });
    await text.close();
    await doc.close();
    await store.close();
  });
});
