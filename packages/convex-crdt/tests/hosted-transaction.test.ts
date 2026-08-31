import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  deriveHostedIdentityKey,
  deriveHostedOuterOwner,
  HostedTransactionSubject,
  parseHostedTransactionFixture,
  type HostedCase,
} from "./support/hosted-transaction.js";

const fixtureUrl = new URL("../../../protocol/crdt/v1/hosted/transaction.json", import.meta.url);
const rawFixture = JSON.parse(readFileSync(fixtureUrl, "utf8")) as unknown;
const fixture = parseHostedTransactionFixture(rawFixture);

function execute(testCase: HostedCase): void {
  const subject = new HostedTransactionSubject(testCase);
  for (const step of testCase.steps) {
    switch (step.type) {
      case "attempt":
        expect(subject.attempt(step.bundle, step.authenticatedAs)).toEqual(step.expected);
        break;
      case "acknowledge":
        expect(subject.acknowledge(step.authenticatedAs, step.replayId, step.fingerprint)).toEqual(
          step.expected,
        );
        break;
      case "startRemoval":
        expect(
          subject.startRemoval(step.lineage, step.expectedEpoch, step.originalFieldId),
        ).toEqual(step.expected);
        break;
      case "removePage":
        expect(subject.removePage(step.lineage, step.limit)).toEqual(step.expected);
        break;
      case "state":
        expect(subject.state()).toEqual(step.expected);
        break;
    }
  }
}

describe("hosted transaction reference contract", () => {
  it("is manifest-ready reference evidence, not real Convex proof", () => {
    expect(fixture.format).toBe("convex-crdt-hosted-transaction/v2");
    expect(fixture.status).toBe("reference-contract");
    expect(fixture.proof).toBe("test-only-not-real-convex");
  });

  it("derives authenticated identity and outer owner from server-side inputs", () => {
    for (const vector of fixture.identityVectors) {
      expect(deriveHostedIdentityKey(vector.tokenIdentifier)).toBe(vector.identityKey);
      expect(deriveHostedOuterOwner(vector.tokenIdentifier, vector.replayId)).toBe(
        vector.outerOwner,
      );
    }
  });

  for (const testCase of fixture.cases) it(testCase.name, () => execute(testCase));

  it("strict decoding rejects unknown fields and caller-supplied identity", () => {
    const unknown = structuredClone(rawFixture) as {
      cases: { initial: { bundles: Record<string, unknown>[] } }[];
    };
    unknown.cases[0]!.initial.bundles[0]!.identityKey = "ik1_claimed";
    expect(() => parseHostedTransactionFixture(unknown)).toThrow(/identityKey is not allowed/);
    delete unknown.cases[0]!.initial.bundles[0]!.identityKey;
    unknown.cases[0]!.initial.bundles[0]!.authenticatedAs = "https://issuer.example|user:claimed";
    expect(() => parseHostedTransactionFixture(unknown)).toThrow(/authenticatedAs is not allowed/);

    const topLevel = structuredClone(rawFixture) as Record<string, unknown>;
    topLevel.extra = true;
    expect(() => parseHostedTransactionFixture(topLevel)).toThrow(/fixture.extra is not allowed/);
  });

  it("mutant: retained settlement fingerprint conflict wins before handler execution", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("settlement duplicate"))!,
    );
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("ordinary", "https://issuer.example|user:alpha")).toMatchObject({
      status: "applied",
    });
    const retainedFingerprint = structuredClone(testCase.initial.bundles[0]!.fingerprint);
    testCase.initial.bundles[0]!.fingerprint = testCase.initial.bundles[1]?.fingerprint ?? {
      length: 1,
      digest: "4bf5122f344554c53bde2ebb8cd2b7e3d1600ad631c385a5d7c3d8583f92e66",
      bytesHex: "01",
    };
    const changed = new HostedTransactionSubject({
      ...testCase,
      initial: {
        ...testCase.initial,
        settlements: [
          {
            outerOwner: deriveHostedOuterOwner(
              "https://issuer.example|user:alpha",
              testCase.initial.bundles[0]!.replayId,
            ),
            fingerprint: retainedFingerprint,
            claims: [],
            outcome: "applied",
          },
        ],
      },
    });
    expect(changed.attempt("ordinary", "https://issuer.example|user:alpha")).toEqual({
      status: "outerConflict",
    });
    expect(changed.state().ordinaryEffects).toBe(0);
  });

  it("mutant: a different identity cannot overwrite a lazy actor binding", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("authenticated identity"))!,
    );
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("first", "https://issuer.example|user:alpha")).toMatchObject({
      status: "applied",
    });
    expect(subject.attempt("second", "https://issuer.example|user:bob")).toMatchObject({
      status: "rejected",
      scope: "outer",
      code: "identityConflict",
    });
    expect(subject.state()).toMatchObject({ groups: 1, actors: 1, ordinaryEffects: 0 });
  });

  it("mutant: acknowledgement absence is an idempotent successful command", () => {
    const testCase = fixture.cases.find((candidate) =>
      candidate.name.startsWith("settlement duplicate"),
    )!;
    const subject = new HostedTransactionSubject(testCase);
    const fingerprint = testCase.initial.bundles[0]!.fingerprint;
    expect(
      subject.acknowledge("https://issuer.example|user:alpha", "replay:horizon", fingerprint),
    ).toEqual({ deleted: false });
    expect(subject.state().settlements).toBe(0);
  });

  it("mutant: unauthenticated, bare, and forged private attempts publish nothing", () => {
    const actorCase = fixture.cases.find((candidate) =>
      candidate.name.startsWith("authenticated identity"),
    )!;
    const unauthenticated = new HostedTransactionSubject(actorCase);
    expect(unauthenticated.attempt("first", null)).toEqual({
      status: "nonterminal",
      cause: "unauthenticated",
    });
    expect(unauthenticated.state()).toMatchObject({ settlements: 0, groups: 0, actors: 0 });

    for (const kind of ["bareError", "forgedPrivateSignal"] as const) {
      const testCase = structuredClone(
        fixture.cases.find((candidate) => candidate.name.startsWith("caught private"))!,
      );
      const bundle = testCase.initial.bundles[0]!;
      bundle.members[0]!.dependencies = [];
      bundle.scheduledEffects = 1;
      bundle.handler = { kind, reached: bundle.handler.reached };
      const subject = new HostedTransactionSubject(testCase);
      expect(subject.attempt("missing", "https://issuer.example|user:alpha")).toEqual({
        status: "nonterminal",
        cause: kind,
      });
      expect(subject.state()).toMatchObject({
        settlements: 0,
        groups: 0,
        actors: 0,
        ordinaryEffects: 0,
      });
      expect(subject.scheduledEffects()).toBe(0);
    }
  });

  it("mutant: caught missing dependency poisons ordinary and scheduled continuation", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("caught private"))!,
    );
    testCase.initial.bundles[0]!.scheduledEffects = 1;
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("missing", "https://issuer.example|user:alpha")).toEqual({
      status: "nonterminal",
      cause: "missingDependency",
    });
    expect(subject.state().ordinaryEffects).toBe(0);
    expect(subject.scheduledEffects()).toBe(0);
  });

  it("mutant: rejected dependency settles the child instead of looking present", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("caught private"))!,
    );
    const dependency = testCase.initial.bundles[0]!.members[0]!.dependencies[0]!;
    testCase.initial.groups.push({
      ...dependency,
      actorId: "a1_00000000000000000000000000000003",
      epoch: 0,
      fingerprint: structuredClone(testCase.initial.bundles[0]!.members[0]!.fingerprint),
      outerOwner: deriveHostedOuterOwner("https://issuer.example|user:alpha", "replay:dependency"),
      identityKey: deriveHostedIdentityKey("https://issuer.example|user:alpha"),
      outcome: "rejected",
      code: "invalidGroup",
      contexts: ["current"],
    });
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("missing", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      scope: "bundle",
      code: "dependencyRejected",
    });
    expect(subject.state()).toMatchObject({ settlements: 1, groups: 2, ordinaryEffects: 0 });
  });

  it("mutant: exact rejected group reproduces after the outer horizon and rolls ordinary back", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("terminal member phases"))!,
    );
    const original = testCase.initial.bundles[0]!;
    const failing = original.members[1]!;
    testCase.initial.bundles.push({
      ...structuredClone(original),
      id: "manual-rejected",
      fingerprint: structuredClone(original.members[0]!.fingerprint),
      ordinaryEffects: 1,
      members: [structuredClone(failing)],
      handler: {
        kind: "success",
        reached: [{ lineage: failing.lineage, groupId: failing.groupId }],
      },
    });
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("phases", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "invalidGroup",
    });
    expect(
      subject.acknowledge(
        "https://issuer.example|user:alpha",
        "replay:phases",
        original.fingerprint,
      ),
    ).toEqual({ deleted: true });
    expect(subject.attempt("manual-rejected", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "invalidGroup",
    });
    expect(subject.state().ordinaryEffects).toBe(0);
  });

  it("mutant: application refusal, omission, and reorder roll speculative state back", () => {
    const base = fixture.cases.find((candidate) =>
      candidate.name.startsWith("authenticated identity"),
    )!;
    for (const handler of [
      { kind: "applicationFailure" as const, reached: base.initial.bundles[0]!.handler.reached },
      { kind: "success" as const, reached: [] },
    ]) {
      const testCase = structuredClone(base);
      testCase.initial.bundles[0]!.handler = handler;
      const subject = new HostedTransactionSubject(testCase);
      expect(subject.attempt("first", "https://issuer.example|user:alpha")).toMatchObject({
        status: "rejected",
        scope: "outer",
      });
      expect(subject.state()).toMatchObject({ groups: 0, actors: 0, ordinaryEffects: 0 });
    }

    const reordered = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("mixed post horizon"))!,
    );
    reordered.initial.bundles[0]!.handler.reached.reverse();
    const subject = new HostedTransactionSubject(reordered);
    expect(subject.attempt("manual", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      scope: "outer",
    });
    expect(subject.state()).toMatchObject({ groups: 1, ordinaryEffects: 1 });
  });

  it("mutant: provisional refusal and CRDT-only attempt cannot create the first mapping", () => {
    const base = fixture.cases.find((candidate) => candidate.name.startsWith("provisional alias"))!;
    const refused = structuredClone(base);
    refused.initial.bundles[0]!.handler = {
      kind: "applicationFailure",
      reached: refused.initial.bundles[0]!.handler.reached,
    };
    let subject = new HostedTransactionSubject(refused);
    expect(subject.attempt("winner", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      scope: "outer",
    });
    expect(subject.state()).toMatchObject({ mappings: 0, groups: 0, actors: 0 });

    const orphan = structuredClone(base);
    orphan.initial.bundles[0]!.inserts = [];
    subject = new HostedTransactionSubject(orphan);
    expect(subject.attempt("winner", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "invalidGroup",
    });
    expect(subject.state()).toMatchObject({ mappings: 0, groups: 0, actors: 0 });
  });

  it("mutant: alias invalidGroup can coexist with a later authenticated mapping", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("provisional alias"))!,
    );
    const winner = testCase.initial.bundles[0]!;
    winner.handler = {
      kind: "semanticFailure",
      reached: winner.handler.reached,
      failing: winner.handler.reached[0]!,
      code: "invalidGroup",
    };
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("winner", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "invalidGroup",
    });
    expect(subject.state()).toMatchObject({ groups: 1, mappings: 0 });
    expect(
      subject.acknowledge(
        "https://issuer.example|user:alpha",
        "replay:alias-a",
        winner.fingerprint,
      ),
    ).toEqual({ deleted: true });
    expect(subject.attempt("loser", "https://issuer.example|user:alpha")).toMatchObject({
      status: "applied",
    });
    expect(subject.state()).toMatchObject({ groups: 2, mappings: 1 });
  });

  it("mutant: decoded bytes, length, digest, and embedded actor are independently checked", () => {
    const length = structuredClone(rawFixture) as {
      cases: { initial: { bundles: { members: { fingerprint: { length: number } }[] }[] } }[];
    };
    length.cases[0]!.initial.bundles[0]!.members[0]!.fingerprint.length -= 1;
    expect(() => parseHostedTransactionFixture(length)).toThrow(/length does not match bytesHex/);

    const digest = structuredClone(rawFixture) as {
      cases: { initial: { bundles: { fingerprint: { digest: string } }[] } }[];
    };
    digest.cases[0]!.initial.bundles[0]!.fingerprint.digest = "0".repeat(64);
    expect(() => parseHostedTransactionFixture(digest)).toThrow(
      /digest does not match decoded bytes/,
    );

    const actor = structuredClone(rawFixture) as {
      cases: { initial: { bundles: { members: { actorId: string }[] }[] } }[];
    };
    actor.cases[0]!.initial.bundles[0]!.members[0]!.actorId = "a1_00000000000000000000000000000002";
    expect(() => parseHostedTransactionFixture(actor)).toThrow(/actor does not match actorId/);
  });

  it("mutant: causal admission distinguishes exclusion, cycles, provenance, and lineage", () => {
    const missing = fixture.cases.find((candidate) => candidate.name.startsWith("caught private"))!;
    const excluded = structuredClone(missing);
    const member = excluded.initial.bundles[0]!.members[0]!;
    const dependency = member.dependencies[0]!;
    excluded.initial.groups.push({
      lineage: dependency.lineage,
      groupId: dependency.groupId,
      actorId: "a1_00000000000000000000000000000003",
      epoch: 0,
      fingerprint: structuredClone(member.fingerprint),
      outerOwner: deriveHostedOuterOwner(
        "https://issuer.example|user:alpha",
        "replay:dependency-applied",
      ),
      identityKey: deriveHostedIdentityKey("https://issuer.example|user:alpha"),
      outcome: "applied",
      contexts: ["restoreOrigin"],
    });
    let subject = new HostedTransactionSubject(excluded);
    expect(subject.attempt("missing", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "dependencyExcluded",
    });

    const cycle = structuredClone(missing);
    cycle.initial.bundles[0]!.members[0]!.dependencies = [
      {
        ...cycle.initial.bundles[0]!.members[0]!,
        kind: "internal",
        context: "current",
        provenance: "hosted",
      },
    ];
    subject = new HostedTransactionSubject(cycle);
    expect(subject.attempt("missing", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "dependencyCycle",
    });

    const unprovenanced = structuredClone(missing);
    unprovenanced.initial.bundles[0]!.members[0]!.dependencies[0]!.provenance = "missing";
    subject = new HostedTransactionSubject(unprovenanced);
    expect(subject.attempt("missing", "https://issuer.example|user:alpha")).toEqual({
      status: "nonterminal",
      cause: "missingDependency",
    });

    const crossLineage = structuredClone(missing);
    crossLineage.initial.lineages.push({
      id: "other",
      kind: "final",
      table: "notes",
      rowId: "row-other",
      field: "body",
      epoch: 0,
      state: "active",
      originalFieldId: "notes/row-other/body",
      detached: false,
    });
    crossLineage.initial.bundles[0]!.members[0]!.dependencies[0]!.lineage = "other";
    subject = new HostedTransactionSubject(crossLineage);
    expect(subject.attempt("missing", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "invalidGroup",
    });
  });

  it("mutant: logical fixture labels cannot split one immutable final lineage", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("authenticated identity"))!,
    );
    const duplicate = structuredClone(testCase.initial.lineages[0]!);
    duplicate.id = "same-final-under-another-label";
    testCase.initial.lineages.push(duplicate);
    const replay = structuredClone(testCase.initial.bundles[0]!);
    replay.id = "same-final";
    replay.replayId = "replay:same-final";
    replay.members[0]!.lineage = duplicate.id;
    replay.handler.reached[0]!.lineage = duplicate.id;
    testCase.initial.bundles.push(replay);
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("first", "https://issuer.example|user:alpha")).toMatchObject({
      status: "applied",
    });
    expect(subject.attempt("same-final", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      code: "identityConflict",
    });
    expect(subject.state()).toMatchObject({ groups: 1, actors: 1 });
  });

  it("mutant: retained claims and removal preimage prevent ABA deletion", () => {
    const settlementCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("settlement duplicate"))!,
    );
    const bundle = settlementCase.initial.bundles[0]!;
    settlementCase.initial.settlements.push({
      outerOwner: deriveHostedOuterOwner("https://issuer.example|user:alpha", bundle.replayId),
      fingerprint: structuredClone(bundle.fingerprint),
      claims: [
        {
          lineage: "forged",
          groupId: "g1_00000000000000000000000000000009_0000000000000001",
          actorId: "a1_00000000000000000000000000000009",
          fingerprint: structuredClone(bundle.fingerprint),
        },
      ],
      outcome: "applied",
    });
    let subject = new HostedTransactionSubject(settlementCase);
    expect(subject.attempt("ordinary", "https://issuer.example|user:alpha")).toEqual({
      status: "outerConflict",
    });

    const removalCase = fixture.cases.find((candidate) => candidate.name.startsWith("tombstone"))!;
    subject = new HostedTransactionSubject(removalCase);
    const removal = removalCase.initial.lineages[0]!;
    subject.startRemoval("draft", removal.epoch, removal.originalFieldId);
    expect(() => subject.startRemoval("draft", 1, "provisional/wrong")).toThrow(
      /removal precondition failed/,
    );
    expect(() => subject.removePage("draft", 65)).toThrow(/limit must be in 1\.\.64/);
  });

  it("mutant: an exact group still verifies its immutable actor binding", () => {
    const testCase = structuredClone(
      fixture.cases.find((candidate) => candidate.name.startsWith("mixed post horizon"))!,
    );
    const bob = deriveHostedIdentityKey("https://issuer.example|user:bob");
    testCase.initial.groups[0]!.identityKey = bob;
    testCase.initial.actors[0]!.identityKey = bob;
    const subject = new HostedTransactionSubject(testCase);
    expect(subject.attempt("manual", "https://issuer.example|user:alpha")).toMatchObject({
      status: "rejected",
      scope: "outer",
      code: "identityConflict",
    });
    expect(subject.state()).toMatchObject({ groups: 1, actors: 1, ordinaryEffects: 1 });

    const evidence = structuredClone(testCase);
    const bundle = evidence.initial.bundles[0]!;
    const fingerprint = structuredClone(bundle.fingerprint);
    fingerprint.bytesHex = "ff".repeat(fingerprint.length);
    evidence.initial.settlements.push({
      outerOwner: deriveHostedOuterOwner("https://issuer.example|user:alpha", bundle.replayId),
      fingerprint,
      claims: bundle.members.map((member) => ({
        lineage: member.lineage,
        groupId: member.groupId,
        actorId: member.actorId,
        fingerprint: structuredClone(member.fingerprint),
      })),
      outcome: "applied",
    });
    const exact = new HostedTransactionSubject(evidence);
    expect(exact.attempt("manual", "https://issuer.example|user:alpha")).toMatchObject({
      status: "duplicate",
      settlement: "applied",
    });
  });

  it("mutant: strict decoding rejects canonical duplicates and cross-record inconsistencies", () => {
    const duplicateLineage = structuredClone(rawFixture) as {
      cases: { initial: { lineages: Record<string, unknown>[] } }[];
    };
    const repeated = structuredClone(duplicateLineage.cases[0]!.initial.lineages[0]!);
    repeated.id = "second-label";
    duplicateLineage.cases[0]!.initial.lineages.push(repeated);
    expect(() => parseHostedTransactionFixture(duplicateLineage)).toThrow(/canonical keys.*unique/);

    for (const collection of ["groups", "actors", "mappings"] as const) {
      const duplicateRows = structuredClone(rawFixture) as {
        cases: {
          initial: Record<typeof collection, Record<string, unknown>[]>;
        }[];
      };
      const populated = duplicateRows.cases.find(
        (candidate) => candidate.initial[collection].length > 0,
      )!;
      populated.initial[collection].push(structuredClone(populated.initial[collection][0]!));
      expect(() => parseHostedTransactionFixture(duplicateRows)).toThrow(
        new RegExp(`initial\\.${collection}.*unique`),
      );
    }

    const unknownDependency = structuredClone(rawFixture) as {
      cases: { initial: { bundles: { members: { dependencies: { lineage: string }[] }[] }[] } }[];
    };
    const dependencyCase = unknownDependency.cases.find((candidate) =>
      candidate.initial.bundles.some((bundle) =>
        bundle.members.some((member) => member.dependencies.length > 0),
      ),
    )!;
    dependencyCase.initial.bundles[0]!.members[0]!.dependencies[0]!.lineage = "unknown";
    expect(() => parseHostedTransactionFixture(unknownDependency)).toThrow(/unknown lineage/);

    const mismatchedBinding = structuredClone(rawFixture) as {
      cases: { initial: { groups: { identityKey: string }[] } }[];
    };
    const grouped = mismatchedBinding.cases.find(
      (candidate) => candidate.initial.groups.length > 0,
    )!;
    grouped.initial.groups[0]!.identityKey = deriveHostedIdentityKey(
      "https://issuer.example|user:bob",
    );
    expect(() => parseHostedTransactionFixture(mismatchedBinding)).toThrow(
      /matching immutable actor binding/,
    );

    const identity = structuredClone(rawFixture) as {
      identityVectors: { identityKey: string }[];
    };
    identity.identityVectors[0]!.identityKey = `ik1_${"0".repeat(64)}`;
    expect(() => parseHostedTransactionFixture(identity)).toThrow(
      /identityKey does not match tokenIdentifier/,
    );

    const duplicateSettlement = structuredClone(rawFixture) as {
      cases: { initial: { settlements: Record<string, unknown>[] } }[];
    };
    const settled = duplicateSettlement.cases.find(
      (candidate) => candidate.initial.settlements.length > 0,
    )!;
    settled.initial.settlements.push(structuredClone(settled.initial.settlements[0]!));
    expect(() => parseHostedTransactionFixture(duplicateSettlement)).toThrow(
      /settlements outerOwner.*unique/,
    );

    const duplicateClaim = structuredClone(rawFixture) as {
      cases: { initial: { settlements: { claims: Record<string, unknown>[] }[] } }[];
    };
    const claimed = duplicateClaim.cases.find(
      (candidate) => candidate.initial.settlements[0]?.claims.length,
    )!;
    claimed.initial.settlements[0]!.claims.push(
      structuredClone(claimed.initial.settlements[0]!.claims[0]!),
    );
    expect(() => parseHostedTransactionFixture(duplicateClaim)).toThrow(
      /settlements claims.*unique/,
    );

    const longAck = structuredClone(rawFixture) as {
      cases: { steps: { type: string; replayId?: string }[] }[];
    };
    const acknowledgement = longAck.cases
      .flatMap(({ steps }) => steps)
      .find((step) => step.type === "acknowledge")!;
    acknowledgement.replayId = "é".repeat(65);
    expect(() => parseHostedTransactionFixture(longAck)).toThrow(/replayId.*1\.\.128 UTF-8 bytes/);

    const wrongGuard = structuredClone(rawFixture) as {
      cases: { steps: { type: string; originalFieldId?: string }[] }[];
    };
    const start = wrongGuard.cases
      .flatMap(({ steps }) => steps)
      .find((step) => step.type === "startRemoval")!;
    start.originalFieldId = "forged/preimage";
    expect(() => parseHostedTransactionFixture(wrongGuard)).toThrow(/removal guard/);

    const unknownPage = structuredClone(rawFixture) as {
      cases: { steps: { type: string; lineage?: string }[] }[];
    };
    const page = unknownPage.cases
      .flatMap(({ steps }) => steps)
      .find((step) => step.type === "removePage")!;
    page.lineage = "unknown";
    expect(() => parseHostedTransactionFixture(unknownPage)).toThrow(/unknown lineage/);
  });
});
