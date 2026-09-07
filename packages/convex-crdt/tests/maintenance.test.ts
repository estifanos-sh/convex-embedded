import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { parseManifest } from "../src/conformance.js";
import { parseMaintenanceScenario, type MaintenanceScenario } from "./support/maintenance.js";
import { MaintenanceSubject } from "./support/maintenance-subject.js";
import { encodeGroup } from "./support/reference-codec.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const manifest = parseManifest(
  JSON.parse(readFileSync(new URL("manifest.json", protocol), "utf8")) as unknown,
);

function readScenario(path: string): MaintenanceScenario {
  return parseMaintenanceScenario(
    JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as unknown,
  );
}

function attemptBytes(scenario: MaintenanceScenario, id: string): Uint8Array {
  const attempt = scenario.attempts.find((candidate) => candidate.id === id);
  if (attempt === undefined) throw new Error("unknown maintenance attempt " + id);
  return encodeGroup(attempt.group);
}

describe("normative maintenance transitions", () => {
  for (const { path } of manifest.maintenance) {
    it(path, () => {
      const scenario = readScenario(path);
      for (const law of scenario.laws) expect(manifest.laws).toContain(law);
      let subject = new MaintenanceSubject(scenario);
      for (const step of scenario.steps) {
        if (step.type === "deliver") {
          expect(attemptBytes(scenario, step.attempt)).toBeInstanceOf(Uint8Array);
          expect(subject.deliver(attemptBytes(scenario, step.attempt))).toEqual(step.expected);
        } else if (step.type === "maintain") {
          expect(subject.maintain(step.command)).toEqual(step.expected);
        } else if (step.type === "observe") {
          expect(subject.observe()).toEqual(step.expected);
        } else {
          subject = subject.reopen();
        }
      }
    });
  }
});

it("strict maintenance decoding rejects unknown fields and non-antichain frontiers", () => {
  const file = manifest.maintenance.find(({ path }) =>
    path.endsWith("checkpoint-future-suffix.json"),
  );
  if (file === undefined) throw new Error("checkpoint fixture is not manifested");
  const unknown = structuredClone(readScenario(file.path)) as unknown as Record<string, unknown>;
  unknown.extra = true;
  expect(() => parseMaintenanceScenario(unknown)).toThrow(/extra is not allowed/);

  const nonAntichain = JSON.parse(readFileSync(new URL(file.path, protocol), "utf8")) as {
    steps: {
      type: string;
      command?: { kind?: string; id?: string; through?: string[] };
    }[];
  };
  const checkpoint = nonAntichain.steps.find(
    (step) =>
      step.type === "maintain" && step.command?.kind === "checkpoint" && step.command.id === "cp:1",
  );
  if (checkpoint?.command?.kind !== "checkpoint" || checkpoint.command.through === undefined) {
    throw new Error("checkpoint witness is missing");
  }
  checkpoint.command.through = ["alice:1", "alice:2"];
  expect(() => parseMaintenanceScenario(nonAntichain)).toThrow(/causal antichain/);
});

it.each([
  ["zero", []],
  [
    "two",
    [
      { id: "items", kind: "sequence" },
      { id: "other", kind: "count" },
    ],
  ],
])("strict maintenance decoding rejects %s schema roots", (_name, containers) => {
  const file = manifest.maintenance.find(({ path }) =>
    path.endsWith("checkpoint-future-suffix.json"),
  );
  if (file === undefined) throw new Error("checkpoint fixture is not manifested");
  const scenario = structuredClone(readScenario(file.path)) as unknown as Record<string, unknown>;
  scenario.containers = containers;
  expect(() => parseMaintenanceScenario(scenario)).toThrow(/must contain exactly one root/);
});

it("strict maintenance decoding rejects a later-epoch dependency cycle", () => {
  const file = manifest.maintenance.find(({ path }) =>
    path.endsWith("rev-restore-stale-epoch.json"),
  );
  if (file === undefined) throw new Error("restore fixture is not manifested");
  const cyclic = structuredClone(readScenario(file.path));
  const bob = cyclic.attempts.find(({ id }) => id === "epoch-2-suffix")?.group;
  const adam = cyclic.attempts.find(({ id }) => id === "suffix-register")?.group;
  if (bob === undefined || adam === undefined) throw new Error("restore suffix witnesses missing");
  bob.dependencyGroupIds = [adam.id];
  adam.dependencyGroupIds = [bob.id];
  expect(() => parseMaintenanceScenario(cyclic)).toThrow(/causal cycle/);
});

it.each(["replicaRetire", "visibilityHorizon"])(
  "strict maintenance decoding rejects removed v1 %s commands",
  (kind) => {
    const file = manifest.maintenance.find(({ path }) =>
      path.endsWith("idempotency-rejections.json"),
    );
    if (file === undefined) throw new Error("idempotency fixture is not manifested");
    const scenario = JSON.parse(readFileSync(new URL(file.path, protocol), "utf8")) as {
      steps: Record<string, unknown>[];
    };
    const step = scenario.steps.find((candidate) => candidate.type === "maintain");
    if (step === undefined) throw new Error("maintenance command witness is missing");
    step.command = { kind };
    expect(() => parseMaintenanceScenario(scenario)).toThrow(/kind is unknown/);
  },
);

it("strict maintenance decoding rejects the removed visibilityExpired disposition", () => {
  const file = manifest.maintenance.find(({ path }) =>
    path.endsWith("idempotency-rejections.json"),
  );
  if (file === undefined) throw new Error("idempotency fixture is not manifested");
  const scenario = JSON.parse(readFileSync(new URL(file.path, protocol), "utf8")) as {
    steps: Record<string, unknown>[];
  };
  const step = scenario.steps.find(
    (candidate) =>
      candidate.type === "maintain" &&
      (candidate.expected as { status?: string } | undefined)?.status === "rejected",
  );
  if (step === undefined) throw new Error("maintenance rejection witness is missing");
  step.expected = { status: "rejected", code: "visibilityExpired" };
  expect(() => parseMaintenanceScenario(scenario)).toThrow(/code is unknown/);
});

it("accepted, formerly-pending, and checkpointed prefixes accept the same future suffix", () => {
  const file = manifest.maintenance.find(({ path }) =>
    path.endsWith("checkpoint-future-suffix.json"),
  );
  if (file === undefined) throw new Error("checkpoint future-suffix fixture is not manifested");
  const scenario = readScenario(file.path);

  let accepted = new MaintenanceSubject(scenario);
  expect(accepted.deliver(attemptBytes(scenario, "a"))).toEqual({
    status: "applied",
    activated: [],
  });
  expect(accepted.deliver(attemptBytes(scenario, "b"))).toEqual({
    status: "applied",
    activated: [],
  });
  accepted = accepted.reopen();

  let formerlyPending = new MaintenanceSubject(scenario);
  expect(formerlyPending.deliver(attemptBytes(scenario, "b"))).toEqual({ status: "pending" });
  formerlyPending = formerlyPending.reopen();
  expect(formerlyPending.deliver(attemptBytes(scenario, "a"))).toEqual({
    status: "applied",
    activated: ["alice:2"],
  });
  formerlyPending = formerlyPending.reopen();

  let checkpointed = new MaintenanceSubject(scenario);
  checkpointed.deliver(attemptBytes(scenario, "a"));
  checkpointed.deliver(attemptBytes(scenario, "b"));
  expect(
    checkpointed.maintain({ kind: "checkpoint", id: "cp:relational", through: ["alice:2"] }),
  ).toEqual({ status: "applied" });
  expect(
    checkpointed.maintain({
      kind: "collect",
      checkpoint: "cp:relational",
      through: ["alice:2"],
    }),
  ).toEqual({
    status: "collected",
    retained: ["visibility:alice:1", "visibility:alice:2"],
  });
  checkpointed = checkpointed.reopen();

  expect(formerlyPending.observe()).toEqual(accepted.observe());
  expect(checkpointed.observe()).toEqual(accepted.observe());

  const subjects = [accepted, formerlyPending, checkpointed];
  const suffixOutcomes = subjects.map((subject) => subject.deliver(attemptBytes(scenario, "x")));
  expect(suffixOutcomes).toEqual([
    { status: "applied", activated: [] },
    { status: "applied", activated: [] },
    { status: "applied", activated: [] },
  ]);
  expect(subjects[1]!.observe()).toEqual(subjects[0]!.observe());
  expect(subjects[2]!.observe()).toEqual(subjects[0]!.observe());

  const reopened = subjects.map((subject) => subject.reopen());
  expect(reopened.map((subject) => subject.deliver(attemptBytes(scenario, "a")))).toEqual([
    { status: "duplicate", settlement: "applied" },
    { status: "duplicate", settlement: "applied" },
    { status: "duplicate", settlement: "applied" },
  ]);
  expect(
    reopened.map((subject) => subject.deliver(attemptBytes(scenario, "conflicting-a"))),
  ).toEqual([
    { status: "rejected", code: "identityConflict" },
    { status: "rejected", code: "identityConflict" },
    { status: "rejected", code: "identityConflict" },
  ]);
});
