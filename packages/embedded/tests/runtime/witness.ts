import { expect, test } from "vitest";
import { v } from "convex/values";

import { ReadSet } from "../../src/runtime/push-envelope";
import { Reader, tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Staged } from "../../src/runtime/transaction";
import { defineEmbeddedSchema, localTable, replicatedTable } from "../../src/schema/define";
import { branded, localIdForKey } from "../testkit/id";
import { FakeStore } from "../testkit/fake/store";

const schema = tables(
  defineEmbeddedSchema({
    issues: replicatedTable({ title: v.string() }),
    drafts: localTable({ title: v.string() }),
  }).runtime,
);

function counted(table: string) {
  const id = localIdForKey(table, "a1b2c3d4e5f60718");
  const calls = { read: 0, version: 0 };
  const store = new FakeStore({
    doc: {
      read: async () => {
        calls.read += 1;
        return { _id: id, _creationTime: 1, title: "t" };
      },
      version: {
        read: async () => {
          calls.version += 1;
          return 3;
        },
      },
    },
    merge: { manifest: { read: async () => undefined } },
    id: { read: async () => undefined },
    clock: { read: () => 1 },
  });
  return { id, calls, store };
}

test("a get no push envelope witnesses reads the row alone", async () => {
  for (const table of ["issues", "drafts"] as const) {
    const { id, calls, store } = counted(table);
    const db = new Reader(store, schema, undefined, table === "drafts" ? "device" : "replicated");
    expect(await db.get(table, branded(table, id))).toMatchObject({ title: "t" });
    expect(calls).toEqual({ read: 1, version: 0 });
  }
});

test("a pushed mutation carries no witness of a plain read or write", async () => {
  const { id, calls, store } = counted("issues");
  const reads = new ReadSet();
  const db = new Writer(store, schema, new Ids(), new Staged(), reads);
  const row = await db.get("issues", branded("issues", id));
  expect({ ...row }).toMatchObject({ title: "t" });
  await db.patch("issues", branded("issues", id), { title: "u" });
  await db.replace("issues", branded("issues", id), { title: "v" });
  await db.delete("issues", branded("issues", id));
  expect(reads.witnesses()).toEqual([]);
  expect(calls.version).toBe(0);
});
