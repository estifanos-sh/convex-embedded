import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import type { Group, Operation, Scenario } from "../src/conformance.js";

import {
  canonicalEmptyHashes,
  computeContextRoot,
  decodeCheckpointCandidateFixture,
  deriveCausalHeight,
  measureSparseAdvance,
} from "./support/checkpoint-candidate.js";
import {
  decodeCheckpoint,
  decodeFixture,
  findGroup,
  NormalizedSubject,
  prefixNormalized,
  type ResearchRoots,
} from "./support/normalized-checkpoint.js";

const EMPTY_ROOTS = {
  replicas: [],
  anchors: [],
  revisions: [],
  restoreOrigin: null,
} satisfies ResearchRoots;

type OperationWithoutId = Operation extends infer Candidate
  ? Candidate extends { id: string }
    ? Omit<Candidate, "id">
    : never
  : never;

function emptyScenario(containers: Scenario["containers"]): Scenario {
  return {
    format: "convex-crdt-scenario/v1",
    law: "candidate.checkpoint-integrated",
    name: "integrated sparse context and workload limits",
    epoch: "1",
    containers,
    groups: [],
    deliveries: [],
    prefixes: [],
    expected: {},
  };
}

function group(
  actorId: string,
  dependencyGroupIds: string[],
  operations: OperationWithoutId[],
  counter = "0",
  epoch = "1",
): Group {
  const id = `${actorId}:${counter}`;
  return {
    id,
    actorId,
    counter,
    epoch,
    dependencyGroupIds,
    operations: operations.map((operation, ordinal) => ({
      ...operation,
      id: `${id}:${ordinal}`,
    })) as Operation[],
  };
}

function seedSet(
  subject: NormalizedSubject,
  containerId: string,
  value: string,
  count: number,
  actorPrefix: string,
): string[] {
  const ids: string[] = [];
  for (let offset = 0; offset < count; offset += 256) {
    const width = Math.min(256, count - offset);
    const candidate = group(
      `${actorPrefix}${String(offset / 256).padStart(3, "0")}`,
      [],
      Array.from({ length: width }, () => ({
        type: "setAdd" as const,
        containerId,
        value: { type: "string" as const, value },
      })),
    );
    expect(subject.deliver(candidate)).toEqual({ status: "applied" });
    ids.push(candidate.id);
  }
  return ids;
}

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const fixtureInput = JSON.parse(
  readFileSync(new URL("maintenance/checkpoint-causal-context.json", protocol), "utf8"),
) as unknown;

function fixture() {
  return decodeCheckpointCandidateFixture(structuredClone(fixtureInput));
}

describe("checkpoint candidate strict fixture", () => {
  it("hashes every promoted source-free artifact", () => {
    for (const artifact of fixture().artifacts) {
      const bytes = readFileSync(new URL(artifact.path, protocol));
      expect(createHash("sha256").update(bytes).digest("hex"), artifact.path).toBe(artifact.sha256);
    }
  });
  it("rejects unknown root fields", () => {
    const invalid = structuredClone(fixtureInput) as Record<string, unknown>;
    invalid.escapeHatch = true;
    expect(() => decodeCheckpointCandidateFixture(invalid)).toThrow(/unknown or missing fields/u);
  });

  it("rejects unknown nested fields", () => {
    const invalid = structuredClone(fixtureInput) as {
      contexts: (Record<string, unknown> & { entryRuns: Record<string, unknown>[] })[];
    };
    invalid.contexts[0]!.entryRuns[0]!.heads = [];
    expect(() => decodeCheckpointCandidateFixture(invalid)).toThrow(/unknown or missing fields/u);
  });

  it("rejects causal heights outside u64", () => {
    const invalid = structuredClone(fixtureInput) as {
      contexts: { entryRuns: { terminalHeight: string }[] }[];
    };
    invalid.contexts[0]!.entryRuns[0]!.terminalHeight = "18446744073709551616";
    expect(() => decodeCheckpointCandidateFixture(invalid)).toThrow(/canonical u64/u);
  });
});

describe("canonical sparse causal contexts", () => {
  it("fixes all 129 empty-depth hashes", () => {
    expect(canonicalEmptyHashes()).toEqual(fixture().sparseScale.emptyHashes);
  });

  it("advances one leaf among thousands with fixed path work", () => {
    const decoded = fixture();
    expect(measureSparseAdvance(decoded.sparseScale, decoded.lineages)).toEqual({
      initialRoot: decoded.sparseScale.expectedInitialRoot,
      advancedRoot: decoded.sparseScale.expectedAdvancedRoot,
      metrics: decoded.sparseScale.expectedAdvance,
    });
  });

  it("rejects a full-set rebuild performance mutant", () => {
    const decoded = fixture();
    const rebuilt = measureSparseAdvance(decoded.sparseScale, decoded.lineages, "fullRebuild");
    expect(rebuilt.initialRoot).toBe(decoded.sparseScale.expectedInitialRoot);
    expect(rebuilt.advancedRoot).toBe(decoded.sparseScale.expectedAdvancedRoot);
    expect(rebuilt.metrics.nodeReads).toBeGreaterThan(
      decoded.sparseScale.expectedAdvance.nodeReads,
    );
    expect(rebuilt.metrics.hashes).toBeGreaterThan(decoded.sparseScale.expectedAdvance.hashes);
    expect(rebuilt.metrics.allocations).toBeGreaterThan(
      decoded.sparseScale.expectedAdvance.allocations,
    );
  });

  it("derives causal height from retained context and refuses u64 overflow without writes", () => {
    const decoded = fixture();
    expect(
      decoded.heightDerivation.map((item) => {
        const context = decoded.contexts.find(({ name }) => name === item.context)!;
        return { name: item.name, actual: deriveCausalHeight(context) };
      }),
    ).toEqual(decoded.heightDerivation.map((item) => ({ name: item.name, actual: item.expected })));
  });

  it("rejects caller-supplied causal height", () => {
    const invalid = structuredClone(fixtureInput) as {
      sparseScale: Record<string, unknown>;
    };
    invalid.sparseScale.causalHeight = "2";
    expect(() => decodeCheckpointCandidateFixture(invalid)).toThrow(/unknown or missing fields/u);
  });

  it("matches every lineage-and-epoch-bound root literal", () => {
    const decoded = fixture();
    expect(
      decoded.contexts.map((context) => computeContextRoot(context, decoded.lineages)),
    ).toEqual(decoded.contexts.map(({ expectedRoot }) => expectedRoot));
  });

  it("hashes causal heights above u32 and JavaScript safe integer without rounding", () => {
    const decoded = fixture();
    const overU32 = decoded.contexts.find(({ name }) => name === "height-over-u32")!;
    const overSafe = decoded.contexts.find(({ name }) => name === "height-over-js-safe")!;
    expect(overU32.entryRuns[0]!.terminalHeight).toBe("4294967296");
    expect(overSafe.entryRuns[0]!.terminalHeight).toBe("9007199254740993");
    expect(computeContextRoot(overU32, decoded.lineages)).toBe(overU32.expectedRoot);
    expect(computeContextRoot(overSafe, decoded.lineages)).toBe(overSafe.expectedRoot);
  });

  it("binds maximum causal height into the root", () => {
    const decoded = fixture();
    const context = structuredClone(decoded.contexts.find(({ name }) => name === "many-heads")!);
    const expected = computeContextRoot(context, decoded.lineages);
    context.entryRuns[0]!.terminalHeight = "2";
    expect(computeContextRoot(context, decoded.lineages)).not.toBe(expected);
  });

  it("binds lineage and epoch into the root", () => {
    const decoded = fixture();
    const context = structuredClone(decoded.contexts[0]!);
    const expected = computeContextRoot(context, decoded.lineages);
    context.lineage = "messages-other";
    expect(computeContextRoot(context, decoded.lineages)).not.toBe(expected);
  });
});

describe("integrated sparse contexts and settlement precedence", () => {
  it("derives 65 concurrent heads incrementally, including present counter zero", () => {
    const subject = NormalizedSubject.empty(
      emptyScenario([{ id: "count", kind: "count" }]),
      structuredClone(EMPTY_ROOTS),
      "messages:row-65:count",
    );
    const emptyRoot = subject.currentContext().root;
    for (let index = 0; index < 65; index += 1) {
      expect(
        subject.deliver(
          group(
            `actor${String(index).padStart(3, "0")}`,
            [],
            [{ type: "countAdd", containerId: "count", delta: "1" }],
          ),
        ),
      ).toEqual({ status: "applied" });
    }
    const context = subject.currentContext();
    expect(context.actors).toHaveLength(65);
    expect(context.actors.every(({ throughCounter }) => throughCounter === "0")).toBe(true);
    expect(subject.hasContext(context.root)).toBe(true);
    expect(subject.hasContext(`cc1_${"f".repeat(64)}`)).toBe(false);
    expect(subject.classifyDependency(emptyRoot, "actor000:0")).toBe("dependencyExcluded");
    expect(
      subject.deliver(
        group("actor000", [], [{ type: "countAdd", containerId: "count", delta: "1" }], "1"),
      ),
    ).toEqual({ status: "invalid", code: "actorChainFork" });
    expect(
      subject.deliver(
        group(
          "actor000",
          ["actor000:0"],
          [{ type: "countAdd", containerId: "count", delta: "1" }],
          "1",
        ),
      ),
    ).toEqual({ status: "applied" });

    const sealed = NormalizedSubject.empty(
      emptyScenario([{ id: "count", kind: "count" }]),
      structuredClone(EMPTY_ROOTS),
      "messages:sealed-gap:count",
    );
    expect(
      sealed.deliver(
        group("gap", [], [{ type: "countAdd", containerId: "count", delta: "1" }], "5"),
      ),
    ).toEqual({ status: "applied" });
    expect(
      sealed.deliver(
        group("gap", [], [{ type: "countAdd", containerId: "count", delta: "1" }], "3"),
      ),
    ).toEqual({ status: "invalid", code: "actorGapSealed" });
  });

  it("classifies settlement before clock membership and scopes stale settlement to lineage", () => {
    const subject = NormalizedSubject.empty(
      emptyScenario([{ id: "count", kind: "count" }]),
      structuredClone(EMPTY_ROOTS),
      "messages:row-precedence:count",
    );
    const emptyRoot = subject.currentContext().root;
    const applied = group("applied", [], [{ type: "countAdd", containerId: "count", delta: "1" }]);
    expect(subject.deliver(applied)).toEqual({ status: "applied" });
    const currentRoot = subject.currentContext().root;
    const rejected = group(
      "rejected",
      [],
      [{ type: "countAdd", containerId: "count", delta: "1" }],
      "0",
      "0",
    );
    expect(subject.deliver(rejected)).toEqual({ status: "rejected", code: "staleEpoch" });
    expect(subject.classifyDependency(currentRoot, rejected.id)).toBe("dependencyRejected");
    expect(subject.classifyDependency(currentRoot, "missing:0")).toBe("missingDependency");
    expect(subject.classifyDependency(emptyRoot, applied.id)).toBe("dependencyExcluded");
    expect(subject.classifyDependency(currentRoot, applied.id)).toBe("included");
  });
});

describe("bounded exact implicit coverage", () => {
  it("derives real selector coverage from causal facts at 4096 and rolls back 4097", () => {
    const scenario = emptyScenario([{ id: "tags", kind: "set" }]);
    const atLimit = NormalizedSubject.empty(
      scenario,
      structuredClone(EMPTY_ROOTS),
      "messages:coverage-at-limit:tags",
    );
    const dependencies = seedSet(atLimit, "tags", "red", 4_096, "seed");
    const retract = group("selector", dependencies, [
      {
        type: "setRetract",
        containerId: "tags",
        value: { type: "string", value: "red" },
      },
    ]);
    expect(atLimit.deliver(retract)).toEqual({ status: "applied" });
    expect(atLimit.coverage().set[0]).toHaveLength(4_096);

    const over = NormalizedSubject.empty(
      scenario,
      structuredClone(EMPTY_ROOTS),
      "messages:coverage-over:tags",
    );
    const overDependencies = seedSet(over, "tags", "red", 4_097, "over");
    const beforeValue = over.observe();
    const overRetract = group("selector", overDependencies, [
      {
        type: "setRetract",
        containerId: "tags",
        value: { type: "string", value: "red" },
      },
    ]);
    expect(over.deliver(overRetract)).toEqual({ status: "rejected", code: "limitExceeded" });
    expect(over.coverage().set).toEqual([]);
    expect(over.observe()).toEqual(beforeValue);
    expect(over.deliver(overRetract)).toEqual({
      status: "duplicate",
      settlement: "rejected",
      code: "limitExceeded",
    });
    const checkpoint = decodeCheckpoint(JSON.parse(JSON.stringify(over.checkpoint())));
    expect(checkpoint.settled.find(({ id }) => id === overRetract.id)?.code).toBe("limitExceeded");
    expect(NormalizedSubject.reopen(checkpoint).deliver(overRetract)).toEqual({
      status: "duplicate",
      settlement: "rejected",
      code: "limitExceeded",
    });
  });

  it("includes an earlier ordinal in the same atomic group", () => {
    const subject = NormalizedSubject.empty(
      emptyScenario([{ id: "tags", kind: "set" }]),
      structuredClone(EMPTY_ROOTS),
      "messages:same-group:tags",
    );
    const candidate = group(
      "same",
      [],
      [
        {
          type: "setAdd",
          containerId: "tags",
          value: { type: "string", value: "red" },
        },
        {
          type: "setRetract",
          containerId: "tags",
          value: { type: "string", value: "red" },
        },
      ],
    );
    expect(subject.deliver(candidate)).toEqual({ status: "applied" });
    expect(subject.coverage().set).toEqual([["same:0:0"]]);
  });

  it("executes group and push coverage bounds with atomic rollback", () => {
    const containers = Array.from({ length: 5 }, (_, index) => ({
      id: `tags${index}`,
      kind: "set" as const,
    }));
    const seed = (lineage: string, subjects: number) => {
      const subject = NormalizedSubject.empty(
        emptyScenario(containers),
        structuredClone(EMPTY_ROOTS),
        lineage,
      );
      const dependencies = Array.from({ length: subjects }, (_, index) =>
        seedSet(subject, `tags${index}`, `value${index}`, index === 4 ? 1 : 4_096, `s${index}a`),
      );
      return { subject, dependencies };
    };
    const retract = (actorId: string, subjects: number[], dependencies: string[][]) =>
      group(
        actorId,
        subjects.flatMap((index) => dependencies[index]!),
        subjects.map((index) => ({
          type: "setRetract" as const,
          containerId: `tags${index}`,
          value: { type: "string" as const, value: `value${index}` },
        })),
      );

    const exact = seed("messages:coverage-push-exact:tags", 4);
    expect(
      exact.subject.deliverPush([
        retract("pushA", [0, 1], exact.dependencies),
        retract("pushB", [2, 3], exact.dependencies),
      ]),
    ).toEqual({ status: "applied" });
    expect(exact.subject.coverage().set.flat()).toHaveLength(16_384);

    const over = seed("messages:coverage-push-over:tags", 5);
    const beforePush = JSON.stringify(over.subject.checkpoint());
    expect(
      over.subject.deliverPush([
        retract("pushA", [0, 1], over.dependencies),
        retract("pushB", [2, 3], over.dependencies),
        retract("pushC", [4], over.dependencies),
      ]),
    ).toEqual({ status: "rejected", code: "limitExceeded" });
    expect(JSON.stringify(over.subject.checkpoint())).toBe(beforePush);
    expect(over.subject.coverage().set).toEqual([]);

    expect(over.subject.deliver(retract("groupOver", [0, 1, 4], over.dependencies))).toEqual({
      status: "rejected",
      code: "limitExceeded",
    });
    expect(over.subject.coverage().set).toEqual([]);
  }, 30_000);
});

describe("full normalization", () => {
  it("reopens without source bodies and preserves frozen hidden/concurrent coverage", () => {
    const candidate = fixture();
    const research = decodeFixture(
      JSON.parse(
        readFileSync(new URL(candidate.normalization.fixture, protocol), "utf8"),
      ) as unknown,
    );
    const prefix = prefixNormalized(research);
    const bytes = JSON.stringify(prefix.checkpoint());
    expect(bytes).not.toContain('"operations"');
    expect(bytes).not.toContain(candidate.normalization.sourceSentinel);
    const reopened = NormalizedSubject.reopen(decodeCheckpoint(JSON.parse(bytes) as unknown));
    for (const id of candidate.normalization.coverageDelivery) {
      expect(reopened.deliver(findGroup(research, id))).toEqual({ status: "applied" });
    }
    expect(reopened.coverage()).toEqual(candidate.normalization.expectedCoverage);
  });

  it("retains losing, retracted, and fallback stable-token topology", () => {
    const candidate = fixture();
    const research = decodeFixture(
      JSON.parse(
        readFileSync(new URL(candidate.normalization.fixture, protocol), "utf8"),
      ) as unknown,
    );
    const prefix = prefixNormalized(research);
    const reopened = NormalizedSubject.reopen(
      decodeCheckpoint(JSON.parse(JSON.stringify(prefix.checkpoint())) as unknown),
    );
    for (const id of candidate.normalization.coverageDelivery) {
      expect(reopened.deliver(findGroup(research, id))).toEqual({ status: "applied" });
    }
    const anchors = new Map(
      reopened.anchorResolution().map((anchor) => [anchor.id as string, anchor]),
    );
    expect(
      candidate.normalization.stableTokens.map((expected) => {
        const actual = anchors.get(expected.id)!;
        return {
          id: actual.id,
          kind: actual.kind,
          token: actual.token,
          expected: Object.fromEntries(
            Object.keys(expected.expected).map((key) => [key, actual[key]]),
          ),
        };
      }),
    ).toEqual(candidate.normalization.stableTokens);
  });
});
