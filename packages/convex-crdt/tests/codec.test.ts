import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  parseManifest,
  parseTransitionScenario,
  type CanonicalValue,
  type Group,
  type Operation,
} from "../src/conformance.js";
import {
  bytesFromHex,
  decodeGroup,
  encodeGroup,
  hexFromBytes,
  ReferenceCodecError,
  type ReferenceCodecErrorCode,
} from "./support/reference-codec.js";
import { ReferenceSubject } from "./support/subject.js";
import { deliverAttempt } from "./support/transition.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as unknown;
const manifest = parseManifest(readJson("manifest.json"));

type CodecVector = {
  format: "convex-crdt-codec-vector/v1";
  name: string;
  group: Group;
  canonicalHex: string;
};
type InvalidGroupBytes = {
  format: "convex-crdt-invalid/v1";
  name: string;
  entrypoint: "groupBytes";
  inputHex: string;
  expected: { code: ReferenceCodecErrorCode };
};

function codecVector(path: string): CodecVector {
  const vector = readJson(path) as CodecVector;
  expect(vector.format).toBe("convex-crdt-codec-vector/v1");
  return vector;
}

function invalidGroupBytes(path: string): InvalidGroupBytes {
  const vector = readJson(path) as InvalidGroupBytes;
  expect(vector.format).toBe("convex-crdt-invalid/v1");
  expect(vector.entrypoint).toBe("groupBytes");
  return vector;
}

function groupWithDependencies(dependencyGroupIds: string[]): Group {
  return {
    id: "a:1",
    actorId: "a",
    counter: "1",
    epoch: "1",
    dependencyGroupIds,
    operations: [],
  };
}

function groupWithScalars(scalarIds: string[]): Group {
  return {
    ...groupWithDependencies([]),
    operations: [
      {
        type: "textRetract",
        id: "a:1:0",
        containerId: "text",
        scalarIds,
      },
    ],
  };
}

function groupWithObjectKeys(keys: string[]): Group {
  return {
    ...groupWithDependencies([]),
    operations: [
      {
        type: "registerAssign",
        id: "a:1:0",
        containerId: "register",
        value: {
          type: "object",
          entries: keys.map((key) => ({ key, value: { type: "null" } })),
        },
      },
    ],
  };
}

function groupWithContainerId(containerId: string): Group {
  return {
    ...groupWithDependencies([]),
    operations: [
      {
        type: "registerAssign",
        id: "a:1:0",
        containerId,
        value: { type: "null" },
      },
    ],
  };
}

function groupWithSequencePosition(afterPositionId: string): Group {
  return {
    ...groupWithDependencies([]),
    operations: [
      {
        type: "sequenceInsert",
        id: "a:1:0",
        containerId: "sequence",
        elementId: "a:1:0",
        afterPositionId,
        value: { type: "null" },
      },
    ],
  };
}

function groupWithFloatBits(bits: string): Group {
  return {
    ...groupWithDependencies([]),
    operations: [
      {
        type: "registerAssign",
        id: "a:1:0",
        containerId: "register",
        value: { type: "float", bits },
      },
    ],
  };
}

describe("test-only canonical group bytes", () => {
  for (const { path } of manifest.codec) {
    it(`${path} encodes and decodes one exact byte identity`, () => {
      const vector = codecVector(path);
      const expected = bytesFromHex(vector.canonicalHex);
      expect(encodeGroup(vector.group)).toEqual(expected);
      expect(decodeGroup(expected)).toEqual(vector.group);
      expect(hexFromBytes(encodeGroup(decodeGroup(expected)))).toBe(vector.canonicalHex);
    });
  }

  it.each([
    {
      name: "rejects unsorted dependency group ids",
      group: groupWithDependencies(["c:1", "b:1"]),
      message: "dependencyGroupIds is not strictly sorted by UTF-8 bytes",
    },
    {
      name: "rejects duplicate dependency group ids",
      group: groupWithDependencies(["b:1", "b:1"]),
      message: "dependencyGroupIds is not strictly sorted by UTF-8 bytes",
    },
    {
      name: "rejects unsorted scalar ids",
      group: groupWithScalars(["b:1:0/1", "b:1:0/0"]),
      message: "text scalar ids is not strictly sorted by UTF-8 bytes",
    },
    {
      name: "rejects duplicate scalar ids",
      group: groupWithScalars(["b:1:0/0", "b:1:0/0"]),
      message: "text scalar ids is not strictly sorted by UTF-8 bytes",
    },
    {
      name: "rejects unsorted canonical object keys",
      group: groupWithObjectKeys(["b", "a"]),
      message: "object keys is not strictly sorted by UTF-8 bytes",
    },
    {
      name: "rejects duplicate canonical object keys",
      group: groupWithObjectKeys(["a", "a"]),
      message: "object keys is not strictly sorted by UTF-8 bytes",
    },
    {
      name: "rejects an empty container id",
      group: groupWithContainerId(""),
      message: "container id must not be empty",
    },
    {
      name: "rejects a noncanonical sequence insertion position",
      group: groupWithSequencePosition("invalid"),
      message: "sequence placement is not canonical",
    },
    {
      name: "rejects a leading plus in float bits",
      group: groupWithFloatBits("+000000000000000"),
      message: "float bits is not canonical",
    },
  ])("$name", ({ group, message }) => {
    try {
      encodeGroup(group);
      throw new Error("noncanonical group encoded");
    } catch (error) {
      expect(error).toBeInstanceOf(ReferenceCodecError);
      expect(error).toMatchObject({ code: "nonCanonical", message });
    }
  });

  for (const { path } of manifest.invalid.filter(({ path }) =>
    path.startsWith("invalid/group-bytes/"),
  )) {
    it(`${path} has a stable typed rejection`, () => {
      const vector = invalidGroupBytes(path);
      try {
        decodeGroup(bytesFromHex(vector.inputHex));
        throw new Error(`${path} was accepted`);
      } catch (error) {
        expect(error).toBeInstanceOf(ReferenceCodecError);
        expect((error as ReferenceCodecError).code).toBe(vector.expected.code);
      }
    });
  }

  it("malformed bytes roll back atomically and survive a fresh reopen", () => {
    const scenario = parseTransitionScenario(readJson("transitions/delivery.json"));
    for (const { path } of manifest.invalid.filter(({ path }) =>
      path.startsWith("invalid/group-bytes/"),
    )) {
      const subject = new ReferenceSubject(scenario);
      expect(deliverAttempt(subject, scenario, "parent")).toEqual({
        status: "applied",
        activated: [],
      });
      const before = subject.observe();
      const vector = invalidGroupBytes(path);
      expect(() => subject.deliver(bytesFromHex(vector.inputHex))).toThrow(ReferenceCodecError);
      expect(subject.observe()).toEqual(before);
      expect(subject.reopen().observe()).toEqual(before);
    }
  });
});

it("the canonical byte vectors execute every operation and value tag", () => {
  const operationTypes = new Set<Operation["type"]>();
  const valueTypes = new Set<CanonicalValue["type"]>();
  const visitValue = (value: CanonicalValue): void => {
    valueTypes.add(value.type);
    if (value.type === "array") for (const item of value.items) visitValue(item);
    if (value.type === "object") for (const entry of value.entries) visitValue(entry.value);
  };
  for (const { path } of manifest.codec) {
    for (const operation of codecVector(path).group.operations) {
      operationTypes.add(operation.type);
      if ("value" in operation) visitValue(operation.value);
    }
  }
  expect([...operationTypes].sort()).toEqual(
    [
      "containerCreate",
      "countAdd",
      "groupVisibilityAssign",
      "mapAssign",
      "mapRetract",
      "sequenceInsert",
      "sequenceMove",
      "sequenceRetract",
      "setAdd",
      "setRetract",
      "textInsert",
      "textMarkAssign",
      "textMarkRetract",
      "textRetract",
      "treeInsert",
      "treeMove",
      "treeRetract",
      "registerAssign",
    ].sort(),
  );
  expect([...valueTypes].sort()).toEqual(
    [
      "array",
      "boolean",
      "bytes",
      "container",
      "float",
      "integer",
      "null",
      "object",
      "string",
    ].sort(),
  );
});
