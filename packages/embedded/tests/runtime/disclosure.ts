import { expect, test } from "vitest";
import { v } from "convex/values";

import { createReader, toSchema } from "../../src/runtime/database";
import {
  toRuntimeStoreSchema,
  defineEmbeddedSchema,
  replicatedTable,
} from "../../src/schema/define";
import { e } from "../../src/schema/values";
import type { StoredDoc } from "../../src/storage/types";
import { localIdForKey } from "../testkit/id";

const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    title: e.text(),
  }),
  notes: replicatedTable({ title: v.string() }),
});
const runtimeSchema = toSchema(toRuntimeStoreSchema(schema));
const id = localIdForKey("documents", "disclosure");
const stored = { _id: id, _creationTime: 1 } as StoredDoc;
const deviceFields = { [id]: { body: "large history", title: "Visible" } };

const localSchema = defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    expanded: e.local(v.boolean()),
    title: e.text(),
  }),
  notes: replicatedTable({ title: v.string() }),
});
const localRuntimeSchema = toSchema(toRuntimeStoreSchema(localSchema));
const localId = localIdForKey("documents", "a1b2c3d4e5f60718");
const localStored = { _id: localId, _creationTime: 1, title: "projected" } as StoredDoc;
const localDeviceFields = { [localId]: { body: "large history", expanded: true } };

const noMergeSchema = defineEmbeddedSchema({
  documents: replicatedTable({ expanded: e.local(v.boolean()) }),
  notes: replicatedTable({ title: v.string() }),
});
const noMergeRuntimeSchema = toSchema(toRuntimeStoreSchema(noMergeSchema));
const noMergeId = localIdForKey("documents", "b1c2d3e4f5061728");
const noMergeStored = { _id: noMergeId, _creationTime: 1 } as StoredDoc;
const noMergeDeviceFields = { [noMergeId]: { expanded: true } };
const startCursor = btoa(JSON.stringify({ f: ["_creationTime", "_id"], k: [0, ""], u: [] }))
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
  return createReader(store as never, runtimeSchema, undefined, "device", disclosure);
}

test("local get and collections enforce selected fields over cached hidden data", async () => {
  const db = reader({ documents: ["title"] });
  const document = await db.get("documents", id as never);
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
  runtime: typeof localRuntimeSchema,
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
  return createReader(store as never, runtime, undefined, view, disclosure);
}

test("a withheld merge field stays unreadable in a row the store froze", async () => {
  const frozen = Object.freeze({ ...localStored, body: "large history" }) as StoredDoc;
  const db = localReader(
    localRuntimeSchema,
    localId,
    frozen,
    {},
    { documents: ["title"] },
    "replicated",
  );

  const taken = await db.query("documents").take(1);
  expect(taken[0]?.title).toBe("projected");
  expect(() => taken[0]?.body).toThrow("documents.body");
  expect(Object.keys(taken[0]!)).toEqual(["_id", "_creationTime", "title"]);
});

test("device-local fields survive collection and point reads beside a hidden merge field", async () => {
  const db = localReader(localRuntimeSchema, localId, localStored, localDeviceFields, {
    documents: ["title"],
  });

  const document = await db.get("documents", localId as never);
  expect(document?.title).toBe("projected");
  expect((document as unknown as { expanded?: boolean })?.expanded).toBe(true);
  expect(() => document?.body).toThrow("documents.body");

  const taken = await db.query("documents").take(1);
  expect(taken).toHaveLength(1);
  expect(taken[0]?.title).toBe("projected");
  expect((taken[0] as unknown as { expanded?: boolean })?.expanded).toBe(true);
  expect(() => taken[0]?.body).toThrow("documents.body");
});

test("a fully disclosed device overlay keeps its take result shareable", async () => {
  const db = localReader(localRuntimeSchema, localId, localStored, localDeviceFields, {
    documents: ["body", "title"],
  });

  const taken = await db.query("documents").take(1);
  expect((taken[0] as unknown as { expanded?: boolean })?.expanded).toBe(true);
  expect(taken[0]?.body).toBe("large history");
  expect(Object.isFrozen(taken)).toBe(true);
  expect(Object.isFrozen(taken[0])).toBe(true);
});

test("device-local fields survive a table that declares no merge field", async () => {
  const db = localReader(noMergeRuntimeSchema, noMergeId, noMergeStored, noMergeDeviceFields, {
    documents: [],
  });

  const document = await db.get("documents", noMergeId as never);
  expect((document as unknown as { expanded?: boolean })?.expanded).toBe(true);

  const collected = await db.query("documents").collect();
  expect((collected[0] as unknown as { expanded?: boolean })?.expanded).toBe(true);
  expect(Object.isFrozen(collected)).toBe(true);
  expect(Object.isFrozen(collected[0])).toBe(true);
});

test("an omitted table is closed-world and omitted metadata keeps legacy hydration", async () => {
  const closed = reader({ notes: ["title"] });
  const document = await closed.get("documents", id as never);
  expect(() => document?.title).toThrow("documents.title");
  expect(() => document?.body).toThrow("documents.body");
  const rows = await closed.query("documents").collect();
  expect(() => rows[0]?.title).toThrow("documents.title");

  const legacy = await reader().get("documents", id as never);
  expect(legacy?.title).toBe("Visible");
  expect(legacy?.body).toBe("large history");
});
