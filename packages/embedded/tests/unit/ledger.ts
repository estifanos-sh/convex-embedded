import { describe, expect, test } from "vitest";

import { Ledger } from "../../src/component/ledger";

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
