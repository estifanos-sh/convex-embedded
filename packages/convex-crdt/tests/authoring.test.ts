import { describe, expect, it } from "vitest";

import type { CanonicalValue, Container, Group, Operation } from "../src/conformance.js";
import { TestAuthoringSubject } from "./support/authoring.js";
import { evaluateReference } from "./support/reference.js";

const stringValue = (value: string): CanonicalValue => ({ type: "string", value });

const containers: Container[] = [
  { id: "value", kind: "register" },
  { id: "count", kind: "count" },
  { id: "tags", kind: "set" },
  { id: "props", kind: "map" },
  { id: "items", kind: "sequence" },
  { id: "body", kind: "text" },
  { id: "outline", kind: "tree" },
];

function remote(
  actorId: string,
  counter: string,
  dependencyGroupIds: string[],
  operations: Operation[],
): Group {
  return {
    id: `${actorId}:${counter}`,
    actorId,
    counter,
    epoch: "1",
    dependencyGroupIds,
    operations,
  };
}

function operation<T extends Operation["type"]>(
  group: Group,
  type: T,
): Extract<Operation, { type: T }> {
  const found = group.operations.find(
    (candidate): candidate is Extract<Operation, { type: T }> => candidate.type === type,
  );
  if (found === undefined) throw new TypeError(`group ${group.id} has no ${type} operation`);
  return found;
}

describe("test-only client authoring contract", () => {
  it("captures an exact sorted frontier and excludes deliveries after begin", () => {
    const base = remote(
      "base",
      "1",
      [],
      [{ type: "countAdd", id: "base:1:0", containerId: "count", delta: "1" }],
    );
    const zed = remote(
      "zed",
      "1",
      ["base:1"],
      [{ type: "countAdd", id: "zed:1:0", containerId: "count", delta: "1" }],
    );
    const alpha = remote(
      "alpha",
      "1",
      ["base:1"],
      [{ type: "countAdd", id: "alpha:1:0", containerId: "count", delta: "1" }],
    );
    const subject = new TestAuthoringSubject("local", "1", containers, [base, zed, alpha]);

    const transaction = subject.begin();
    const late = remote(
      "late",
      "1",
      ["alpha:1"],
      [{ type: "countAdd", id: "late:1:0", containerId: "count", delta: "1" }],
    );
    subject.ingest(late);
    transaction.countAdd("count", "5");
    const authored = transaction.commit();

    expect(authored.dependencyGroupIds).toEqual(["alpha:1", "zed:1"]);
    expect(authored.dependencyGroupIds).not.toContain("late:1");
    expect(subject.state().frontier).toEqual(["late:1", "local:1"]);

    const next = subject.begin();
    next.countAdd("count", "1");
    expect(next.commit().dependencyGroupIds).toEqual(["late:1", "local:1"]);
  });

  it("reserves permanent gaps and publishes a multi-containerId group atomically", () => {
    const subject = new TestAuthoringSubject("local", "1", containers);

    subject.begin().abort();

    const refused = subject.begin();
    refused.countAdd("count", "9");
    expect(() => refused.textRange("body", 0, 1)).toThrowError("text range [0, 1) is out of range");
    expect(() => refused.commit()).toThrowError("text range [0, 1) is out of range");

    const committed = subject.begin();
    committed.countAdd("count", "2");
    committed.registerAssign("value", stringValue("kept"));
    const group = committed.commit();

    expect(group.id).toBe("local:3");
    expect(group.operations.map(({ id }) => id)).toEqual(["local:3:0", "local:3:1"]);
    expect(new Set(group.operations.map(({ id }) => id.split(":")[1]))).toEqual(new Set(["3"]));
    expect(subject.state()).toMatchObject({ nextCounter: "4", gaps: ["1", "2"] });
    expect(subject.state().groups.filter(({ actorId }) => actorId === "local")).toEqual([group]);

    const reopened = subject.reopen();
    expect(reopened.state()).toMatchObject({ nextCounter: "4", gaps: ["1", "2"] });
    const afterReopen = reopened.begin();
    afterReopen.countAdd("count", "1");
    expect(afterReopen.commit().id).toBe("local:4");
  });

  it("captures a stable sequence placement rather than a mutable numeric index", () => {
    const seed = remote(
      "seed",
      "1",
      [],
      [
        {
          type: "sequenceInsert",
          id: "seed:1:0",
          containerId: "items",
          elementId: "seed:1:0",
          afterPositionId: null,
          value: stringValue("A"),
        },
        {
          type: "sequenceInsert",
          id: "seed:1:1",
          containerId: "items",
          elementId: "seed:1:1",
          afterPositionId: "seed:1:0",
          value: stringValue("B"),
        },
      ],
    );
    const subject = new TestAuthoringSubject("local", "1", containers, [seed]);
    const transaction = subject.begin();
    const cursor = transaction.sequenceCursor("items", 1);

    subject.ingest(
      remote(
        "remote",
        "1",
        ["seed:1"],
        [
          {
            type: "sequenceInsert",
            id: "remote:1:0",
            containerId: "items",
            elementId: "remote:1:0",
            afterPositionId: "seed:1:0",
            value: stringValue("X"),
          },
        ],
      ),
    );
    transaction.sequenceInsert(cursor, stringValue("Y"));
    const group = transaction.commit();

    expect(cursor).toEqual({ containerId: "items", afterPositionId: "seed:1:0" });
    expect(group.dependencyGroupIds).toEqual(["seed:1"]);
    expect(operation(group, "sequenceInsert").afterPositionId).toBe("seed:1:0");
  });

  it("authors set and map retractions without exposing derived coverage", () => {
    const red = stringValue("red");
    const groups = [
      remote("a", "1", [], [{ type: "setAdd", id: "a:1:0", containerId: "tags", value: red }]),
      remote("b", "1", [], [{ type: "setAdd", id: "b:1:0", containerId: "tags", value: red }]),
      remote(
        "c",
        "1",
        [],
        [
          {
            type: "mapAssign",
            id: "c:1:0",
            containerId: "props",
            key: "color",
            value: stringValue("blue"),
          },
        ],
      ),
      remote(
        "d",
        "1",
        [],
        [
          {
            type: "mapAssign",
            id: "d:1:0",
            containerId: "props",
            key: "color",
            value: stringValue("green"),
          },
        ],
      ),
    ];
    const subject = new TestAuthoringSubject("local", "1", containers, groups);
    const transaction = subject.begin();
    transaction.setAdd("tags", red);
    transaction.setRetract("tags", red);
    transaction.mapAssign("props", "color", stringValue("local"));
    transaction.mapRetract("props", "color");
    const group = transaction.commit();

    expect(operation(group, "setRetract")).toEqual({
      type: "setRetract",
      id: "local:1:1",
      containerId: "tags",
      value: red,
    });
    expect(operation(group, "mapRetract")).toEqual({
      type: "mapRetract",
      id: "local:1:3",
      containerId: "props",
      key: "color",
    });
  });

  it("freezes the retraction author cut before a later remote contribution arrives", () => {
    const red = stringValue("red");
    const subject = new TestAuthoringSubject("local", "1", containers, [
      remote(
        "seed",
        "1",
        [],
        [{ type: "setAdd", id: "seed:1:0", containerId: "tags", value: red }],
      ),
    ]);
    const transaction = subject.begin();
    subject.ingest(
      remote(
        "remote",
        "1",
        ["seed:1"],
        [{ type: "setAdd", id: "remote:1:0", containerId: "tags", value: red }],
      ),
    );
    transaction.setRetract("tags", red);
    const group = transaction.commit();

    expect(group.dependencyGroupIds).toEqual(["seed:1"]);
    expect(group.operations[0]).toEqual({
      type: "setRetract",
      id: "local:1:0",
      containerId: "tags",
      value: red,
    });
    const groups = subject.state().groups;
    expect(
      evaluateReference(
        {
          format: "convex-crdt-scenario/v1",
          law: "set.observed-retraction",
          name: "frozen author cut",
          epoch: "1",
          containers,
          groups,
          deliveries: [groups.map(({ id }) => id)],
          prefixes: [],
          expected: {},
        },
        groups.map(({ id }) => id),
      ).tags,
    ).toEqual({ kind: "set", values: [red] });
  });

  it("captures text ranges in Unicode scalar identities for retraction and marks", () => {
    const seed = remote(
      "seed",
      "1",
      [],
      [
        {
          type: "textInsert",
          id: "seed:1:0",
          containerId: "body",
          afterScalarId: null,
          text: "A😀é",
        },
      ],
    );
    const subject = new TestAuthoringSubject("local", "1", containers, [seed]);
    const transaction = subject.begin();
    const cursor = transaction.textCursor("body", 2);
    const range = transaction.textRange("body", 1, 3);
    transaction.textMarkAssign(range, "bold", { type: "boolean", value: true });
    transaction.textMarkRetract(range, "comment");
    transaction.textRetract(range);
    transaction.textInsert(cursor, "!");
    const group = transaction.commit();

    expect(cursor).toEqual({ containerId: "body", afterScalarId: "seed:1:0/1" });
    expect(range).toEqual({
      containerId: "body",
      scalarIds: ["seed:1:0/1", "seed:1:0/2"],
    });
    expect(operation(group, "textMarkAssign").scalarIds).toEqual(range.scalarIds);
    expect(operation(group, "textMarkRetract").scalarIds).toEqual(range.scalarIds);
    expect(operation(group, "textRetract").scalarIds).toEqual(range.scalarIds);
    expect(group.operations.map(({ id }) => id)).toEqual([
      "local:1:0",
      "local:1:1",
      "local:1:2",
      "local:1:3",
    ]);
  });

  it("refuses a causally known tree cycle and rolls back earlier containerId work", () => {
    const seed = remote(
      "seed",
      "1",
      [],
      [
        {
          type: "treeInsert",
          id: "seed:1:0",
          containerId: "outline",
          nodeId: "seed:1:0",
          parentNodeId: null,
          afterPositionId: null,
          value: stringValue("A"),
        },
        {
          type: "treeInsert",
          id: "seed:1:1",
          containerId: "outline",
          nodeId: "seed:1:1",
          parentNodeId: "seed:1:0",
          afterPositionId: null,
          value: stringValue("B"),
        },
      ],
    );
    const subject = new TestAuthoringSubject("local", "1", containers, [seed]);
    const transaction = subject.begin();
    transaction.countAdd("count", "100");
    const underB = transaction.treeCursor("outline", "seed:1:1", 0);

    expect(() => transaction.treeMove(underB, "seed:1:0")).toThrowError(
      "tree move of seed:1:0 creates a known cycle",
    );
    expect(() => transaction.commit()).toThrowError("tree move of seed:1:0 creates a known cycle");
    expect(subject.state()).toMatchObject({ gaps: ["1"], undo: [], redo: [] });
    expect(subject.state().groups).toEqual([seed]);
  });

  it("authors undo and redo as visibility groups and clears redo only on ordinary commit", () => {
    const subject = new TestAuthoringSubject("local", "1", containers);
    const first = subject.begin();
    first.countAdd("count", "1");
    expect(first.commit().id).toBe("local:1");
    const second = subject.begin();
    second.countAdd("count", "2");
    expect(second.commit().id).toBe("local:2");

    const undo = subject.undo();
    expect(undo?.id).toBe("local:3");
    expect(undo && operation(undo, "groupVisibilityAssign")).toMatchObject({
      groupId: "local:2",
      visible: false,
    });
    expect(subject.state()).toMatchObject({ undo: ["local:1"], redo: ["local:2"] });

    subject.begin().abort();
    expect(subject.state()).toMatchObject({ gaps: ["4"], redo: ["local:2"] });

    const redo = subject.redo();
    expect(redo?.id).toBe("local:5");
    expect(redo && operation(redo, "groupVisibilityAssign")).toMatchObject({
      groupId: "local:2",
      visible: true,
    });
    expect(subject.state()).toMatchObject({ undo: ["local:1", "local:2"], redo: [] });

    expect(subject.undo()?.id).toBe("local:6");
    expect(subject.state().redo).toEqual(["local:2"]);
    const replacement = subject.begin();
    replacement.countAdd("count", "7");
    expect(replacement.commit().id).toBe("local:7");
    expect(subject.state()).toMatchObject({
      undo: ["local:1", "local:7"],
      redo: [],
      gaps: ["4"],
      nextCounter: "8",
    });
    expect(subject.redo()).toBeNull();
  });
});
