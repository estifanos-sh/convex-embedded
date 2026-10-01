import { expect, test } from "vitest";
import { v } from "convex/values";

import { Reader, tables } from "../../src/runtime/database";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import type { StoredDoc } from "../../src/storage/types";
import { branded, localIdForKey } from "../testkit/id";
import { FakeStore } from "../testkit/fake/store";
import { first } from "../testkit/value";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    title: e.text(),
  }),
  notes: replicatedTable({ title: v.string() }),
});
const runtimeSchema = tables(schema.runtime);
const id = localIdForKey("documents", "disclosure");
const stored = { _id: id, _creationTime: 1 };
const deviceFields = { [id]: { body: "large history", title: "Visible" } };

const localId = localIdForKey("documents", "a1b2c3d4e5f60718");
const localStored = { _id: localId, _creationTime: 1, title: "projected" };

// A cursor names the read it came from: a full scan of `documents`, ascending.
const startCursor = btoa(
  JSON.stringify({
    f: ["_creationTime", "_id"],
    k: [0, ""],
    u: [],
    q: JSON.stringify({ table: "documents", index: null, order: "asc", bounds: [] }),
  }),
)
  .replaceAll("+", "-")
  .replaceAll("/", "_")
  .replaceAll("=", "");

function reader(disclosure?: Readonly<Record<string, readonly string[]>>) {
  const store = {
    doc: {
      read: async () => stored,
      version: { read: async () => 1 },
      page: { read: async () => ({ docs: [stored], cursor: null, deviceFields }) },
    },
    local: { fields: { read: async () => deviceFields[id] } },
    merge: { manifest: { read: async () => undefined } },
  };
  return new Reader(new FakeStore(store), runtimeSchema, undefined, "device", disclosure);
}

test("local get and collections enforce selected fields over cached hidden data", async () => {
  const db = reader({ documents: ["title"] });
  const document = await db.get("documents", branded("documents", id));
  expect(document?.title).toBe("Visible");
  expect(() => document?.body).toThrow("documents.body");

  const taken = await db.query("documents").take(1);
  expect(taken).toHaveLength(1);
  expect(taken[0]?.title).toBe("Visible");
  expect(() => taken[0]?.body).toThrow("documents.body");

  const page = await reader({ documents: ["title"] })
    .query("documents")
    .paginate({ numItems: 1, cursor: startCursor });
  expect(page.page[0]?.title).toBe("Visible");
  expect(() => page.page[0]?.body).toThrow("documents.body");
});

function localReader(
  runtime: typeof runtimeSchema,
  documentId: string,
  document: StoredDoc,
  device: Record<string, Record<string, unknown>>,
  disclosure?: Readonly<Record<string, readonly string[]>>,
  view: "device" | "replicated" = "device",
) {
  const store = {
    capabilities: { hasExactBounds: true },
    doc: {
      read: async () => document,
      version: { read: async () => 1 },
      page: { read: async () => ({ docs: [document], cursor: null, deviceFields: device }) },
    },
    local: { fields: { read: async () => device[documentId] } },
    merge: { manifest: { read: async () => undefined } },
  };
  return new Reader(new FakeStore(store), runtime, undefined, view, disclosure);
}

test("a withheld merge field stays unreadable in a row the store froze", async () => {
  const frozen = Object.freeze({ ...localStored, body: "large history" });
  const db = localReader(
    runtimeSchema,
    localId,
    frozen,
    {},
    { documents: ["title"] },
    "replicated",
  );

  const taken = await db.query("documents").take(1);
  expect(taken[0]?.title).toBe("projected");
  expect(() => taken[0]?.body).toThrow("documents.body");
  expect(Object.keys(first(taken))).toEqual(["_id", "_creationTime", "title"]);
});

test("an omitted table is closed-world and omitted metadata keeps legacy hydration", async () => {
  const closed = reader({ notes: ["title"] });
  const document = await closed.get("documents", branded("documents", id));
  expect(() => document?.title).toThrow("documents.title");
  expect(() => document?.body).toThrow("documents.body");
  const rows = await closed.query("documents").collect();
  expect(() => rows[0]?.title).toThrow("documents.title");

  const legacy = await reader().get("documents", branded("documents", id));
  expect(legacy?.title).toBe("Visible");
  expect(legacy?.body).toBe("large history");
});
