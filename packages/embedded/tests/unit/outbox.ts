import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  acknowledge,
  classifyOuterRetry,
  installTerminal,
  retireBatch,
  type AcknowledgementIntent,
  type CrashPoint,
  type TerminalKind,
  type TransportResponse,
} from "../../src/kernel/outbox.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../protocol/crdt/v1/hosted/durability.json", import.meta.url),
    "utf8",
  ),
) as {
  decisions: Record<string, unknown>;
  localTransitionCases: {
    name: string;
    terminal: TerminalKind;
    crashAfter: CrashPoint;
    expected: { envelope: boolean; outcome: boolean; intent: boolean };
  }[];
  acknowledgementCases: {
    name: string;
    intent: AcknowledgementIntent;
    host: AcknowledgementIntent | null;
    callAuthenticatedAs: string | null;
    response: TransportResponse;
    retirementCrash: boolean;
    expected: { outcome: string; hostSettlement: boolean; localIntent: boolean };
  }[];
  outerRetryCases: {
    name: string;
    stored: any;
    attempt: any;
    expected: { outcome: string; effectExecutions: number };
  }[];
  batchCase: {
    intents: string[];
    responses: { intent: string; outcome: any }[];
    expectedRemaining: string[];
  };
};

describe("installing a terminal outcome locally", () => {
  for (const scenario of corpus.localTransitionCases) {
    it(scenario.name, () => {
      expect(installTerminal(scenario.terminal, scenario.crashAfter)).toEqual(scenario.expected);
    });
  }

  it("never leaves the one state the design refuses", () => {
    // An envelope removed while no intent was recorded would strand work with nothing to
    // acknowledge it. Every crash point must roll back to the replayable envelope.
    for (const crash of ["outcome", "intent", "envelopeRemoval"] as const) {
      const state = installTerminal("applied", crash);
      expect(state.envelope, crash).toBe(true);
      expect(state.intent, crash).toBe(false);
    }
    // And a committed transition removes the envelope only alongside the intent that replaces it.
    const committed = installTerminal("applied", "none");
    expect(committed.envelope).toBe(false);
    expect(committed.intent).toBe(true);
  });

  it("does not depend on which terminal verdict it is installing", () => {
    // Applied and refused are both authoritative answers, so both retire the envelope. Treating a
    // refusal as if it were transient would replay work the deployment has already refused.
    expect(installTerminal("applied", "none")).toEqual(installTerminal("refused", "none"));
  });
});

describe("acknowledging a hosted settlement", () => {
  for (const scenario of corpus.acknowledgementCases) {
    it(scenario.name, async () => {
      const result = await acknowledge(
        scenario.intent,
        scenario.host,
        scenario.callAuthenticatedAs,
        scenario.response,
        scenario.retirementCrash,
      );
      expect(result).toEqual(scenario.expected);
    });
  }

  it("retires the intent only on an authoritative answer", async () => {
    const retiring = corpus.acknowledgementCases.filter(
      (scenario) => !scenario.expected.localIntent,
    );
    expect(retiring.length).toBeGreaterThan(0);
    // Exactly two answers are authoritative: the host deleted it, or the host proved it absent.
    expect([...new Set(retiring.map((scenario) => scenario.expected.outcome))].sort()).toEqual([
      "absent",
      "deleted",
    ]);
  });

  it("keeps the intent whenever the settlement's fate is unknown", async () => {
    // A transport failure and an unauthenticated call both leave the host's state unobserved, and
    // a malformed response leaves it observed-but-unread. None may retire anything.
    for (const outcome of ["transportFailure", "unauthenticated", "malformedResponse"]) {
      const scenario = corpus.acknowledgementCases.find(
        (each) => each.expected.outcome === outcome,
      );
      expect(scenario, outcome).toBeDefined();
      expect(scenario!.expected.localIntent, outcome).toBe(true);
    }
  });

  it("keeps both sides when the settlement was earned by other bytes or another owner", async () => {
    for (const outcome of ["fingerprintConflict", "ownerConflict"]) {
      const scenario = corpus.acknowledgementCases.find(
        (each) => each.expected.outcome === outcome,
      )!;
      expect(scenario.expected).toMatchObject({ hostSettlement: true, localIntent: true });
    }
  });
});

describe("a batch of acknowledgements", () => {
  it("joins responses to intents by identity, not by arrival order", () => {
    const { intents, responses, expectedRemaining } = corpus.batchCase;
    expect(retireBatch(intents, responses)).toEqual(expectedRemaining);
    // The responses arrive reversed, which is what makes positional matching wrong here: it would
    // retire the intent whose settlement still stands and keep the one already deleted.
    expect(responses.map((response) => response.intent)).not.toEqual(intents);
    const positional = intents.filter((_unused, index) => responses[index]!.outcome !== "deleted");
    expect(positional).not.toEqual(expectedRemaining);
  });
});

describe("classifying an outer retry", () => {
  for (const scenario of corpus.outerRetryCases) {
    it(scenario.name, async () => {
      expect(await classifyOuterRetry(scenario.stored, scenario.attempt)).toEqual(
        scenario.expected,
      );
    });
  }

  it("never re-executes ordinary effects, whatever it decides", () => {
    // The settlement is the answer, so no branch re-enters the handler that produced it.
    for (const scenario of corpus.outerRetryCases) {
      expect(scenario.expected.effectExecutions, scenario.name).toBe(0);
    }
  });
});

describe("the decisions this model is built on", () => {
  it("keeps no hosted body table and no pending-group rows", () => {
    // The local outbox is the sole durable owner of authored bytes until a terminal receipt lands.
    // A hosted copy would make the acknowledgement horizon meaningless.
    expect(corpus.decisions.hostedGroupBodyTable).toBe(false);
    expect(corpus.decisions.hostedPendingGroups).toBe(false);
  });

  it("retires no actor and treats a missing context as a private abort", () => {
    expect(corpus.decisions.actorRetirement).toBe("none-in-v1");
    expect(corpus.decisions.missingContext).toBe("private-abort-no-writes");
    // Acknowledgement is keyed by the complete intent, which is what the batch join relies on.
    expect(corpus.decisions.acknowledgementKeying).toBe("complete-intent-identity");
  });
});
