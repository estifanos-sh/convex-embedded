import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  decodeGroupOperations,
  encodeGroup,
  encodeOperation,
  encodeValue,
  encodeVisibilityGroup,
  GroupAuthor,
  OPERATION_TYPES,
} from "../../../src/kernel/author.js";
import { decodeGroupPrelude } from "../../../src/kernel/codec.js";
import { hex } from "../../../src/kernel/identity.js";
import { readAuthored } from "../../../src/kernel/operation.js";
import { ByteReader, decodeValue } from "../../../src/kernel/value.js";

const protocol = new URL("../../../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): any => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

const operations = readJson("production-codec/operation.json") as {
  cases: { name: string; inputHex: string; expected: { status: string; type?: string } }[];
};
const values = readJson("production-codec/value.json") as {
  cases: { name: string; inputHex: string; expected: { status: string } }[];
};

const bytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

const valid = <T extends { expected: { status: string } }>(all: T[]): T[] =>
  all.filter((each) => each.expected.status === "valid");

describe("the operation encoder is the decoder's own grammar", () => {
  for (const scenario of valid(operations.cases)) {
    it(`re-encodes ${scenario.name} byte for byte`, () => {
      const decoded = readAuthored(new ByteReader(bytes(scenario.inputHex)));
      expect(decoded.type).toBe(scenario.expected.type);
      // Anything the encoder and decoder could disagree about is a place where a group this kernel
      // wrote would decode as something else on the peer it was written for.
      expect(hex(encodeOperation(decoded))).toBe(scenario.inputHex);
    });
  }

  it("covers every operation type the wire defines", () => {
    const seen = new Set(valid(operations.cases).map((each) => each.expected.type));
    expect([...seen].sort()).toEqual([...OPERATION_TYPES].sort());
  });
});

describe("the value encoder is the decoder's own grammar", () => {
  for (const scenario of valid(values.cases)) {
    it(`re-encodes ${scenario.name} byte for byte`, () => {
      const decoded = decodeValue(bytes(scenario.inputHex));
      expect(decoded.status).toBe("valid");
      if (decoded.status !== "valid") return;
      expect(hex(encodeValue(decoded.value))).toBe(scenario.inputHex);
    });
  }
});

describe("authoring one atomic group", () => {
  const header = {
    groupId: new Uint8Array(24).fill(0x11),
    epoch: 3n,
    authorContextRoot: new Uint8Array(32).fill(0x22),
  };

  it("declares the length of the bytes it actually produced", () => {
    const author = new GroupAuthor();
    author.assignRegister(null, { kind: "string", value: "hi" });
    const frame = author.finish(header);
    const prelude = decodeGroupPrelude(frame, frame.length);
    // The one field a decoder checks against the frame it received. A predicted length that
    // drifted from the body would make every group this kernel wrote unreadable.
    expect(prelude).toMatchObject({ status: "valid", declaredBytes: frame.length });
  });

  it("round-trips every verb it offers", () => {
    const operationId = new Uint8Array(25).fill(0x33);
    const scalarId = new Uint8Array(27).fill(0x44);
    const author = new GroupAuthor();
    author.createContainer("text");
    author.assignRegister(null, { kind: "null" });
    author.addCount(null, -42n);
    author.addToSet(operationId, { kind: "string", value: "x" });
    author.retractFromSet(null, { kind: "boolean", value: true });
    author.assignMap(null, "key", { kind: "bigint", value: 7n });
    author.retractMap(null, "key");
    author.insertSequence(null, null, { kind: "string", value: "a" });
    author.moveSequence(null, operationId, operationId);
    author.retractSequence(null, operationId);
    author.insertText(null, scalarId, "héllo 🧪");
    author.retractText(null, [scalarId]);
    author.assignMark(null, [scalarId], "bold", { kind: "null" }, 0b11);
    author.retractMark(null, [scalarId], "bold", 0b00);
    author.insertTree(null, operationId, null, { kind: "string", value: "n" });
    author.moveTree(null, operationId, null, operationId);
    author.retractTree(null, operationId);

    const count = author.length;
    const frame = author.finish({ ...header });
    const prelude = decodeGroupPrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", operationCount: count });

    // Decoding the group and re-encoding it reproduces the frame exactly, so every verb wrote
    // something the decoder reads back as the same operation.
    const decoded = decodeGroupOperations(frame, count);
    expect(decoded).toHaveLength(count);
    expect(hex(encodeGroup(header, decoded))).toBe(hex(frame));
  });

  it("is inert once the group closes", () => {
    // A group's identity is spent when it closes. Appending afterwards would author into a group
    // that has already been offered under that identity.
    const author = new GroupAuthor();
    author.assignRegister(null, { kind: "null" });
    author.finish(header);
    expect(() => author.assignRegister(null, { kind: "null" })).toThrow();
    expect(() => author.finish(header)).toThrow();
  });

  it("refuses a group with no operations", () => {
    // An empty group has an identity and says nothing; settling one would spend a counter to
    // record that nothing happened.
    expect(() => new GroupAuthor().finish(header)).toThrow();
  });

  it("refuses an empty text insert", () => {
    // No scalars to place and no identity to name — it is not a smaller edit.
    const author = new GroupAuthor();
    expect(() => author.insertText(null, null, "")).toThrow();
  });

  it("assigns each operation its own ordinal, in the order they were authored", () => {
    const author = new GroupAuthor();
    expect(author.assignRegister(null, { kind: "null" })).toBe(0);
    expect(author.addCount(null, 1n)).toBe(1);
    expect(author.retractMap(null, "k")).toBe(2);
  });
});

describe("the write surface the binding registers", () => {
  const surface = readJson("binding/behavior.json").surface as Record<string, string[]>;

  /** How a registered container verb is spelled as a method on the author. */
  const method: Record<string, string> = {
    "register.assign": "assignRegister",
    "count.add": "addCount",
    "set.add": "addToSet",
    "set.retract": "retractFromSet",
    "map.assign": "assignMap",
    "map.retract": "retractMap",
    "sequence.insert": "insertSequence",
    "sequence.move": "moveSequence",
    "sequence.retract": "retractSequence",
    "text.insert": "insertText",
    "text.retract": "retractText",
    "textMark.assign": "assignMark",
    "textMark.retract": "retractMark",
    "tree.insert": "insertTree",
    "tree.move": "moveTree",
    "tree.retract": "retractTree",
  };

  it("offers every registered authoring verb and no more", () => {
    const authored = Object.getOwnPropertyNames(GroupAuthor.prototype);
    const registered: string[] = [];
    for (const [container, verbs] of Object.entries(surface)) {
      if (container === "forbiddenNamespaces" || container === "position") continue;
      for (const verb of verbs) {
        // The read verbs live on the field view; only the authoring ones belong here.
        if (["get", "has", "list"].includes(verb)) continue;
        registered.push(`${container}.${verb}`);
      }
    }
    expect(registered.length).toBeGreaterThan(12);
    for (const verb of registered) {
      expect(method[verb], `${verb} has no author method`).toBeDefined();
      expect(authored, verb).toContain(method[verb]!);
    }
  });

  it("exposes no transaction verbs", () => {
    // A group is the atomic boundary, so there is nothing smaller to commit or abort and no undo
    // stack the engine owns — an application history stack is device-local policy.
    const authored = Object.getOwnPropertyNames(GroupAuthor.prototype);
    for (const forbidden of ["commit", "abort", "transact", "undo", "redo"]) {
      expect(authored, forbidden).not.toContain(forbidden);
    }
  });

  it("keeps the visibility control off the ordinary author", () => {
    // It is a separate sole-operation group, so it cannot be appended to an edit.
    const authored = Object.getOwnPropertyNames(GroupAuthor.prototype);
    expect(authored).not.toContain("assignVisibility");
  });
});

describe("authoring a visibility control", () => {
  const header = {
    groupId: new Uint8Array(24).fill(0x55),
    epoch: 1n,
    authorContextRoot: new Uint8Array(32).fill(0x66),
  };

  it("is a group of exactly one operation", () => {
    const target = new Uint8Array(24).fill(0x77);
    const frame = encodeVisibilityGroup(header, target, false);
    const prelude = decodeGroupPrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", operationCount: 1 });

    const [operation] = decodeGroupOperations(frame, 1);
    // Hiding a group is never an incidental side effect of an edit about something else.
    expect(operation).toMatchObject({ type: "groupVisibilityAssign", visible: false });
    expect(hex((operation as { groupId: Uint8Array }).groupId)).toBe(hex(target));
  });

  it("distinguishes hiding from revealing", () => {
    const target = new Uint8Array(24).fill(0x77);
    expect(hex(encodeVisibilityGroup(header, target, true))).not.toBe(
      hex(encodeVisibilityGroup(header, target, false)),
    );
  });
});
