import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";
import { emptyMergeStorage, idStorage } from "../testkit/storage";
import { expect, test } from "vitest";

import { tables, Writer } from "../../src/runtime/database";
import { Staged } from "../../src/runtime/transaction";
import { Ids } from "../../src/runtime/doc";
import type { RuntimeStorageWriter, StoreSchema } from "../../src/storage/types";
import { branded } from "../testkit/id";
import { Value } from "../../src/runtime/value";
import { e } from "../../src/schema/values";
import { settings } from "../testkit/merge/history";
import { embedded } from "../testkit/schema";

/*
 * The store clock answers a same-millisecond reading as the last one plus 1/64, and every stamp
 * a record carries is whole milliseconds: the native artifact truncates a fraction and the mobile
 * bridge refuses one, so the runtime must never hand either a fraction.
 */

const schema: StoreSchema = {
  hash: "0".repeat(64),
  tables: [{ name: "documents", placement: "replicated", columns: [], indexes: [] }],
};

const existing = "documents|00000000000040008000000000000001";

function fractionalStore(): RuntimeStorageWriter {
  return {
    capabilities: { hasExactBounds: true },
    clock: { read: () => 1_758_400_000_000.015_625 },
    commit: async () => ({ changedTables: [], changes: [], commitSeq: 1 }),
    doc: {
      read: async (_table: string, rowId: string) =>
        rowId === existing
          ? { _id: existing, _creationTime: 1_758_400_000_000.015_625, title: "wire" }
          : undefined,
      version: { read: async () => 1 },
      page: { read: async () => ({ docs: [], cursor: null }) },
      count: { read: async () => 0 },
    },
    merge: emptyMergeStorage(),
    id: idStorage(new Map()),
  };
}

test("an id mapping carries whole-millisecond stamps whatever the clock reads", async () => {
  const staged = new Staged();
  const writer = new Writer(fractionalStore(), tables(schema), new Ids(), staged);
  await writer.insert("documents", { title: "fresh" });
  await writer.patch("documents", branded("documents", existing), { title: "patched" });
  await writer.delete("documents", branded("documents", existing));

  const { idMappings = [] } = staged.batch();
  expect(idMappings).toHaveLength(2);
  for (const mapping of idMappings) {
    expect(Number.isInteger(mapping.createdTime), `${mapping.mapping} createdTime`).toBe(true);
    expect(Number.isInteger(mapping.updatedTime), `${mapping.mapping} updatedTime`).toBe(true);
  }
});

/**
 * Law: an insert seeds a collaborative text only from a string whose surrogates pair; one that
 * holds a lone surrogate is refused as an invalid argument before anything is staged.
 */
test("an insert's initial text is refused exactly when it holds a lone surrogate", async () => {
  const textSchema = embedded(
    defineSchema({ docs: defineTable({ title: v.string(), body: e.text() }) }),
  ).analysis.storeSchema;
  await hegel.testAsync(async (tc) => {
    const units = tc.draw(
      gs.arrays(gs.sampledFrom([0x61, 0xd800, 0xdc00, 0xd83d, 0xde00]), { maxSize: 5 }),
    );
    const body = String.fromCharCode(...units);
    const writer = new Writer(fractionalStore(), tables(textSchema), new Ids(), new Staged());
    const outcome = await writer.insert("docs", { title: "t", body }).then(
      () => undefined,
      (error: unknown) => error,
    );
    const refused =
      outcome instanceof Error && outcome.message.includes("initial text is not valid Unicode");
    expect(refused, JSON.stringify(units)).toBe(!Value.wellFormed(body));
  }, settings(60));
});
