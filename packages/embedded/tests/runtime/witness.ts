import { expect, test } from "vitest";
import { v } from "convex/values";

import { ReadSet } from "../../src/runtime/push-envelope";
import { Hosting } from "../../src/runtime/hosting";
import { Reader, tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Staged } from "../../src/runtime/transaction";
import { hashDocument, hashFields } from "../../src/lib/hash";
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

test("a get a push envelope witnesses carries the row's version and content hash", async () => {
  const { id, calls, store } = counted("issues");
  const envelope = new ReadSet(new Hosting(store, schema));
  const db = new Reader(store, schema, envelope);
  await db.get("issues", branded("issues", id));
  expect(calls).toEqual({ read: 1, version: 1 });
  expect(await envelope.witnesses()).toMatchObject([
    { kind: "point", table: "issues", rowId: id, plainHash: expect.any(String) },
  ]);
});

test("a read witnesses only the plain fields its handler reads", async () => {
  const { id, store } = counted("issues");
  const reads = new ReadSet(new Hosting(store, schema));
  const db = new Reader(store, schema, reads);
  const row = await db.get("issues", branded("issues", id));
  expect(row?.title).toBe("t");
  const row2 = { _id: id, _creationTime: 1, title: "t" };
  expect(await reads.witnesses()).toMatchObject([
    {
      kind: "point",
      rowId: id,
      fields: ["title"],
      plainHash: await hashFields(row2, ["title"]),
    },
  ]);
});

test("a read that only checks the row exists witnesses no field", async () => {
  const { id, store } = counted("issues");
  const reads = new ReadSet(new Hosting(store, schema));
  const db = new Reader(store, schema, reads);
  expect(await db.get("issues", branded("issues", id))).not.toBeNull();
  const [point] = await reads.witnesses();
  expect(point).toMatchObject({ fields: [], plainHash: await hashFields({ title: "t" }, []) });
  expect(await hashFields(null, [])).not.toBe(await hashFields({ title: "t" }, []));
});

test("enumerating a row witnesses the whole row", async () => {
  const { id, store } = counted("issues");
  const reads = new ReadSet(new Hosting(store, schema));
  const db = new Reader(store, schema, reads);
  const row = await db.get("issues", branded("issues", id));
  expect({ ...row }).toMatchObject({ title: "t" });
  const [point] = await reads.witnesses();
  expect(point).not.toHaveProperty("fields");
  expect(point).toMatchObject({ plainHash: await hashDocument({ title: "t" }) });
});

test("a patch witnesses the fields it writes, not the row it merges into", async () => {
  const { id, store } = counted("issues");
  const reads = new ReadSet(new Hosting(store, schema));
  const db = new Writer(store, schema, new Ids(), new Staged(), reads);
  await db.patch("issues", branded("issues", id), { title: "u" });
  const [point] = await reads.witnesses();
  expect(point).toMatchObject({ fields: ["title"] });
});

test("a replace or delete witnesses the whole row", async () => {
  for (const write of ["replace", "delete"] as const) {
    const { id, store } = counted("issues");
    const reads = new ReadSet(new Hosting(store, schema));
    const db = new Writer(store, schema, new Ids(), new Staged(), reads);
    if (write === "replace") await db.replace("issues", branded("issues", id), { title: "u" });
    else await db.delete("issues", branded("issues", id));
    const [point] = await reads.witnesses();
    expect(point).not.toHaveProperty("fields");
  }
});
