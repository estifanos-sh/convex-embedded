import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  classifyOuterRetry,
  deriveClockPatricia,
  deriveRepresentationGc,
  executeAcknowledgement,
  executeBatch,
  executeFeedFold,
  executeLocalTransition,
  executeTransaction,
  OrderingSubject,
  parseDurabilityFixture,
} from "./support/durability.js";

const fixtureUrl = new URL("../../../protocol/crdt/v1/hosted/durability.json", import.meta.url);
const raw = JSON.parse(readFileSync(fixtureUrl, "utf8")) as unknown;
const fixture = parseDurabilityFixture(raw);

describe("durable replay and acknowledgement contract", () => {
  it("pins the v1 storage and lifecycle decisions", () => {
    expect(fixture.decisions).toEqual({
      hostedGroupBodyTable: false,
      hostedPendingGroups: false,
      actorRetirement: "none-in-v1",
      acknowledgementKeying: "complete-intent-identity",
      missingContext: "private-abort-no-writes",
    });
  });

  for (const testCase of fixture.orderingCases) {
    it(testCase.name, () => {
      let subject = new OrderingSubject(testCase, fixture.lineages);
      for (const step of testCase.steps) {
        switch (step.type) {
          case "eligible":
            expect(subject.eligible()).toEqual(step.expected);
            break;
          case "submit":
            expect(subject.submit(step.envelope as string)).toBe(step.expected);
            break;
          case "offer":
            expect(subject.offer(step.envelope as string, step.loseResponse as boolean)).toBe(
              step.expected,
            );
            break;
          case "installReceipt":
            expect(subject.installReceipt(step.envelope as string)).toBe(step.expected);
            break;
          case "installRefusal":
            expect(subject.installRefusal(step.envelope as string)).toBe(step.expected);
            break;
          case "hostState":
            expect(subject.hostState()).toEqual(step.expected);
            break;
          case "schedulerState":
            expect(subject.schedulerState()).toEqual(step.expected);
            break;
          case "reopen":
            subject = subject.reopen();
            break;
          default:
            throw new Error(`unknown ordering step ${String(step.type)}`);
        }
      }
    });
  }

  for (const testCase of fixture.transactionCases) {
    it(testCase.name, () => {
      expect(executeTransaction(testCase, fixture.fixtureLimits, fixture.lineages)).toEqual(
        testCase.expected,
      );
    });
  }

  for (const testCase of fixture.localTransitionCases) {
    it(testCase.name, () => {
      expect(executeLocalTransition(testCase)).toEqual(testCase.expected);
    });
  }

  for (const testCase of fixture.outerRetryCases) {
    it(testCase.name, () => {
      expect(classifyOuterRetry(testCase)).toEqual(testCase.expected);
    });
  }

  for (const testCase of fixture.acknowledgementCases) {
    it(testCase.name, () => {
      expect(executeAcknowledgement(testCase)).toEqual(testCase.expected);
    });
  }

  for (const testCase of fixture.feedFoldCases) {
    it(testCase.name, () => {
      const actual = executeFeedFold(testCase);
      expect(actual.attempts).toEqual(testCase.attempts.map(({ expected }) => expected));
      expect(actual.final).toEqual(testCase.expectedFinal);
    });
  }

  it(fixture.representationGcCase.name, () => {
    expect(deriveRepresentationGc(fixture.representationGcCase)).toEqual(
      fixture.representationGcCase.expected,
    );
    for (const mutant of fixture.representationGcCase.mutants) {
      if (
        mutant === "malformedRemovalCursor" ||
        mutant === "preorderDeletesParent" ||
        mutant === "cursorDepthOverflow" ||
        mutant === "ignorePins" ||
        mutant === "missConcurrentPin"
      )
        expect(() => deriveRepresentationGc(fixture.representationGcCase, mutant)).toThrow();
      else
        expect(deriveRepresentationGc(fixture.representationGcCase, mutant)).not.toEqual(
          fixture.representationGcCase.expected,
        );
    }
  });

  it(
    fixture.clockPatriciaCase.name,
    () => {
      expect(deriveClockPatricia(fixture.clockPatriciaCase)).toEqual(
        fixture.clockPatriciaCase.expected,
      );
      for (const mutant of fixture.clockPatriciaCase.mutants) {
        if (mutant === "fakeSummary" || mutant === "corruptNode" || mutant === "corruptDeepNode")
          expect(() => deriveClockPatricia(fixture.clockPatriciaCase, mutant)).toThrow(
            "summary verification",
          );
        else
          expect(deriveClockPatricia(fixture.clockPatriciaCase, mutant)).not.toEqual(
            fixture.clockPatriciaCase.expected,
          );
      }
    },
    30_000,
  );

  it("never removes a feed entry beyond the complete retained base", () => {
    const testCase = structuredClone(fixture.feedFoldCases[0]!);
    testCase.initial.feed[0]!.committedAt = "3";
    testCase.attempts.length = 1;
    expect(executeFeedFold(testCase).attempts[0]).toEqual({
      outcome: "compactionSkipped",
      readFeedIds: ["feed-1"],
      removedRecordKinds: [],
      documentsWritten: 0,
      documentsDeleted: 0,
    });
  });

  it("never removes a feed entry through an unresolved base or missing settlement", () => {
    const missingRoot = structuredClone(fixture.feedFoldCases[0]!);
    missingRoot.initial.availableRootHashes.pop();
    missingRoot.attempts.length = 1;
    expect(executeFeedFold(missingRoot).attempts[0]!.documentsDeleted).toBe(0);

    const missingSettlement = structuredClone(fixture.feedFoldCases[0]!);
    missingSettlement.initial.settlementIds.shift();
    missingSettlement.attempts.length = 1;
    expect(executeFeedFold(missingSettlement).attempts[0]!.documentsDeleted).toBe(0);
  });

  it("keeps fold choices mutually exclusive and never accepts a second removal target", () => {
    const invalid = structuredClone(raw) as any;
    invalid.feedFoldCases[0].attempts[0].checkpointRemovalId = "checkpoint-1";
    expect(() => parseDurabilityFixture(invalid)).toThrow(/checkpointRemovalId is not allowed/);
  });

  it("rejects commit timestamps outside Convex's positive int64 domain", () => {
    for (const mutate of [
      (value: any) => (value.feedFoldCases[0].initial.feed[0].committedAt = "0"),
      (value: any) =>
        (value.feedFoldCases[0].attempts[0].checkpoint.throughCommitTs = "9223372036854775808"),
      (value: any) => (value.representationGcCase.pins[0].cutCommitTs = "9223372036854775808"),
    ]) {
      const invalid = structuredClone(raw) as any;
      mutate(invalid);
      expect(() => parseDurabilityFixture(invalid)).toThrow(/positive Convex int64 commitTs/);
    }
  });

  it("derives exact retry from the committed fold state", () => {
    const invalid = structuredClone(fixture.feedFoldCases[0]!);
    invalid.attempts[2]!.checkpoint.rootHashes.reverse();
    expect(() => executeFeedFold(invalid)).toThrow(/does not match committed publication/);
  });

  it(fixture.batchCase.name, () => {
    expect(executeBatch(fixture.batchCase)).toEqual(fixture.batchCase.expectedRemaining);
  });

  it("rejects caller-supplied metrics instead of trusting declared counters", () => {
    const invalid = structuredClone(raw) as any;
    invalid.transactionCases[0].bundle.metrics = {
      members: 0,
      bodyBytes: 0,
      distinctContainers: 0,
    };
    expect(() => parseDurabilityFixture(invalid)).toThrow(/bundle\.metrics is not allowed/);

    const containers = structuredClone(raw) as any;
    containers.transactionCases[0].bundle.members[0].containers = ["forged"];
    expect(() => parseDurabilityFixture(containers)).toThrow(/containers is not allowed/);
  });

  it("rejects caller-controlled authentication and owner annotations", () => {
    const auth = structuredClone(raw) as any;
    auth.transactionCases[0].bundle.authenticatedAs = "https://issuer.example|user:forged";
    expect(() => parseDurabilityFixture(auth)).toThrow(/authenticatedAs is not allowed/);

    const identity = structuredClone(raw) as any;
    identity.transactionCases[0].bundle.identityKey = "ik1_forged";
    expect(() => parseDurabilityFixture(identity)).toThrow(/identityKey is not allowed/);

    const owner = structuredClone(raw) as any;
    owner.transactionCases[0].bundle.outerOwner = "oo1_forged";
    expect(() => parseDurabilityFixture(owner)).toThrow(/outerOwner is not allowed/);
  });

  it("does not infer same-actor eligibility from counter minus one", () => {
    expect(new OrderingSubject(fixture.orderingCases[1]!, fixture.lineages).eligible()).toEqual([
      "alice-ten",
    ]);
  });

  it("does not publish a handler that reorders its canonical members", () => {
    const testCase = structuredClone(fixture.transactionCases[0]!);
    testCase.bundle.handler.reached.reverse();
    expect(executeTransaction(testCase, fixture.fixtureLimits, fixture.lineages)).toMatchObject({
      outcome: "applicationRefused",
      state: { groups: 0, actors: 0, ordinaryWrites: 0, schedules: 0, uploads: 0 },
    });
  });

  it("does not retire a conflicting batch item by response position", () => {
    const positional = fixture.batchCase.responses.map((response) => response.outcome);
    expect(positional).toEqual(["fingerprintConflict", "deleted"]);
    expect(executeBatch(fixture.batchCase)).toEqual(["intent-b"]);
  });
});
