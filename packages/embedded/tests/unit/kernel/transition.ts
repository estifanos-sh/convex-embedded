import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { Field, type Command } from "../../../src/kernel/transition.js";
import { type Container, type Group } from "../../../src/kernel/merge.js";

const protocol = new URL("../../../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): any => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));
const manifest = readJson("manifest.json") as {
  maintenance: { path: string }[];
  transitions: { path: string }[];
};

type Fixture = {
  name: string;
  laws: string[];
  initialEpoch?: string;
  epoch?: string;
  containers: Container[];
  attempts: { id: string; group: Group }[];
  steps: {
    type: "deliver" | "maintain" | "observe" | "reopen";
    attempt?: string;
    command?: Command;
    expected?: Record<string, unknown>;
  }[];
};

const paths = [...manifest.transitions, ...manifest.maintenance]
  .map((entry) => entry.path)
  .filter((path) => {
    const fixture = readJson(path) as { format?: string };
    return (
      fixture.format === "convex-crdt-maintenance-transition/v1" || path.includes("transitions/")
    );
  });

describe("delivery and maintenance transitions", () => {
  for (const path of paths) {
    const fixture = readJson(path) as Fixture;
    it(`${path}: ${fixture.name}`, async () => {
      const attempts = new Map(fixture.attempts.map((attempt) => [attempt.id, attempt.group]));
      const field = new Field(fixture.containers, fixture.initialEpoch ?? fixture.epoch!);

      for (const [index, step] of fixture.steps.entries()) {
        const at = `${path} step ${index} (${step.type})`;
        if (step.type === "deliver") {
          const group = attempts.get(step.attempt!);
          expect(group, at).toBeDefined();
          expect(field.deliver(group!), at).toMatchObject(step.expected!);
        } else if (step.type === "maintain") {
          expect(field.maintain(step.command!), at).toMatchObject(step.expected!);
        } else if (step.type === "observe") {
          expect(await field.observe(), at).toEqual(step.expected);
        } else {
          field.reopen();
        }
      }
    });
  }

  it("covers every registered maintenance and transition fixture", () => {
    expect(paths.length).toBeGreaterThanOrEqual(9);
  });
});

describe("what a settlement outlives", () => {
  const delivery = readJson("transitions/delivery.json") as Fixture;
  const open = () => {
    const attempts = new Map(delivery.attempts.map((attempt) => [attempt.id, attempt.group]));
    return {
      field: new Field(delivery.containers, delivery.initialEpoch ?? delivery.epoch!),
      attempts,
    };
  };

  it("answers a settled identity before it looks at the epoch", () => {
    // A retry crossing a restore must get its original answer back. Checking the epoch first would
    // turn every settled group into a stale one the moment the field moved on.
    const { field, attempts } = open();
    field.deliver(attempts.get("parent")!);
    field.deliver(attempts.get("child")!);
    expect(field.deliver(attempts.get("stale")!)).toMatchObject({ code: "staleEpoch" });
    expect(field.deliver(attempts.get("stale")!)).toMatchObject({
      status: "duplicate",
      settlement: "rejected",
      code: "staleEpoch",
    });
  });

  it("refuses a different group claiming a settled identity", () => {
    // Not an update: accepting it would rewrite history peers have already merged.
    const { field, attempts } = open();
    field.deliver(attempts.get("parent")!);
    field.deliver(attempts.get("child")!);
    expect(field.deliver(attempts.get("conflicting-child")!)).toEqual({
      status: "rejected",
      code: "identityConflict",
    });
  });

  it("holds an early group rather than refusing it", async () => {
    const { field, attempts } = open();
    expect(field.deliver(attempts.get("child")!)).toEqual({ status: "pending" });
    // Nothing is settled while it waits, so it is still free to apply.
    expect((await field.observe()).value).toMatchObject({ assigned: false });
    expect(field.deliver(attempts.get("parent")!)).toEqual({
      status: "applied",
      activated: ["alice:1"],
    });
    expect((await field.observe()).value).toMatchObject({ assigned: true });
  });

  it("keeps a pending group across a reopen", async () => {
    // A durable arrival, not in-flight work: the peer that sent it has no reason to send it again.
    const { field, attempts } = open();
    field.deliver(attempts.get("child")!);
    field.reopen();
    expect(field.deliver(attempts.get("parent")!)).toEqual({
      status: "applied",
      activated: ["alice:1"],
    });
  });
});

describe("what a restore changes", () => {
  const fixture = readJson("maintenance/rev-restore-stale-epoch.json") as Fixture;

  it("makes an old-epoch pending group stale without disturbing settlements", () => {
    const attempts = new Map(fixture.attempts.map((attempt) => [attempt.id, attempt.group]));
    const field = new Field(fixture.containers, fixture.initialEpoch!);
    field.deliver(attempts.get("setup")!);
    field.deliver(attempts.get("a")!);
    field.deliver(attempts.get("old-child")!);
    field.maintain({ kind: "revisionCreate", revision: "r:A" });

    const restored = field.maintain({ kind: "restore", revision: "r:A", nextEpoch: "2" });
    expect(restored).toMatchObject({ status: "restored", from: "1", to: "2" });
    // The group that was waiting was authored against a history the field no longer has.
    expect(field.deliver(attempts.get("old-child")!)).toMatchObject({ code: "staleEpoch" });
    // The group that had settled keeps its answer: it was true when it was given.
    expect(field.deliver(attempts.get("a")!)).toMatchObject({
      status: "duplicate",
      settlement: "applied",
    });
  });

  it("drops the groups a restore stranded rather than holding them forever", () => {
    // They can never become applicable: their epoch no longer exists. Holding them would grow the
    // field without bound, and nothing would ever drain them.
    const attempts = new Map(fixture.attempts.map((attempt) => [attempt.id, attempt.group]));
    const field = new Field(fixture.containers, fixture.initialEpoch!);
    field.deliver(attempts.get("setup")!);
    field.deliver(attempts.get("old-child")!);
    expect(field.held).toEqual(["old:2"]);

    field.maintain({ kind: "revisionCreate", revision: "r:A" });
    field.maintain({ kind: "restore", revision: "r:A", nextEpoch: "2" });
    expect(field.held).toEqual([]);
  });

  it("refuses to remove the revision the field is restored through", () => {
    const field = new Field(fixture.containers, fixture.initialEpoch!);
    field.maintain({ kind: "revisionCreate", revision: "r:A" });
    expect(field.maintain({ kind: "revisionRemove", revision: "r:A" })).toEqual({
      status: "applied",
    });
    field.maintain({ kind: "revisionCreate", revision: "r:B" });
    field.maintain({ kind: "restore", revision: "r:B", nextEpoch: "2" });
    // It is the origin the present state is defined against.
    expect(field.maintain({ kind: "revisionRemove", revision: "r:B" })).toEqual({
      status: "rejected",
      code: "revisionActive",
    });
  });
});
