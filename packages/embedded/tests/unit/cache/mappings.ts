import { expect, test } from "vitest";

import { ReadAuthority, Retained } from "../../../src/runtime/cache";
import { mapped } from "../../../src/runtime/database";
import type { IdMapping, RuntimeStorageReader, StoredDoc } from "../../../src/storage/types";
import { localIdForKey } from "../../testkit/id";
import { entry } from "../../testkit/result";
import { emptyMergeStorage, hostedMapping } from "../../testkit/storage";

/**
 * Serving a retained result, and resolving a hosted id to its local row, cost the mappings of the
 * rows they name, not every mapping the table holds: with 1x and 10x mapped rows in the table, a
 * result of three rows reads the same number of mappings.
 */

const ROWS = 3;

function mapping(index: number): IdMapping {
  return {
    table: "messages",
    localId: localIdForKey("messages", `m${index}`),
    mapping: "mapped",
    convexId: `hosted${index}`,
    createdTime: index + 1,
    updatedTime: index + 1,
  };
}

async function read(held: number): Promise<{ served: number; resolved: number }> {
  const mappings = Array.from({ length: held }, (_, index) => mapping(index));
  const docs = new Map<string, StoredDoc>(
    mappings.map((row, index) => [row.localId, { _id: row.localId, _creationTime: index + 1 }]),
  );
  let delivered = 0;
  const store: RuntimeStorageReader = {
    doc: {
      read: (_table: string, id: string) => Promise.resolve(docs.get(id)),
      version: { read: () => Promise.resolve(1) },
      page: { read: () => Promise.resolve({ cursor: null, docs: [] }) },
      count: { read: () => Promise.resolve(null) },
      base: { read: (_table: string, id: string) => Promise.resolve(docs.get(id)) },
    },
    merge: emptyMergeStorage(),
    id: {
      write: () => Promise.resolve(),
      read: (table: string, localId: string) => {
        const found = mappings.find((row) => row.table === table && row.localId === localId);
        if (found !== undefined) delivered += 1;
        return Promise.resolve(found);
      },
      hosted: {
        read: (table: string, convexId: string) => {
          const found = hostedMapping(mappings, table, convexId);
          if (found !== undefined) delivered += 1;
          return Promise.resolve(found);
        },
      },
      page: {
        read: (table: string) => {
          const found = mappings.filter((row) => row.table === table);
          delivered += found.length;
          return Promise.resolve(found);
        },
      },
    },
  };
  const named = Array.from({ length: ROWS }, (_, index) => index * 7);
  const retained = new Retained(
    entry(
      "k",
      "messages:list",
      named.map(() => null),
      named.map((at, index) => ({ path: `/${index}`, table: "messages", rowId: `hosted${at}` })),
    ),
    store,
  );
  await retained.reconstruct({ tables: ["messages"] });
  await retained.stands(
    new ReadAuthority(),
    new Set(named.map((at) => mapping(at).localId)),
    new Map(),
  );
  const served = delivered;
  delivered = 0;
  expect(await mapped(store, "messages", "hosted14")).toBe(localIdForKey("messages", "m14"));
  return { served, resolved: delivered };
}

test("a served result and a hosted id read the mappings they name, at 1x and 10x mapped rows", async () => {
  const small = await read(100);
  const large = await read(1_000);
  expect(large.served).toBe(small.served);
  expect(large.resolved).toBe(small.resolved);
});
