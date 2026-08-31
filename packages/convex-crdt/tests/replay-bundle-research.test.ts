import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  CLOSED_GROUP_CODES,
  deriveResearchIdentityKey,
  deriveResearchOuterOwner,
  parseReplayBundleResearchFixture,
  ReplayBundleResearchSubject,
  type ReplayBundleResearchCase,
} from "./support/replay-bundle-research.js";

const fixtureUrl = new URL(
  "../../../protocol/crdt/v1/research/replay-bundle.json",
  import.meta.url,
);
const rawFixture = JSON.parse(readFileSync(fixtureUrl, "utf8")) as unknown;
const fixture = parseReplayBundleResearchFixture(rawFixture);
const manifest = JSON.parse(
  readFileSync(new URL("../../../protocol/crdt/v1/manifest.json", import.meta.url), "utf8"),
) as unknown;

function runResearchCase(testCase: ReplayBundleResearchCase): void {
  let subject = new ReplayBundleResearchSubject(testCase.initial);
  for (const step of testCase.steps) {
    switch (step.type) {
      case "attempt":
        expect(subject.attempt(step.bundle, step.authTokenIdentifier)).toEqual(step.expected);
        break;
      case "acknowledgeSettlement":
        expect(subject.acknowledgeSettlement(step.bundle)).toBe(step.expected);
        break;
      case "removeSettlement":
        expect(subject.removeSettlement(step.bundle)).toBe(step.expected);
        break;
      case "startCurrentRemoval":
        expect(subject.startCurrentRemoval(step.lineage)).toEqual(step.expected);
        break;
      case "removeCurrentPage":
        expect(subject.removeCurrentPage(step.lineage, step.limit)).toEqual(step.expected);
        break;
      case "removeSuperseded":
        expect(subject.removeSuperseded(step.lineage, step.customState)).toEqual(step.expected);
        break;
      case "state":
        expect(subject.state()).toEqual(step.expected);
        break;
      case "reopen":
        subject = subject.reopen();
        break;
    }
  }
}

describe("quarantined non-normative replay-bundle research model", () => {
  it("is explicitly excluded from normative gate evidence", () => {
    expect(fixture.status).toBe("non-normative-quarantined");
    expect(fixture.format).toBe("convex-crdt-replay-bundle-research/v3");
    expect(JSON.stringify(manifest)).not.toContain("research/replay-bundle");
  });

  it("uses exactly the ratified hosted group-code union", () => {
    expect(CLOSED_GROUP_CODES).toEqual([
      "identityConflict",
      "staleEpoch",
      "limitExceeded",
      "dependencyCycle",
      "dependencyRejected",
      "dependencyExcluded",
      "invalidGroup",
      "bundleRejected",
    ]);
  });

  it("derives hosted identity annotations from authenticated fixture input", () => {
    const tokenIdentifier = "https://issuer.example|user:alpha";
    expect(deriveResearchIdentityKey(tokenIdentifier)).toBe(
      "ik1_12c05c77209174fa9b4c560a2bdce9ffef4ad614d5f230b0b33b681310d80d9b",
    );
    expect(deriveResearchOuterOwner(tokenIdentifier, "replay:alpha")).toBe(
      "oo1_dbd14f0d0532e825a5fafe5ff0f18cbbb8f02890e4b217fe258f7d5145b58892",
    );
  });

  for (const testCase of fixture.cases) {
    it(testCase.name, () => runResearchCase(testCase));
  }

  it("mutant: internal same-lineage dependency cannot run before its bundle parent", () => {
    const testCase = structuredClone(
      fixture.cases.find((item) => item.name.startsWith("same-lineage internal dependency"))!,
    );
    const bundle = testCase.initial.bundles[0]!;
    bundle.handler.reached.reverse();
    const subject = new ReplayBundleResearchSubject(testCase.initial);
    expect(subject.attempt(bundle.id)).toEqual({
      status: "rejected",
      scope: "bundle",
      code: "invalidGroup",
      cause: "internalOrderMismatch",
      memberOutcomes: [
        {
          member: { lineage: "body", groupId: "parent" },
          outcome: "rejected",
          code: "bundleRejected",
          source: "outerClaim",
        },
        {
          member: { lineage: "body", groupId: "child" },
          outcome: "rejected",
          code: "invalidGroup",
          source: "createdGroup",
        },
      ],
    });
    expect(subject.state()).toMatchObject({ groupRows: 1, actorRows: 1, ordinaryEffects: 0 });
  });

  it("mutant: rejected same-lineage external receipt reproduces dependency rejection", () => {
    const testCase = structuredClone(
      fixture.cases.find((item) => item.name.startsWith("present same-lineage external"))!,
    );
    const receipt = testCase.initial.receipts[0]!;
    receipt.outcome = "rejected";
    receipt.code = "invalidGroup";
    const subject = new ReplayBundleResearchSubject(testCase.initial);
    expect(subject.attempt(testCase.initial.bundles[0]!.id)).toEqual({
      status: "rejected",
      scope: "bundle",
      code: "dependencyRejected",
      memberOutcomes: [
        {
          member: { lineage: "body", groupId: "child" },
          outcome: "rejected",
          code: "dependencyRejected",
          source: "createdGroup",
        },
      ],
    });
    expect(subject.state()).toMatchObject({ groupRows: 2, actorRows: 2, ordinaryEffects: 0 });
  });

  it("mutant: an existing applied row cannot be relabeled as a rejected outer claim", () => {
    const testCase = fixture.cases.find((item) =>
      item.name.startsWith("existing applied member stays applied"),
    )!;
    const subject = new ReplayBundleResearchSubject(testCase.initial);
    const actual = subject.attempt(testCase.initial.bundles[0]!.id);
    if (actual.status !== "rejected") throw new Error("fixture outcome");
    expect(actual.memberOutcomes[0]).toEqual({
      member: { lineage: "body", groupId: "prior" },
      outcome: "applied",
      source: "existingGroup",
    });
    const relabeled = structuredClone(actual);
    relabeled.memberOutcomes[0] = {
      member: { lineage: "body", groupId: "prior" },
      outcome: "rejected",
      code: "bundleRejected",
      source: "outerClaim",
    };
    const expectedStep = testCase.steps[0]!;
    if (expectedStep.type !== "attempt") throw new Error("fixture step");
    expect(relabeled).not.toEqual(expectedStep.expected);
  });

  it("mutation: semantic failure cannot be forged for an exact applied member", () => {
    const testCase = structuredClone(
      fixture.cases.find((item) => item.name.startsWith("existing applied member"))!,
    );
    const bundle = testCase.initial.bundles[0]!;
    bundle.handler.reached = [{ lineage: "body", groupId: "prior" }];
    bundle.handler.failing = { lineage: "body", groupId: "prior" };
    const subject = new ReplayBundleResearchSubject(testCase.initial);
    expect(() => subject.attempt(bundle.id)).toThrow(/cannot semantically fail an exact applied/);
    expect(subject.state()).toMatchObject({ settlements: 0, groupRows: 1, actorRows: 1 });
  });

  it("mutation: an opaque fixture fingerprint cannot hide changed receipt identity fields", () => {
    const testCase = structuredClone(
      fixture.cases.find((item) => item.name.startsWith("existing applied member"))!,
    );
    const bundle = testCase.initial.bundles[0]!;
    bundle.members[0]!.actorId = "a1_00000000000000000000000000000009";
    const subject = new ReplayBundleResearchSubject(testCase.initial);
    const outcome = subject.attempt(bundle.id);
    expect(outcome).toMatchObject({
      status: "rejected",
      code: "identityConflict",
      memberOutcomes: [
        {
          member: { lineage: "body", groupId: "prior" },
          outcome: "rejected",
          code: "identityConflict",
          source: "outerClaim",
        },
        {
          member: { lineage: "body", groupId: "failing" },
          outcome: "rejected",
          code: "bundleRejected",
          source: "outerClaim",
        },
      ],
    });
    expect(subject.state()).toMatchObject({ groupRows: 1, actorRows: 1, ordinaryEffects: 0 });
  });

  it("resolves only a matching provisional insert to its exact final lineage", () => {
    const resolved = fixture.cases.find((item) =>
      item.name.startsWith("provisional insert resolves"),
    )!;
    const subject = new ReplayBundleResearchSubject(resolved.initial);
    expect(subject.resolvedLineage("draft")).toBeNull();
    expect(subject.attempt(resolved.initial.bundles[0]!.id)).toMatchObject({ status: "applied" });
    expect(subject.resolvedLineage("draft")).toBe("final:notes/row-1/body");

    const orphan = fixture.cases.find((item) =>
      item.name.startsWith("provisional CRDT without matching insert"),
    )!;
    const orphanSubject = new ReplayBundleResearchSubject(orphan.initial);
    expect(orphanSubject.attempt(orphan.initial.bundles[0]!.id)).toMatchObject({
      status: "rejected",
    });
    expect(orphanSubject.resolvedLineage("draft")).toBeNull();
  });

  it("composite research keys cannot collide through delimiter-bearing fixture labels", () => {
    const testCase = structuredClone(
      fixture.cases.find((item) => item.name.startsWith("composite member keys"))!,
    );
    const [left, right] = testCase.initial.lineages;
    const bundle = testCase.initial.bundles[0]!;
    left!.id = "a";
    right!.id = "a\0shared";
    bundle.members[0]!.lineage = "a";
    bundle.members[0]!.groupId = "shared\0x";
    bundle.members[1]!.lineage = "a\0shared";
    bundle.members[1]!.groupId = "x";
    bundle.handler.reached = bundle.members.map(({ lineage, groupId }) => ({ lineage, groupId }));
    const subject = new ReplayBundleResearchSubject(testCase.initial);
    expect(subject.attempt(bundle.id)).toEqual({
      status: "applied",
      order: [
        { lineage: "a", groupId: "shared\0x" },
        { lineage: "a\0shared", groupId: "x" },
      ],
    });
    expect(subject.state()).toMatchObject({ groupRows: 2, actorRows: 2 });
  });

  it("mutation: rejects caller-shaped hosted identity fields", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { initial: { bundles: Record<string, unknown>[] } }[];
    };
    invalid.cases[0]!.initial.bundles[0]!.identityKey = "ik1_claimed";
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(/identityKey is not allowed/);
    delete invalid.cases[0]!.initial.bundles[0]!.identityKey;
    invalid.cases[0]!.initial.bundles[0]!.outerOwner = "oo1_claimed";
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(/outerOwner is not allowed/);
  });

  it("mutation: rejects invented persisted group codes", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { initial: { bundles: { handler: Record<string, unknown> }[] } }[];
    };
    invalid.cases[0]!.initial.bundles[0]!.handler = {
      reached: [{ lineage: "draft", groupId: "root" }],
      outcome: "semanticFailure",
      failing: { lineage: "draft", groupId: "root" },
      code: "crossLineageDependency",
    };
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(
      /must be one of identityConflict/,
    );
  });

  it("mutation: rejects readable provisional derivations instead of a pf1 vector identity", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { initial: { lineages: Record<string, unknown>[] } }[];
    };
    invalid.cases[0]!.initial.lineages[0]!.key = "insert/v1|p6:user:1";
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(/canonical lineage key/);
  });

  it("mutation: rejects a provisional resolution target that is not final-addressed", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { initial: { lineages: Record<string, unknown>[] } }[];
    };
    invalid.cases[0]!.initial.lineages[0]!.finalKey = "pf1_not-a-final-lineage";
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(/final-addressed lineage key/);
  });

  it("mutation: rejects an applied receipt carrying a rejection code", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { name: string; initial: { receipts: Record<string, unknown>[] } }[];
    };
    const receiptCase = invalid.cases.find((item) => item.initial.receipts.length > 0)!;
    const source = structuredClone(
      (receiptCase.initial.receipts[0] ?? {}) as Record<string, unknown>,
    );
    source.outcome = "applied";
    source.code = "invalidGroup";
    invalid.cases[0]!.initial.receipts.push(source);
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(
      /code must exist exactly for a rejected receipt/,
    );
  });

  it("mutation: rejects duplicate receipt rows and conflicting initial actor bindings", () => {
    const duplicate = structuredClone(rawFixture) as {
      cases: {
        name: string;
        initial: { receipts: Record<string, unknown>[] };
      }[];
    };
    const testCase = duplicate.cases.find((item) => item.name.startsWith("present same-lineage"))!;
    testCase.initial.receipts.push(structuredClone(testCase.initial.receipts[0]!));
    expect(() => parseReplayBundleResearchFixture(duplicate)).toThrow(/duplicate/);

    const conflict = structuredClone(rawFixture) as typeof duplicate;
    const conflictCase = conflict.cases.find((item) =>
      item.name.startsWith("present same-lineage"),
    )!;
    const second = structuredClone(conflictCase.initial.receipts[0]!);
    second.groupId = "other";
    second.ownerTokenIdentifier = "https://issuer.example|user:beta";
    conflictCase.initial.receipts.push(second);
    expect(() => parseReplayBundleResearchFixture(conflict)).toThrow(
      /conflicting immutable actor binding/,
    );
  });

  it("mutation: rejected duplicates require a code and applied duplicates forbid one", () => {
    const invalidApplied = structuredClone(rawFixture) as {
      cases: { name: string; steps: Record<string, any>[] }[];
    };
    const removal = invalidApplied.cases.find((item) =>
      item.name.startsWith("current removal tombstone"),
    )!;
    const appliedDuplicate = removal.steps.find(
      (step) => step.type === "attempt" && step.expected?.status === "duplicate",
    )!;
    appliedDuplicate.expected.code = "invalidGroup";
    expect(() => parseReplayBundleResearchFixture(invalidApplied)).toThrow(
      /code must exist exactly for a rejected duplicate/,
    );

    const invalidRejected = structuredClone(rawFixture) as typeof invalidApplied;
    const rejected = invalidRejected.cases.find((item) =>
      item.name.startsWith("uncached exact rejected"),
    )!;
    rejected.steps[0]!.expected = { status: "duplicate", settlement: "rejected" };
    expect(() => parseReplayBundleResearchFixture(invalidRejected)).toThrow(
      /code must exist exactly for a rejected duplicate/,
    );
  });

  it("mutation: rejects bare handler group ids instead of composite member keys", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { initial: { bundles: { handler: Record<string, unknown> }[] } }[];
    };
    invalid.cases[0]!.initial.bundles[0]!.handler.reached = ["root"];
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(/must be an object/);
  });

  it("mutation: rejects handler reachability after its semantic failure", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: {
        name: string;
        initial: { bundles: { handler: { reached: Record<string, unknown>[] } }[] };
      }[];
    };
    const testCase = invalid.cases.find((item) =>
      item.name.startsWith("semantic failure creates rows"),
    )!;
    testCase.initial.bundles[0]!.handler.reached.push({
      lineage: "body",
      groupId: "later",
    });
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(
      /failing member must be the last reached member/,
    );
  });

  it("mutation: rejects a mismatched provisional insert derivation", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { initial: { bundles: { inserts: Record<string, unknown>[] }[] } }[];
    };
    invalid.cases[0]!.initial.bundles[0]!.inserts[0]!.field = "title";
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(
      /does not derive its provisional lineage/,
    );
  });

  it("mutation: rejects zero-sized removal pages", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { name: string; steps: Record<string, unknown>[] }[];
    };
    const removalCase = invalid.cases.find((item) =>
      item.name.startsWith("current removal tombstone"),
    )!;
    const removal = removalCase.steps.find((step) => step.type === "removeCurrentPage")!;
    removal.limit = 0;
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(/limit must be positive/);
  });

  it("strict decoding rejects fields outside a selected step", () => {
    const invalid = structuredClone(rawFixture) as {
      cases: { steps: Record<string, unknown>[] }[];
    };
    invalid.cases[0]!.steps[0]!.extra = true;
    expect(() => parseReplayBundleResearchFixture(invalid)).toThrow(/extra is not allowed/);
  });
});
