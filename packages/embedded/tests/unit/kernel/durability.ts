import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

import { describe, expect, it } from "vitest";

import {
  decodeGroup,
  deriveMetrics,
  executeTransaction,
  type Bundle,
  type Initial,
  type Limits,
} from "../../../src/kernel/durability.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/durability.json", import.meta.url),
    "utf8",
  ),
) as {
  fixtureLimits: Limits;
  lineages: { label: string; kind: string; table?: string; hostedRowId?: string; field?: string }[];
  transactionCases: {
    name: string;
    initial: Initial;
    authenticatedAs: string;
    bundle: Bundle;
    expected: { outcome: string; metrics: unknown; state: unknown };
  }[];
};

const frame = (text: string): Buffer => {
  const utf8 = Buffer.from(text, "utf8");
  const length = Buffer.alloc(4);
  length.writeUInt32BE(utf8.length);
  return Buffer.concat([length, utf8]);
};

const lineageKeyHex = (label: string): string => {
  const lineage = corpus.lineages.find((each) => each.label === label)!;
  const body = Buffer.concat([
    frame(lineage.table ?? ""),
    frame(lineage.hostedRowId ?? ""),
    frame(lineage.field ?? ""),
  ]);
  const bodyLength = Buffer.alloc(4);
  bodyLength.writeUInt32BE(body.length);
  return createHash("sha256")
    .update(Buffer.from("convex-crdt/field-lineage-key/v1\0", "utf8"))
    .update(Buffer.from([0]))
    .update(bodyLength)
    .update(body)
    .digest("hex");
};

describe("one outer transaction carrying CRDT members", () => {
  for (const scenario of corpus.transactionCases) {
    it(scenario.name, () => {
      const result = executeTransaction(
        scenario,
        corpus.fixtureLimits,
        lineageKeyHex(scenario.bundle.lineage),
      );
      expect(result.outcome, scenario.name).toBe(scenario.expected.outcome);
      expect(result.metrics, scenario.name).toEqual(scenario.expected.metrics);
      expect(result.state, scenario.name).toEqual(scenario.expected.state);
    });
  }

  it("stores no group body on the deployment, in any outcome", () => {
    // The local outbox is the sole durable owner of authored bytes until a terminal receipt lands.
    for (const scenario of corpus.transactionCases) {
      const result = executeTransaction(
        scenario,
        corpus.fixtureLimits,
        lineageKeyHex(scenario.bundle.lineage),
      );
      expect(result.state.bodyRows, scenario.name).toBe(0);
    }
  });

  it("settles exactly the attempts that reached a verdict", () => {
    // A nonterminal failure earns no settlement, because the client must be free to try again and
    // a settlement would make the retry a duplicate. Everything else — applied or refused — settles.
    for (const scenario of corpus.transactionCases) {
      const nonterminal = scenario.expected.outcome.startsWith("nonterminal");
      const settled = (scenario.expected.state as { outerSettlements: number }).outerSettlements;
      expect(settled === 0, scenario.name).toBe(
        nonterminal || scenario.expected.outcome === "rejectedStaleEpochNonpersisted",
      );
    }
  });
});

describe("metering a bundle before it is published", () => {
  it("counts a container per lineage, epoch and address", () => {
    const scenario = corpus.transactionCases.find((each) =>
      each.name.startsWith("distinct-container aggregate at"),
    )!;
    const metrics = deriveMetrics(scenario.bundle, lineageKeyHex(scenario.bundle.lineage));
    expect(metrics).toEqual(scenario.expected.metrics);
    // Four members each creating one container address four containers: a container's identity is
    // the group and ordinal that made it, so two groups creating the same kind still address two.
    expect(metrics.distinctContainers).toBe(scenario.bundle.members.length);
  });

  it("refuses on the container count while the other two bounds still hold", () => {
    const over = corpus.transactionCases.find((each) =>
      each.name.startsWith("distinct-container aggregate limit"),
    )!;
    const metrics = over.expected.metrics as {
      members: number;
      bodyBytes: number;
      distinctContainers: number;
    };
    // Only the container bound is exceeded, so this case proves that bound is checked at all rather
    // than riding on the member or byte count.
    expect(metrics.members).toBeLessThanOrEqual(corpus.fixtureLimits.membersPerBundle);
    expect(metrics.bodyBytes).toBeLessThanOrEqual(corpus.fixtureLimits.bodyBytesPerBundle);
    expect(metrics.distinctContainers).toBeGreaterThan(
      corpus.fixtureLimits.distinctContainersPerBundle,
    );
  });

  it("consults each of the three bounds independently", () => {
    // The corpus only ever crosses the container bound — at this member size the byte bound binds
    // before the member bound can, so neither of the other two is witnessed by any case. Tightening
    // one bound at a time isolates it against the same bundle.
    const scenario = corpus.transactionCases.find((each) => each.name.startsWith("success"))!;
    const key = lineageKeyHex(scenario.bundle.lineage);
    const metrics = deriveMetrics(scenario.bundle, key);
    const at = executeTransaction(scenario, corpus.fixtureLimits, key);
    expect(at.outcome).toBe("applied");

    for (const tightened of [
      { ...corpus.fixtureLimits, membersPerBundle: metrics.members - 1 },
      { ...corpus.fixtureLimits, bodyBytesPerBundle: metrics.bodyBytes - 1 },
      { ...corpus.fixtureLimits, distinctContainersPerBundle: metrics.distinctContainers - 1 },
    ]) {
      const result = executeTransaction(scenario, tightened, key);
      expect(result.outcome).toBe("rejectedLimitExceeded");
      // Refused whole: nothing of an over-limit bundle is published, not even the alias it carried.
      expect(result.state.groups).toBe(0);
      expect(result.state.aliases).toBe(0);
      expect(result.state.ordinaryWrites).toBe(0);
    }

    // Each bound is exact rather than off by one: metering exactly at the limit still publishes.
    for (const exact of [
      { ...corpus.fixtureLimits, membersPerBundle: metrics.members },
      { ...corpus.fixtureLimits, bodyBytesPerBundle: metrics.bodyBytes },
      { ...corpus.fixtureLimits, distinctContainersPerBundle: metrics.distinctContainers },
    ]) {
      expect(executeTransaction(scenario, exact, key).outcome).toBe("applied");
    }
  });

  it("decodes each group to exhaustion rather than metering unvalidated bytes", () => {
    const good = corpus.transactionCases[0]!.bundle.members[0]!.fullHex;
    expect(decodeGroup(good).frameBytes * 2).toBe(good.length);
    // A trailing byte, an unknown operation tag, and a declared length that disagrees with the
    // frame each refuse — none may contribute to a total.
    expect(() => decodeGroup(`${good}00`)).toThrow();
    expect(() => decodeGroup(`${good.slice(0, -4)}0900`)).toThrow();
    expect(() => decodeGroup(`${good.slice(0, 10)}ffffffff${good.slice(18)}`)).toThrow();
  });

  it("meters the whole frame, not the body after the prelude", () => {
    const scenario = corpus.transactionCases[0]!;
    const metrics = deriveMetrics(scenario.bundle, lineageKeyHex(scenario.bundle.lineage));
    const frames = scenario.bundle.members.reduce(
      (total, member) => total + member.fullHex.length / 2,
      0,
    );
    expect(metrics.bodyBytes).toBe(frames);
  });
});
