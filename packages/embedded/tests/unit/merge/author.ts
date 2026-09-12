import { decodeValue } from "../../testkit/merge/codec.js";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  decodeGroupOperations,
  encodeGroup,
  encodeOperation,
  encodeValue,
} from "../../../src/merge/author.js";
import { GroupAuthor } from "../../testkit/merge/author.js";
import { decodeGroupPrelude } from "../../../src/merge/codec.js";
import { hex } from "../../../src/merge/identity.js";
import {
  OPERATION_TYPES,
  readAuthored,
  type AuthoredOperation,
} from "../../../src/merge/operation.js";
import { ByteReader } from "../../../src/merge/value.js";

const protocol = new URL("../../../../../protocol/merge/", import.meta.url);
const readJson = (path: string): any => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

const operations = readJson("production-codec/operation.json") as {
  cases: { name: string; inputHex: string; expected: { status: string; type?: string } }[];
};
const values = readJson("production-codec/value.json") as {
  cases: { name: string; inputHex: string; expected: { status: string } }[];
};
const groupCapture = readJson("binding/behavior.json").position.groupCapture as {
  fresh: { kind: "sequence" | "text" | "tree"; index: string; affinity: "left" | "right" }[];
  repeated: {
    source: "frozen" | "earlierOrdinals";
    affinity: "left" | "right";
    expectedPredecessors: string[];
  }[];
};

const bytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

const valid = <T extends { expected: { status: string } }>(all: T[]): T[] =>
  all.filter((each) => each.expected.status === "valid");

describe("stateful native-compatible authoring", () => {
  const vector = readJson("observation/cases.json").cases.find(
    (entry: any) => entry.scenario === "cases/container/editor-observation.json",
  );
  const scenario = readJson(vector.scenario);
  const expected = bytes(vector.expectedGroupHex);
  const header = {
    groupId: expected.slice(4, 28),
    epoch: BigInt(vector.epoch),
    authorContextRoot: expected.slice(36, 68),
  };
  const text = { kind: "string", value: "node" } as const;
  const draft = () => new GroupAuthor(header, "map");
  const publish = (author: GroupAuthor, id: Uint8Array, key: string) =>
    author.mapAssign(null, key, author.containerValue(id));

  it("authors the registered editor group byte for byte", () => {
    const author = draft();
    const operations = scenario.groups.find((group: any) => group.id === vector.group).operations;
    const tree = author.containerCreate(operations[0].kind);
    publish(author, tree, operations[1].key);
    const body = author.containerCreate(operations[2].kind);
    author.treeInsert(tree, null, null, {
      kind: "object",
      entries: [{ key: operations[3].value.entries[0].key, value: author.containerValue(body) }],
    });
    const inserted = author.textInsert(body, null, operations[4].text);
    author.textMarkAssign(
      body,
      inserted.scalars,
      operations[5].key,
      { kind: "boolean", value: operations[5].value.value },
      0,
    );
    const result = author.finish();
    expect(hex(result.bytes)).toBe(vector.expectedGroupHex);
    expect(result.groupId).toEqual(header.groupId);
  });

  it("keeps nodes and scalars within their creating container", () => {
    const author = draft();
    const tree = author.containerCreate("tree");
    const otherTree = author.containerCreate("tree");
    const body = author.containerCreate("text");
    const otherBody = author.containerCreate("text");
    const node = author.treeInsert(tree, null, null, text);
    const insertion = author.textInsert(body, null, "x");
    expect(() => author.treeInsert(otherTree, node, null, text)).toThrow();
    expect(() => author.treeInsert(otherTree, null, node, text)).toThrow();
    expect(() => author.textInsert(otherBody, insertion.scalars[0]!, "y")).toThrow();
    expect(() =>
      author.textMarkAssign(
        otherBody,
        insertion.scalars,
        "bold",
        { kind: "boolean", value: true },
        0,
      ),
    ).toThrow();
  });

  it("requires exactly one rooted acyclic owner", () => {
    const orphan = draft();
    orphan.containerCreate("map");
    expect(() => orphan.finish()).toThrow();
    const cyclic = draft();
    const a = cyclic.containerCreate("map");
    const b = cyclic.containerCreate("map");
    cyclic.mapAssign(a, "b", cyclic.containerValue(b));
    expect(() => {
      cyclic.mapAssign(b, "a", cyclic.containerValue(a));
      cyclic.finish();
    }).toThrow();
    const self = draft();
    const c = self.containerCreate("map");
    expect(() => {
      self.mapAssign(c, "self", self.containerValue(c));
      self.finish();
    }).toThrow();
    const duplicate = draft();
    const d = duplicate.containerCreate("text");
    publish(duplicate, d, "one");
    expect(() => publish(duplicate, d, "two")).toThrow();
  });

  it("validates frozen preexisting references and copies their kinds", () => {
    const id = new Uint8Array(25).fill(0x22);
    const frozen = [{ id, kind: "text" as const, nodes: [], scalars: [] }];
    const author = new GroupAuthor(header, "map", frozen);
    id.fill(0x33);
    const original = new Uint8Array(25).fill(0x22);
    expect(() => author.containerValue(id)).toThrow();
    expect(() => author.mapAssign(original, "wrong", text)).toThrow();
    expect(() => author.mapAssign(null, "existing", author.containerValue(original))).toThrow();
    author.textInsert(original, null, "x");
    expect(() =>
      author.mapAssign(null, "unknown", { kind: "container", operationId: id }),
    ).toThrow();
    expect(author.finish().operationIds).toHaveLength(1);
  });

  it("requires contiguous unique nonempty mark ranges and valid affinity without consuming ordinals", () => {
    const author = new GroupAuthor(header, "map");
    const body = author.containerCreate("text");
    const { scalars } = author.textInsert(body, null, "abc");
    const value = { kind: "boolean", value: true } as const;
    for (const range of [
      [],
      [scalars[0]!, scalars[0]!],
      [scalars[0]!, scalars[2]!],
      [scalars[1]!, scalars[0]!],
    ]) {
      expect(() => author.textMarkAssign(body, range, "bold", value, 0)).toThrow();
    }
    for (const affinity of [-1, 4, 256, 0.5, Number.NaN]) {
      expect(() => author.textMarkAssign(body, [scalars[0]!], "bold", value, affinity)).toThrow();
    }
    expect(author.textMarkAssign(body, scalars.slice(0, 2), "bold", value, 0)[24]).toBe(2);
    publish(author, body, "body");
    expect(author.finish().operationIds).toHaveLength(4);
  });

  it("failed operations consume no ordinal and inputs cannot mutate the draft", () => {
    const mutableHeader = structuredClone(header);
    const author = new GroupAuthor(mutableHeader, "map");
    mutableHeader.groupId.fill(0);
    mutableHeader.authorContextRoot.fill(0xff);
    const body = author.containerCreate("text");
    expect(() => author.mapAssign(body, "wrong", text)).toThrow();
    expect(() => author.textInsert(body, null, "\ud800")).toThrow();
    const insertion = author.textInsert(body, null, "x");
    expect(insertion.operationId[24]).toBe(1);
    insertion.operationId.fill(0);
    insertion.scalars[0]!.fill(0);
    publish(author, body, "body");
    const first = author.finish();
    expect(first.operationIds[1]![24]).toBe(1);
    expect(hex(first.bytes.slice(4, 28))).toBe(hex(header.groupId));
    first.bytes.fill(0);
    first.operationIds[0]!.fill(0);
    expect(author.finish().bytes[0]).toBe(0);
  });

  it.each(groupCapture.fresh)(
    "captures the first $kind gap synchronously without authoring an operation",
    ({ kind, affinity }) => {
      const author = draft();
      const container = author.containerCreate(kind);
      const parent = kind === "tree" ? author.treeInsert(container, null, null, text) : null;
      const before = kind === "tree" ? 2 : 1;
      const position = author.positionCapture(container, parent, 0n, affinity);
      if (kind === "sequence") author.sequenceInsertAt(container, position, text);
      else if (kind === "text") author.textInsertAt(container, position, "x");
      else author.treeInsertAt(container, position, text);
      publish(author, container, kind);
      expect(author.finish().operationIds).toHaveLength(before + 2);
    },
  );

  it.each(groupCapture.repeated)(
    "keeps $affinity capture stable across repeated insertions from $source order",
    ({ source, affinity }) => {
      const frozenContainer = new Uint8Array(25).fill(0x55);
      const frozenA = new Uint8Array(25).fill(0x66);
      const frozenB = new Uint8Array(25).fill(0x77);
      const author =
        source === "frozen"
          ? new GroupAuthor(header, "map", [
              {
                id: frozenContainer,
                kind: "sequence",
                nodes: [],
                scalars: [],
                elements: [frozenA, frozenB],
              },
            ])
          : draft();
      const container = source === "frozen" ? frozenContainer : author.containerCreate("sequence");
      if (source === "earlierOrdinals") {
        const start = author.positionCapture(container, null, 0n, "right");
        author.sequenceInsertAt(container, start, { kind: "string", value: "A" });
        const end = author.positionCapture(container, null, 1n, "right");
        author.sequenceInsertAt(container, end, { kind: "string", value: "B" });
      }
      const position = author.positionCapture(container, null, 1n, affinity);
      author.sequenceInsertAt(container, position, { kind: "string", value: "X" });
      author.sequenceInsertAt(container, position, { kind: "string", value: "Y" });
      if (source === "earlierOrdinals") publish(author, container, "items");
      const result = author.finish();
      const decoded = decodeGroupOperations(result.bytes, result.operationIds.length);
      const inserts = decoded.flatMap((operation, index) =>
        operation.type === "sequenceInsert" ? [{ operation, id: result.operationIds[index]! }] : [],
      );
      const tail = inserts.slice(-2);
      const left = source === "frozen" ? frozenA : result.operationIds[1]!;
      expect(hex(tail[0]!.operation.after!)).toBe(hex(left));
      expect(hex(tail[1]!.operation.after!)).toBe(
        affinity === "left" ? hex(left) : hex(tail[0]!.id),
      );
    },
  );

  it("rejects positions from the wrong group, container, kind, parent, and index", () => {
    const author = draft();
    const sequence = author.containerCreate("sequence");
    const other = author.containerCreate("sequence");
    const textContainer = author.containerCreate("text");
    const position = author.positionCapture(sequence, null, 0n, "left");
    expect(() => author.sequenceInsertAt(other, position, text)).toThrow();
    expect(() => author.textInsertAt(textContainer, position, "x")).toThrow();
    expect(() => author.positionCapture(sequence, null, 1n, "left")).toThrow();

    const tree = author.containerCreate("tree");
    const parent = author.treeInsert(tree, null, null, text);
    const otherTree = author.containerCreate("tree");
    expect(() => author.positionCapture(otherTree, parent, 0n, "left")).toThrow();
    expect(() => author.positionCapture(sequence, null, 0n, "invalid" as never)).toThrow();

    const second = new GroupAuthor(
      { ...header, groupId: header.groupId.map((byte) => byte + 1) },
      "map",
    );
    const secondSequence = second.containerCreate("sequence");
    expect(() => second.sequenceInsertAt(secondSequence, position, text)).toThrow();
  });

  it("refuses noncanonical values without consuming an ordinal", () => {
    const author = draft();
    for (const value of [
      { kind: "string", value: "\ud800" },
      { kind: "number", bits: 0x7ff0000000000001n },
      { kind: "number", bits: 0x10000000000000000n },
      {
        kind: "object",
        entries: [
          { key: "b", value: { kind: "null" } },
          { key: "a", value: { kind: "null" } },
        ],
      },
      {
        kind: "object",
        entries: [
          { key: "a", value: { kind: "null" } },
          { key: "a", value: { kind: "null" } },
        ],
      },
    ]) {
      expect(() => author.mapAssign(null, "invalid", value as never)).toThrow();
    }
    expect(author.mapAssign(null, "valid", { kind: "bigint", value: 1n })[24]).toBe(0);
    expect(author.finish().operationIds).toHaveLength(1);
  });
});

describe("the operation encoder is the decoder's own grammar", () => {
  for (const scenario of valid(operations.cases)) {
    it(`re-encodes ${scenario.name} byte for byte`, () => {
      const decoded = readAuthored(new ByteReader(bytes(scenario.inputHex)));
      expect(decoded.type).toBe(scenario.expected.type);
      expect(hex(encodeOperation(decoded))).toBe(scenario.inputHex);
    });
  }

  it("covers every operation type the wire defines", () => {
    const seen = new Set(
      valid(operations.cases)
        .map((each) => each.expected.type)
        .filter((type): type is string => type !== undefined),
    );
    expect([...seen].sort((left, right) => left.localeCompare(right))).toEqual(
      [...OPERATION_TYPES].sort((left, right) => left.localeCompare(right)),
    );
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
    const frame = encodeGroup(header, [
      { type: "registerAssign", address: null, value: { kind: "string", value: "hi" } },
    ]);
    const prelude = decodeGroupPrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", declaredBytes: frame.length });
  });

  it("round-trips every ordinary operation", () => {
    const operationId = new Uint8Array(25).fill(0x33);
    const scalarId = new Uint8Array(27).fill(0x44);
    const encoder = new TextEncoder();
    const operations: AuthoredOperation[] = [
      { type: "containerCreate", kind: 5 },
      { type: "registerAssign", address: null, value: { kind: "null" } },
      { type: "countAdd", address: null, delta: -42n },
      { type: "setAdd", address: operationId, value: { kind: "string", value: "x" } },
      { type: "setRetract", address: null, value: { kind: "boolean", value: true } },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("key"),
        value: { kind: "bigint", value: 7n },
      },
      { type: "mapRetract", address: null, key: encoder.encode("key") },
      { type: "sequenceInsert", address: null, after: null, value: { kind: "string", value: "a" } },
      { type: "sequenceMove", address: null, elementId: operationId, after: operationId },
      { type: "sequenceRetract", address: null, elementId: operationId },
      { type: "textInsert", address: null, after: scalarId, text: encoder.encode("héllo 🧪") },
      { type: "textRetract", address: null, scalarIds: [scalarId] },
      {
        type: "textMarkAssign",
        address: null,
        scalarIds: [scalarId],
        key: encoder.encode("bold"),
        value: { kind: "null" },
        affinity: 0b11,
      },
      {
        type: "textMarkRetract",
        address: null,
        scalarIds: [scalarId],
        key: encoder.encode("bold"),
        affinity: 0b00,
      },
      {
        type: "treeInsert",
        address: null,
        parent: operationId,
        after: null,
        value: { kind: "string", value: "n" },
      },
      { type: "treeMove", address: null, nodeId: operationId, parent: null, after: operationId },
      { type: "treeRetract", address: null, nodeId: operationId },
    ];
    const count = operations.length;
    const frame = encodeGroup(header, operations);
    const prelude = decodeGroupPrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", operationCount: count });

    // Decoding the group and re-encoding it reproduces the frame exactly, so every verb wrote
    // something the decoder reads back as the same operation.
    const decoded = decodeGroupOperations(frame, count);
    expect(decoded).toHaveLength(count);
    expect(hex(encodeGroup(header, decoded))).toBe(hex(frame));
  });

  it("refuses a group with no operations", () => {
    expect(() => encodeGroup(header, [])).toThrow();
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
    const frame = encodeGroup(header, [
      { type: "groupVisibilityAssign", groupId: target, visible: false },
    ]);
    const prelude = decodeGroupPrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", operationCount: 1 });

    const [operation] = decodeGroupOperations(frame, 1);
    // Hiding a group is never an incidental side effect of an edit about something else.
    expect(operation).toMatchObject({ type: "groupVisibilityAssign", visible: false });
    expect(hex((operation as { groupId: Uint8Array }).groupId)).toBe(hex(target));
  });

  it("distinguishes hiding from revealing", () => {
    const target = new Uint8Array(24).fill(0x77);
    expect(
      hex(encodeGroup(header, [{ type: "groupVisibilityAssign", groupId: target, visible: true }])),
    ).not.toBe(
      hex(
        encodeGroup(header, [{ type: "groupVisibilityAssign", groupId: target, visible: false }]),
      ),
    );
  });
});
