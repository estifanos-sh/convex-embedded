import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";

import { describe, expect, it } from "vitest";

import { identityKey, outerOwner } from "../../../src/kernel/identity.js";
import { Deployment, type Bundle, type Lineage } from "../../../src/kernel/transaction.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/transaction.json", import.meta.url),
    "utf8",
  ),
) as {
  identityVectors: {
    tokenIdentifier: string;
    replayId: string;
    identityKey: string;
    outerOwner: string;
  }[];
  cases: {
    name: string;
    initial: {
      lineages: Lineage[];
      groups: any[];
      settlements: any[];
      actors: any[];
      mappings: { lineage: string; finalKey: string }[];
      ordinaryEffects: number;
      bundles: Bundle[];
    };
    steps: any[];
  }[];
};

const rawIdentity = (key: string): Uint8Array =>
  Uint8Array.from(key.slice(4).match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

describe("hosted identity derivation", () => {
  for (const vector of corpus.identityVectors) {
    it(`derives the key and owner for ${vector.tokenIdentifier}`, async () => {
      const key = await identityKey(vector.tokenIdentifier);
      expect(key).toBe(vector.identityKey);
      expect(await outerOwner(rawIdentity(key), vector.replayId)).toBe(vector.outerOwner);
    });
  }

  it("makes the owner depend on both the principal and the replay", async () => {
    const vector = corpus.identityVectors[0]!;
    const key = await identityKey(vector.tokenIdentifier);
    // A different replay under the same principal, and the same replay under a different
    // principal, are different owners. Either collapsing would let one settlement stand in for
    // another mutation's idempotency.
    expect(await outerOwner(rawIdentity(key), `${vector.replayId}x`)).not.toBe(vector.outerOwner);
    const other = await identityKey(`${vector.tokenIdentifier}x`);
    expect(await outerOwner(rawIdentity(other), vector.replayId)).not.toBe(vector.outerOwner);
  });
});

/** The fixture's own fingerprint convention: the digest of the canonical bytes it declares. */
const derive = (fingerprint: { length: number; digest: string; bytesHex: string }) => {
  const bytes = Buffer.from(fingerprint.bytesHex, "hex");
  const digest = createHash("sha256").update(bytes).digest("hex");
  // Derived, not trusted: a subject that read the declared digest would agree with a fixture that
  // had the wrong one.
  expect(digest).toBe(fingerprint.digest);
  expect(bytes.length).toBe(fingerprint.length);
  return { length: fingerprint.length, digest };
};

const prepare = (value: any): any => {
  const copy: any = { ...value };
  if (copy.fingerprint !== undefined) copy.fingerprint = derive(copy.fingerprint);
  if (Array.isArray(copy.members)) copy.members = copy.members.map(prepare);
  return copy;
};

describe("hosted transaction admission", () => {
  for (const scenario of corpus.cases) {
    it(scenario.name, async () => {
      const initial = scenario.initial;
      const deployment = new Deployment({
        lineages: initial.lineages,
        groups: initial.groups.map(prepare),
        settlements: initial.settlements.map((each: any) => ({
          ...prepare(each),
          status: each.outcome,
        })),
        actors: initial.actors,
        mappings: initial.mappings,
        ordinaryEffects: initial.ordinaryEffects,
      });
      const bundles = new Map(initial.bundles.map((bundle) => [bundle.id, prepare(bundle)]));

      for (const [index, step] of scenario.steps.entries()) {
        const at = `${scenario.name} step ${index} (${step.type})`;
        if (step.type === "attempt") {
          const bundle = bundles.get(step.bundle);
          expect(bundle, at).toBeDefined();
          const result = await deployment.attempt(step.authenticatedAs, bundle!);
          expect(result, at).toMatchObject(step.expected);
        } else if (step.type === "acknowledge") {
          const result = await deployment.acknowledge(
            step.authenticatedAs,
            step.replayId,
            derive(step.fingerprint),
          );
          expect(result, at).toEqual(step.expected);
        } else if (step.type === "startRemoval") {
          const result = deployment.startRemoval(
            step.lineage,
            step.expectedEpoch,
            step.originalFieldId,
          );
          expect(result, at).toEqual(step.expected);
        } else if (step.type === "removePage") {
          expect(deployment.removePage(step.lineage, step.limit), at).toEqual(step.expected);
        } else if (step.type === "state") {
          expect(deployment.counts(), at).toEqual(step.expected);
        } else {
          throw new Error(`${at}: unknown step type`);
        }
      }
    });
  }
});

describe("an owner that already settled other bytes", () => {
  const scenario = corpus.cases.find((each) => each.name.startsWith("authenticated identity"))!;

  const open = () =>
    new Deployment({
      lineages: scenario.initial.lineages,
      groups: [],
      settlements: [],
      actors: [],
      mappings: [],
      ordinaryEffects: 0,
    });

  it("is an outer replay conflict, settled and not re-executed", async () => {
    // The fixture never presents one owner with two different bundles, so this path — the one
    // `law:replay-member-phases` calls an outer replay conflict before handler execution — is
    // unwitnessed by it.
    const first = prepare(scenario.initial.bundles[0]!);
    const deployment = open();
    expect((await deployment.attempt("https://issuer.example|user:alpha", first)).status).toBe(
      "applied",
    );
    const before = deployment.counts();

    // Same replay id, different authored bytes.
    const second = {
      ...first,
      fingerprint: { length: 32, digest: "f".repeat(64) },
      ordinaryEffects: 5,
    };
    const result = await deployment.attempt("https://issuer.example|user:alpha", second);
    expect(result).toMatchObject({ status: "rejected", scope: "outer", code: "identityConflict" });

    const after = deployment.counts();
    // The handler never ran, so no ordinary effect landed and no group was created — but the
    // conflict is itself settled, so repeating it does not re-enter the handler either.
    expect(after.ordinaryEffects).toBe(before.ordinaryEffects);
    expect(after.groups).toBe(before.groups);
    expect(after.settlements).toBe(before.settlements + 1);
  });

  it("still reproduces the original settlement for the bytes that earned it", async () => {
    const first = prepare(scenario.initial.bundles[0]!);
    const deployment = open();
    await deployment.attempt("https://issuer.example|user:alpha", first);
    // The exact retry is still a duplicate: a conflicting attempt does not displace what settled.
    expect(await deployment.attempt("https://issuer.example|user:alpha", first)).toEqual({
      status: "duplicate",
      settlement: "applied",
    });
  });
});

describe("what a rejected bundle leaves behind", () => {
  const scenario = corpus.cases.find((each) => each.name.startsWith("terminal member phases"))!;

  it("stores each admitted member's own code, and reproduces it for a later attempt", async () => {
    // The fixture checks how many groups a rejected bundle creates but not what they say, and the
    // difference matters: the failing member's row is the deployment's terminal verdict on that
    // group id, and an attempt that re-presents it must get that verdict back rather than a fresh
    // one. A different replay id is needed to reach the members at all — the same one is a
    // duplicate and never looks at them.
    const deployment = new Deployment({
      lineages: scenario.initial.lineages,
      groups: [],
      settlements: [],
      actors: [],
      mappings: [],
      ordinaryEffects: 0,
    });
    const failing = prepare(scenario.initial.bundles[0]!);
    await deployment.attempt("https://issuer.example|user:alpha", failing);

    const reached = new Set(failing.handler.reached.map((each: any) => each.groupId));
    const retry = {
      ...failing,
      replayId: `${failing.replayId}:again`,
      handler: { kind: "success", reached: failing.handler.reached },
      members: failing.members.filter((member: any) => reached.has(member.groupId)),
    };
    const result = await deployment.attempt("https://issuer.example|user:alpha", retry);

    expect(result).toMatchObject({ status: "applied" });
    // Each admitted member comes back as the row it settled as, read from the deployment rather
    // than from the fixture: the earlier one bundleRejected, the one the handler stopped at
    // carrying its own semantic code.
    expect(result.status).toBe("applied");
    const reproduced = result.status === "applied" ? result.members : [];
    expect(reproduced.map((member) => member.source)).toEqual(["existingGroup", "existingGroup"]);
    expect(reproduced.map((member) => member.code)).toEqual(["bundleRejected", "invalidGroup"]);
    expect(deployment.counts().groups).toBe(2);
  });
});
