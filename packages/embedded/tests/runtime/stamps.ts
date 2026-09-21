import { emptyMergeStorage, idStorage } from "../testkit/storage";
import { expect, test } from "vitest";

import { tables, Writer } from "../../src/runtime/database";
import { Staged } from "../../src/runtime/transaction";
import { Ids } from "../../src/runtime/doc";
import type { RuntimeStorageWriter, StoreSchema } from "../../src/storage/types";
import { branded } from "../testkit/id";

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
    key: { page: { read: async () => ({ ids: [], creationTimes: [], cursor: null }) } },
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
