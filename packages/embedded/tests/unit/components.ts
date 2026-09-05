import { describe, expect, test } from "vitest";

import {
  mutationIdentityMatches,
  mutationReplayMatches,
  mutationReplaySettlement,
} from "../../src/component/compatibility";
import { isAcknowledged } from "../../src/component/settlement";
import { namespaceBatch, namespaceStore } from "../../src/runtime/components";
import { StoreAdapter, type StoreBinding } from "../../src/storage/binding";
import type { ScheduledJob, WriteBatch } from "../../src/storage/types";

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
    const adapter = new StoreAdapter({
      commit: (namespaced: unknown) => {
        committed.push(namespaced);
        return Promise.resolve({ changedTables: [], changes: [], commitSeq: 1 });
      },
      docRead: (table: string) => {
        reads.push(table);
        return Promise.resolve(null);
      },
    } as unknown as StoreBinding);

    const scoped = namespaceStore(adapter, "embedded");
    await scoped.doc.read("documents", "documents|1");
    const result = await scoped.commit(namespaceBatch("embedded", batch));

    expect(reads).toEqual(["__e_documents"]);
    expect(result.commitSeq).toBe(1);
    expect(committed).toHaveLength(1);
  });
});

describe("mutationIdentityMatches", () => {
  const current = {
    fingerprint: "prepared-v2",
    logicalFingerprint: "logical",
    mutationId: "mutation",
    replayId: "replay:replacement",
  };

  test("uses the durable logical fingerprint for modern settlements", () => {
    expect(
      mutationIdentityMatches(
        {
          fingerprint: "prepared-v1",
          logicalFingerprint: "logical",
          replayId: "replay:original",
          outcome: "rejected",
        },
        current,
      ),
    ).toBe(true);
    expect(
      mutationIdentityMatches(
        {
          fingerprint: current.fingerprint,
          logicalFingerprint: "different",
          replayId: "replay:original",
          outcome: "rejected",
        },
        current,
      ),
    ).toBe(false);
  });
});

describe("mutationReplayMatches", () => {
  const current = {
    fingerprint: "prepared-v2",
    logicalFingerprint: "logical",
    mutationId: "mutation",
    replayId: "mutation",
  };

  test("accepts a re-prepared applied mutation with the same durable identity", () => {
    expect(
      mutationReplayMatches(
        {
          fingerprint: "prepared-v1",
          logicalFingerprint: current.logicalFingerprint,
          replayId: current.replayId,
          outcome: "applied",
        },
        current,
      ),
    ).toBe(true);
  });

  test("still rejects a different logical mutation and non-applied re-preparation", () => {
    expect(
      mutationReplayMatches(
        {
          fingerprint: "prepared-v1",
          logicalFingerprint: "different",
          replayId: current.replayId,
          outcome: "applied",
        },
        current,
      ),
    ).toBe(false);
    expect(
      mutationReplayMatches(
        {
          fingerprint: "prepared-v1",
          logicalFingerprint: current.logicalFingerprint,
          replayId: current.replayId,
          outcome: "conflict",
        },
        current,
      ),
    ).toBe(false);
  });
});

describe("mutationReplaySettlement", () => {
  const current = [
    {
      effectId: "effect:1",
      table: "documents",
      rowId: "documents|local",
      field: "body",
      kind: "text" as const,
      hash: "hash:1",
    },
  ];
  const settlement = {
    mutationId: "mutation",
    outcome: "applied" as const,
    crdt: [
      {
        effectId: "effect:1",
        table: "documents",
        rowId: "j57hosted",
        field: "body",
        kind: "text" as const,
        hash: "hash:1",
        cursor: "00000000000000000001:effect:1",
      },
    ],
  };

  test("rebinds a cached applied acknowledgement to the current prepared row", () => {
    expect(mutationReplaySettlement(settlement, current).crdt[0]?.rowId).toBe("documents|local");
  });

  test("keeps the committed append cursor when rebinding a replay acknowledgement", () => {
    expect(mutationReplaySettlement(settlement, current).crdt[0]).toMatchObject({
      rowId: "documents|local",
      cursor: "00000000000000000001:effect:1",
    });
  });

  test("does not rewrite an acknowledgement with a different CRDT identity", () => {
    expect(
      mutationReplaySettlement(
        { ...settlement, crdt: [{ ...settlement.crdt[0]!, hash: "different" }] },
        current,
      ),
    ).toEqual({
      ...settlement,
      crdt: [{ ...settlement.crdt[0]!, hash: "different" }],
    });
  });

  test("does not rewrite an acknowledgement at a different field address", () => {
    expect(mutationReplaySettlement(settlement, [{ ...current[0]!, field: "summary" }])).toEqual(
      settlement,
    );
  });

  test("does not rewrite an acknowledgement with a different CRDT kind", () => {
    expect(
      mutationReplaySettlement(settlement, [{ ...current[0]!, kind: "loro" as const }]),
    ).toEqual(settlement);
  });

  test("does not rewrite non-applied settlements", () => {
    expect(mutationReplaySettlement({ ...settlement, outcome: "conflict" }, current)).toEqual({
      ...settlement,
      outcome: "conflict",
    });
  });
});

describe("settlement acknowledgement", () => {
  test("uses an exact acknowledged row", () => {
    expect(
      isAcknowledged({ clientId: "device", acknowledgedAt: undefined }, { retired: false }),
    ).toBe(false);
    expect(isAcknowledged({ clientId: "device", acknowledgedAt: 1n }, { retired: false })).toBe(
      true,
    );
  });
});
