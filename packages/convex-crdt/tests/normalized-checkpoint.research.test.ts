import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { parseScenario, type Scenario } from "../src/conformance.js";

import {
  correctedLateGroup,
  canonicalResearchOutputs,
  decodeAdversarialFixture,
  decodeCheckpoint,
  decodeFixture,
  emptyResearchRoots,
  findGroup,
  lateInvalidGroup,
  NormalizedSubject,
  prefixNormalized,
  prefixOracle,
  researchGroupFingerprint,
  SourceLookupMutant,
  SourceBodyOracle,
  VisibleJsonSnapshotMutant,
} from "./support/normalized-checkpoint.js";

const rawFixture = JSON.parse(
  readFileSync(
    new URL(
      "../../../protocol/crdt/v1/maintenance/checkpoint-normalized-source-free.json",
      import.meta.url,
    ),
    "utf8",
  ),
) as unknown;
const fixture = decodeFixture(rawFixture);
const adversarial = decodeAdversarialFixture(
  JSON.parse(
    readFileSync(
      new URL(
        "../../../protocol/crdt/v1/maintenance/checkpoint-normalized-adversarial.json",
        import.meta.url,
      ),
      "utf8",
    ),
  ) as unknown,
);
const canonicalVector = JSON.parse(
  readFileSync(
    new URL(
      "../../../protocol/crdt/v1/maintenance/checkpoint-normalized-canonical-output.json",
      import.meta.url,
    ),
    "utf8",
  ),
) as unknown;

function scenarioGroup(scenario: typeof fixture.scenario, id: string) {
  const group = scenario.groups.find((candidate) => candidate.id === id);
  if (group === undefined) throw new Error(`unknown adversarial group ${id}`);
  return structuredClone(group);
}

function textScenario(path: string): Scenario {
  return parseScenario(
    JSON.parse(readFileSync(new URL(`../../../protocol/crdt/v1/${path}`, import.meta.url), "utf8")),
  );
}

function normalizedAfter(
  scenario: Scenario,
  delivery: readonly string[],
  checkpointAfter = delivery.length,
): NormalizedSubject {
  let subject = NormalizedSubject.empty(scenario, emptyResearchRoots(), `text:${scenario.name}`);
  for (const [index, id] of delivery.entries()) {
    const group = scenario.groups.find((candidate) => candidate.id === id);
    if (group === undefined) throw new Error(`unknown text group ${id}`);
    expect(subject.deliver(structuredClone(group))).toEqual({ status: "applied" });
    if (index + 1 === checkpointAfter) {
      subject = NormalizedSubject.reopen(
        decodeCheckpoint(JSON.parse(JSON.stringify(subject.checkpoint()))),
      );
    }
  }
  return subject;
}

function adversarialSubjects(scenario: typeof fixture.scenario, delivery: readonly string[]) {
  const roots = emptyResearchRoots();
  const oracle = new SourceBodyOracle(scenario, roots);
  const normalized = NormalizedSubject.empty(scenario, roots, `adversarial:${scenario.name}`);
  for (const id of delivery) {
    const group = scenarioGroup(scenario, id);
    expect(normalized.deliver(group)).toEqual(oracle.deliver(group));
  }
  return { oracle, normalized };
}

function checkpointBytes(subject = prefixNormalized(fixture)): string {
  return JSON.stringify(subject.checkpoint());
}

function digest(value: string): string {
  return createHash("sha256").update(value).digest("hex");
}

function reopenedSubject(): NormalizedSubject {
  const parsed = decodeCheckpoint(JSON.parse(checkpointBytes()));
  return NormalizedSubject.reopen(parsed);
}

function changedGroup(id: string) {
  const group = findGroup(fixture, id);
  const first = group.operations[0];
  if (first?.type !== "registerAssign") throw new Error("identity mutant needs value assignment");
  first.value = { type: "string", value: "changed" };
  return group;
}

describe("non-normative normalized checkpoint research v2", () => {
  it("preserves all four text-mark affinities across a source-free reopen and future suffix", () => {
    const scenario = textScenario("cases/text/marks-affinity.json");
    const delivery = ["seed:1", "alice:1", "bob:1", "carol:1", "alice:2", "alice:3"];
    const reopened = normalizedAfter(scenario, delivery, 2);
    const live = normalizedAfter(scenario, delivery);
    expect(reopened.observe()).toEqual(scenario.expected);
    expect(reopened.observe()).toEqual(live.observe());
    expect(JSON.stringify(reopened.checkpoint())).not.toContain('"operations"');
  });

  it("does not mark a causally-known retracted scalar after source-free reveal", () => {
    const scenario = textScenario("cases/text/marks-concurrent-visibility.json");
    const delivery = [
      "seed:1",
      "bob:1",
      "dave:1",
      "dave:2",
      "alice:1",
      "carol:1",
      "bob:2",
      "dave:3",
    ];
    const reopened = normalizedAfter(scenario, delivery, 5);
    expect(reopened.observe()).toEqual(scenario.expected);
    expect(
      (reopened.observe().body as { marks: { item: string }[] }).marks.map(({ item }) => item),
    ).not.toContain("seed:1:0/1");
    expect(
      (reopened.observe().body as { marks: { item: string }[] }).marks.map(({ item }) => item),
    ).not.toContain("dave:1:0/0");
  });

  it("uses strict fixture decoding and rejects malformed wrapper and root data", () => {
    const extra = structuredClone(rawFixture) as Record<string, unknown>;
    extra.extra = true;
    expect(() => decodeFixture(extra)).toThrow("fixture.extra is not allowed");

    const badSide = structuredClone(rawFixture) as any;
    badSide.roots.anchors[0].side = "near";
    expect(() => decodeFixture(badSide)).toThrow("side is unknown");

    const overflow = structuredClone(rawFixture) as any;
    overflow.roots.replicas[0].epoch = "18446744073709551616";
    expect(() => decodeFixture(overflow)).toThrow("canonical u64");

    const removedHorizon = structuredClone(rawFixture) as any;
    removedHorizon.roots.visibilityHorizons = [];
    expect(() => decodeFixture(removedHorizon)).toThrow("visibilityHorizons is not allowed");

    const badGroup = structuredClone(rawFixture) as any;
    badGroup.scenario.groups[0].operations[0].extra = true;
    expect(() => decodeFixture(badGroup)).toThrow("extra is not allowed");
  });

  it("normalizes every topological prefix order to identical canonical bytes", () => {
    const checkpoints = fixture.prefixDeliveries.map((delivery) =>
      checkpointBytes(prefixNormalized(fixture, delivery)),
    );
    expect(new Set(checkpoints).size).toBe(1);

    const checkpoint = decodeCheckpoint(JSON.parse(checkpoints[0]!));
    expect(checkpoint.settled.map(({ id }) => id)).toEqual([
      "alice:1",
      "peter:1",
      "seed:1",
      "setup:1",
    ]);
    expect(checkpoints[0]).not.toContain('"operations"');
    expect(checkpoints[0]).not.toContain('\\"operations\\"');
    expect(checkpoints[0]).not.toContain("SOURCE_BODY_SENTINEL_Ω😀");
    expect(checkpoints[0]).not.toContain('"sourceBodies"');
    expect(checkpoint.settled.every(({ fingerprint }) => /^[0-9a-f]{64}$/u.test(fingerprint))).toBe(
      true,
    );
    expect(checkpoint.roots.anchors).toEqual(fixture.roots.anchors);
    expect(checkpoint.roots.revisions).toHaveLength(1);
    expect(checkpoint.roots.revisions[0]).toMatchObject({ id: "rev:prefix", epoch: "1" });
  });

  it("emits machine-readable canonical fingerprints and checkpoint digests", () => {
    const outputs = canonicalResearchOutputs(fixture);
    expect(outputs.find(({ name }) => name === "prefix-0")?.bytes).toBe(
      outputs.find(({ name }) => name === "prefix-1")?.bytes,
    );
    expect(outputs.find(({ name }) => name === "suffix-structural-forward")?.bytes).toBe(
      outputs.find(({ name }) => name === "suffix-structural-reverse")?.bytes,
    );
    const vector = {
      format: "convex-crdt-normalized-checkpoint-canonical-output/v2",
      groupFingerprint: {
        algorithm: "SHA-256",
        framing: "UTF8(convex-crdt/group-fingerprint/v1\\0) || u32be(length) || canonicalGroupJson",
        groups: fixture.prefixDeliveries[0]!.map((id) => ({
          id,
          fingerprint: researchGroupFingerprint(findGroup(fixture, id)),
        })),
      },
      checkpoints: outputs.map(({ name, delivery, bytes }) => ({
        name,
        delivery,
        byteLength: Buffer.byteLength(bytes),
        sha256: digest(bytes),
      })),
    };
    const seedBytes = Buffer.from(JSON.stringify(findGroup(fixture, "seed:1")));
    const length = Buffer.alloc(4);
    length.writeUInt32BE(seedBytes.length);
    const independentFingerprint = createHash("sha256")
      .update(Buffer.from("convex-crdt/group-fingerprint/v1\0"))
      .update(length)
      .update(seedBytes)
      .digest("hex");
    expect(researchGroupFingerprint(findGroup(fixture, "seed:1"))).toBe(independentFingerprint);
    expect(vector).toEqual(canonicalVector);
  });

  for (const suffix of fixture.suffixes) {
    it(`matches the independent source-body oracle for ${suffix.name}`, () => {
      const oracle = prefixOracle(fixture);
      const normalized = reopenedSubject();
      expect(oracle.sourceBodyCount()).toBe(4);

      for (const id of suffix.delivery) {
        const group = findGroup(fixture, id);
        expect(normalized.deliver(group)).toEqual(oracle.deliver(group));
      }

      const expected = oracle.observe();
      expect(normalized.observe()).toEqual(expected);
      expect(expected).toEqual(suffix.expected);
    });
  }

  it("freezes set and map coverage at the older causal author cut", () => {
    const normalized = reopenedSubject();
    expect(normalized.deliver(findGroup(fixture, "carol:1"))).toEqual({ status: "applied" });
    expect(normalized.coverage()).toEqual({ set: [["seed:1:2"]], map: [["seed:1:3"]] });
    expect(normalized.observe()["setup:1:12"]).toEqual({
      kind: "set",
      values: [
        { type: "string", value: "blue" },
        { type: "string", value: "red" },
      ],
    });
    expect(normalized.observe()["setup:1:0"]).toEqual({
      kind: "map",
      entries: [{ key: "theme", value: { type: "string", value: "new" } }],
    });
  });

  it("keeps retracted and losing sequence, text, and tree topology addressable", () => {
    const normalized = reopenedSubject();
    for (const id of ["carol:1", "bob:1", "remover:1", "after:1"]) {
      expect(normalized.deliver(findGroup(fixture, id))).toEqual({ status: "applied" });
    }
    expect(normalized.anchorResolution()).toEqual([
      {
        id: "anchor:sequence",
        kind: "sequence",
        token: "seed:1:5",
        available: true,
        active: false,
      },
      {
        id: "anchor:text",
        kind: "text",
        token: "seed:1:6/1",
        available: true,
        retracted: true,
      },
      {
        id: "anchor:tree",
        kind: "tree",
        token: "seed:1:12",
        available: true,
        active: true,
      },
    ]);
    expect((normalized.observe()["setup:1:2"] as any).text).toContain("Z");
    expect((normalized.observe()["setup:1:6"] as any).elements).toContainEqual({
      id: "after:1:0",
      value: { type: "string", value: "Y" },
    });
    expect(JSON.stringify(normalized.observe()["setup:1:10"])).toContain("after:1:2");
  });

  it("stages a whole group so a late invalid operation publishes nothing", () => {
    const oracle = prefixOracle(fixture);
    const normalized = reopenedSubject();
    const beforeBytes = JSON.stringify(normalized.checkpoint());
    const beforeObservation = normalized.observe();
    const beforeSources = oracle.sourceBodyCount();
    const oracleBefore = oracle.observe();

    const invalid = lateInvalidGroup();
    expect(normalized.deliver(invalid)).toMatchObject({ status: "invalid" });
    expect(oracle.deliver(invalid)).toMatchObject({ status: "invalid" });
    expect(JSON.stringify(normalized.checkpoint())).toBe(beforeBytes);
    expect(normalized.observe()).toEqual(beforeObservation);
    expect(oracle.sourceBodyCount()).toBe(beforeSources);
    expect(oracle.observe()).toEqual(oracleBefore);

    const corrected = correctedLateGroup();
    expect(normalized.deliver(corrected)).toEqual({ status: "applied" });
    expect(oracle.deliver(corrected)).toEqual({ status: "applied" });
    expect(normalized.observe()).toEqual(oracle.observe());
    expect(normalized.deliver(corrected)).toEqual({
      status: "duplicate",
      settlement: "applied",
    });
  });

  it("restores normalized revision roots, accepts restored references, and settles stale work", () => {
    const oracle = prefixOracle(fixture);
    const normalized = reopenedSubject();
    for (const id of fixture.restoreFlow.beforeRestore) {
      expect(normalized.deliver(findGroup(fixture, id))).toEqual(
        oracle.deliver(findGroup(fixture, id)),
      );
    }

    oracle.restore(fixture.restoreFlow.revision, fixture.restoreFlow.nextEpoch);
    normalized.restore(fixture.restoreFlow.revision, fixture.restoreFlow.nextEpoch);
    for (const id of fixture.restoreFlow.afterRestore) {
      expect(normalized.deliver(findGroup(fixture, id))).toEqual(
        oracle.deliver(findGroup(fixture, id)),
      );
    }
    expect(normalized.observe()).toEqual(oracle.observe());
    expect(normalized.observe()).toEqual(fixture.restoreFlow.expected);
    expect(normalized.checkpoint().roots.restoreOrigin).toEqual({
      revision: "rev:prefix",
      contextRoot: normalized.checkpoint().roots.revisions[0]!.contextRoot,
      semanticRoot: normalized.checkpoint().roots.revisions[0]!.semanticRoot,
      maxHeight: "2",
    });

    const stale = findGroup(fixture, fixture.restoreFlow.stale);
    expect(normalized.deliver(stale)).toEqual({ status: "rejected", code: "staleEpoch" });
    expect(oracle.deliver(stale)).toEqual({ status: "rejected", code: "staleEpoch" });
    expect(normalized.deliver(stale)).toEqual({
      status: "duplicate",
      settlement: "rejected",
      code: "staleEpoch",
    });
    const reopened = NormalizedSubject.reopen(
      decodeCheckpoint(JSON.parse(JSON.stringify(normalized.checkpoint()))),
    );
    expect(reopened.deliver(stale)).toEqual({
      status: "duplicate",
      settlement: "rejected",
      code: "staleEpoch",
    });
  });

  it("strictly decodes the source-free checkpoint before reopen", () => {
    const resort = (items: any[]) =>
      items.sort((left, right) =>
        Buffer.compare(Buffer.from(JSON.stringify(left)), Buffer.from(JSON.stringify(right))),
      );
    const raw = JSON.parse(checkpointBytes()) as any;
    raw.values[0].extra = true;
    expect(() => decodeCheckpoint(raw)).toThrow("extra is not allowed");

    const badPriority = JSON.parse(checkpointBytes()) as any;
    badPriority.values[0].priority.ordinal = 65_536;
    expect(() => decodeCheckpoint(badPriority)).toThrow("at most 255");

    const badRoot = JSON.parse(checkpointBytes()) as any;
    badRoot.epoch = "01";
    expect(() => decodeCheckpoint(badRoot)).toThrow("canonical u64");

    const removedHorizon = JSON.parse(checkpointBytes()) as any;
    removedHorizon.roots.visibilityHorizons = [];
    expect(() => decodeCheckpoint(removedHorizon)).toThrow("visibilityHorizons is not allowed");

    const unsorted = JSON.parse(checkpointBytes()) as any;
    unsorted.counts.reverse();
    expect(() => decodeCheckpoint(unsorted)).toThrow("canonically sorted");

    const duplicateSettlement = JSON.parse(checkpointBytes()) as any;
    duplicateSettlement.settled.push({
      ...structuredClone(duplicateSettlement.settled[0]),
      fingerprint: "0".repeat(64),
    });
    resort(duplicateSettlement.settled);
    expect(() => decodeCheckpoint(duplicateSettlement)).toThrow("duplicate semantic key");

    const missingContributor = JSON.parse(checkpointBytes()) as any;
    missingContributor.values[0].contributor = "missing:1";
    resort(missingContributor.values);
    expect(() => decodeCheckpoint(missingContributor)).toThrow("absent or rejected contributor");

    const forgedHeight = JSON.parse(checkpointBytes()) as any;
    forgedHeight.settled.find((item: any) => item.id === "alice:1").height = "9";
    expect(() => decodeCheckpoint(forgedHeight)).toThrow("forged height");

    const overflowHeight = JSON.parse(checkpointBytes()) as any;
    overflowHeight.settled[0].height = "18446744073709551616";
    expect(() => decodeCheckpoint(overflowHeight)).toThrow("canonical u64");

    const incoherentPriority = JSON.parse(checkpointBytes()) as any;
    incoherentPriority.values[0].priority.actorId = "mallory";
    resort(incoherentPriority.values);
    expect(() => decodeCheckpoint(incoherentPriority)).toThrow("incoherent priority");

    const wrongContainerKind = JSON.parse(checkpointBytes()) as any;
    wrongContainerKind.counts[0].containerId = "main";
    resort(wrongContainerKind.counts);
    expect(() => decodeCheckpoint(wrongContainerKind)).toThrow("wrong containerId kind");

    const danglingSequence = JSON.parse(checkpointBytes()) as any;
    danglingSequence.sequenceValues[0].elementId = "ghost:1:0";
    resort(danglingSequence.sequenceValues);
    expect(() => decodeCheckpoint(danglingSequence)).toThrow("lacks its paired placement");

    const danglingText = JSON.parse(checkpointBytes()) as any;
    danglingText.textScalars[0].afterScalarId = "missing:1:0/0";
    resort(danglingText.textScalars);
    expect(() => decodeCheckpoint(danglingText)).toThrow("dangling anchor");

    const danglingRevision = JSON.parse(checkpointBytes()) as any;
    danglingRevision.roots.revisions[0].contextRoot = `cc1_${"f".repeat(64)}`;
    expect(() => decodeCheckpoint(danglingRevision)).toThrow("names unknown context");

    const unsortedAnchors = JSON.parse(checkpointBytes()) as any;
    unsortedAnchors.roots.anchors.reverse();
    expect(() => decodeCheckpoint(unsortedAnchors)).toThrow("unique keys sorted");

    const coverageSubject = reopenedSubject();
    expect(coverageSubject.deliver(findGroup(fixture, "carol:1"))).toEqual({ status: "applied" });
    const danglingCoverage = JSON.parse(JSON.stringify(coverageSubject.checkpoint())) as any;
    danglingCoverage.setRetracts[0].covers = ["missing:1:0"];
    resort(danglingCoverage.setRetracts);
    expect(() => decodeCheckpoint(danglingCoverage)).toThrow("invalid coverage");
  });

  it("bounds runtime admission to strict research group shapes and causal same-containerId refs", () => {
    const subject = reopenedSubject();
    const before = checkpointBytes(subject);

    const malformedId = findGroup(fixture, "carol:1");
    malformedId.operations[0]!.id = "carol:1:99";
    expect(subject.deliver(malformedId)).toMatchObject({ status: "invalid" });

    const crossContainer = findGroup(fixture, "carol:1");
    const insert = crossContainer.operations[2];
    if (insert?.type !== "sequenceInsert") throw new Error("fixture literal");
    insert.afterPositionId = "seed:1:7";
    expect(subject.deliver(crossContainer)).toMatchObject({ status: "invalid" });

    const unknownOperation = findGroup(fixture, "carol:1") as any;
    unknownOperation.operations[0] = {
      type: "futureEscapeHatch",
      id: "carol:1:0",
      containerId: "setup:1:12",
    };
    expect(subject.deliver(unknownOperation)).toMatchObject({ status: "invalid" });
    expect(checkpointBytes(subject)).toBe(before);
  });

  it("checks identity before epoch and retains changed-byte conflicts", () => {
    const subject = reopenedSubject();
    const exact = findGroup(fixture, "seed:1");
    expect(subject.deliver(exact)).toEqual({ status: "duplicate", settlement: "applied" });
    expect(subject.deliver(changedGroup("seed:1"))).toEqual({
      status: "rejected",
      code: "identityConflict",
    });
  });

  it("rejects invalid visibility targets without publishing a prefix", () => {
    const subject = reopenedSubject();
    const before = checkpointBytes(subject);
    const crossActor = findGroup(fixture, "alice:2");
    crossActor.id = "mallory:1";
    crossActor.actorId = "mallory";
    crossActor.counter = "1";
    crossActor.dependencyGroupIds = ["alice:1"];
    crossActor.operations = [
      { type: "groupVisibilityAssign", id: "mallory:1:0", groupId: "alice:1", visible: false },
    ];
    expect(subject.deliver(crossActor)).toMatchObject({ status: "invalid" });
    expect(checkpointBytes(subject)).toBe(before);
  });

  it("does not resurrect sequence or tree values when a creator is hidden after a later move", () => {
    const testCase = adversarial.creatorHidden;
    const { oracle, normalized } = adversarialSubjects(testCase.scenario, testCase.prefixDelivery);
    expect(normalized.observe()).toEqual(testCase.expectedBefore);
    expect(normalized.observe()).toEqual(oracle.observe());
    const reopened = NormalizedSubject.reopen(
      decodeCheckpoint(JSON.parse(JSON.stringify(normalized.checkpoint()))),
    );
    for (const id of testCase.suffixDelivery) {
      const group = scenarioGroup(testCase.scenario, id);
      expect(reopened.deliver(group)).toEqual(oracle.deliver(group));
    }
    expect(reopened.observe()).toEqual(oracle.observe());
    expect(reopened.observe()).toEqual(testCase.expectedAfter);
  });

  it("proves two identical visible JSON states need different hidden facts for the same suffix", () => {
    const witness = adversarial.visibleJsonWitness;
    const histories = witness.histories.map((history) => {
      const subjects = adversarialSubjects(history.scenario, history.prefixDelivery);
      expect(subjects.normalized.observe()).toEqual(subjects.oracle.observe());
      expect(subjects.normalized.observe()).toEqual(witness.expectedBefore);
      return { history, ...subjects };
    });
    const visibleOnly = histories.map(
      ({ normalized }) => new VisibleJsonSnapshotMutant(normalized.observe()),
    );
    const suffixBytes = histories.map(({ history }) =>
      JSON.stringify(scenarioGroup(history.scenario, witness.suffix)),
    );
    expect(new Set(suffixBytes).size).toBe(1);

    for (const [index, item] of histories.entries()) {
      const suffix = scenarioGroup(item.history.scenario, witness.suffix);
      expect(item.normalized.deliver(suffix)).toEqual(item.oracle.deliver(suffix));
      expect(visibleOnly[index]!.deliver(suffix)).toEqual({ status: "applied" });
      expect(item.normalized.observe()).toEqual(item.oracle.observe());
      expect(item.normalized.observe()).toEqual(item.history.expectedAfter);
    }
    expect(histories[0]!.normalized.observe()).not.toEqual(histories[1]!.normalized.observe());
    expect(visibleOnly[0]!.observe()).toEqual(visibleOnly[1]!.observe());
  });

  it("kills deleted-source lookup after the strictly decoded boundary", () => {
    const correct = reopenedSubject();
    const group = findGroup(fixture, "carol:1");
    const sourceLookup = new SourceLookupMutant(correct.checkpoint());

    expect(correct.deliver(group)).toEqual({ status: "applied" });
    expect(() => sourceLookup.deliver(group)).toThrow("covered source body seed:1 is absent");
  });
});
