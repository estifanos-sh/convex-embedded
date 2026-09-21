import { describe, expect, test } from "vitest";

import { Ledger } from "../../src/component/ledger";
import { namespaceBatch, namespaceStore } from "../../src/runtime/components";
import { NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { ScheduledJob, WriteBatch } from "../../src/storage/types";
import { sketch } from "../testkit/native";

const schedule: ScheduledJob = {
  jobId: "job_1",
  kind: "mutation",
  name: "documents:notify",
  args: "{}",
  dueTime: 100,
  createdTime: 50,
  updatedTime: 50,
  state: "pending",
};

const batch: WriteBatch = {
  docWrites: [{ table: "documents", id: "documents:1", data: {}, cols: {}, creationTime: 1 }],
  deletes: [],
  schedules: [schedule],
};

describe("namespaceBatch", () => {
  test("carries schedules through a namespaced instance while mapping row tables", () => {
    const namespaced = namespaceBatch("embedded", batch);
    expect(namespaced.docWrites[0]!.table).toBe("__e_documents");
    expect(namespaced.schedules).toEqual([schedule]);
  });

  test("returns the batch unchanged for the root instance", () => {
    expect(namespaceBatch("", batch).schedules).toEqual([schedule]);
  });
});

describe("namespaceStore", () => {
  test("a component scope still reaches the whole-store methods the class holds on its prototype", async () => {
    const committed: unknown[] = [];
    const reads: string[] = [];
    const adapter = new Store(
      new NativeStore(
        sketch({
          commit: (namespaced) => {
            committed.push(namespaced);
            return Promise.resolve({ changedTables: [], changes: [], commitSeq: 1 });
          },
          doc: () => ({
            read: (table) => {
              reads.push(table);
              return Promise.resolve(null);
            },
          }),
        }),
      ),
    );

    const scoped = namespaceStore(adapter, "embedded");
    await scoped.doc.read("documents", "documents|1");
    const result = await scoped.commit(namespaceBatch("embedded", batch));

    expect(reads).toEqual(["__e_documents"]);
    expect(result.commitSeq).toBe(1);
    expect(committed).toHaveLength(1);
  });
});

describe("settlement retention", () => {
  test("requires the matching replica watermark without a hosted bypass", () => {
    expect(Ledger.reclaimable({ replicaId: "hosted", commitSeq: 3n }, undefined)).toBe(false);
    expect(
      Ledger.reclaimable(
        { replicaId: "replica-a", commitSeq: 3n },
        { replicaId: "replica-b", consumedSeq: 9n },
      ),
    ).toBe(false);
    expect(
      Ledger.reclaimable(
        { replicaId: "replica-a", commitSeq: 3n },
        { replicaId: "replica-a", consumedSeq: 3n },
      ),
    ).toBe(true);
  });
});
