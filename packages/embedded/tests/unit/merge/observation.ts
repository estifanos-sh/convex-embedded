import { describe, expect, it } from "vitest";

import { Frame } from "../../../src/merge/frame.js";
import { ClockTrie } from "../../../src/merge/trie.js";
import { concat, unhex, hex } from "../../../src/merge/identity.js";
import { CONTAINER_KINDS, type AuthoredOperation } from "../../../src/merge/operation.js";
import type { MergeValue } from "../../../src/merge/value.js";
import { NativeStore, type NativeBinding } from "../../../src/storage/native";
import { Store } from "../../../src/storage/store";
import type { MergeSurface } from "../../../src/storage/types.js";
import { readMergeFixture } from "../../testkit/merge/fixture.js";
const encoder = new TextEncoder();

type ObservationCase = {
  readonly name: string;
  readonly scenario: string;
  readonly group: string;
  readonly actorHex: string;
  readonly kind: "doc";
  readonly epoch: number;
  readonly version: number;
  readonly expectedGroupHex: string;
};

type ObservationCorpus = {
  readonly cases: readonly ObservationCase[];
};

const corpus = readMergeFixture<ObservationCorpus>("observation/cases.json");

const u64 = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

const productionIdentity = (value: string, actor: Uint8Array): Uint8Array => {
  const match = /^alice:(\d+):(\d+)(?:\/(\d+))?$/.exec(value);
  if (match === null) throw new Error(`unsupported semantic identity ${value}`);
  const operation = concat(actor, u64(BigInt(match[1]!)), Uint8Array.of(Number(match[2]!)));
  if (match[3] === undefined) return operation;
  const scalar = new Uint8Array(2);
  new DataView(scalar.buffer).setUint16(0, Number(match[3]), false);
  return concat(operation, scalar);
};

const productionValue = (value: any, actor: Uint8Array): MergeValue => {
  switch (value.type) {
    case "null":
      return { kind: "null" };
    case "boolean":
      return { kind: "boolean", value: value.value };
    case "string":
      return { kind: "string", value: value.value };
    case "integer":
      return { kind: "bigint", value: BigInt(value.value) };
    case "float":
      return { kind: "number", bits: BigInt(`0x${value.bits}`) };
    case "bytes":
      return { kind: "bytes", value: Uint8Array.from(Buffer.from(value.base64, "base64")) };
    case "container":
      return { kind: "container", operationId: productionIdentity(value.containerId, actor) };
    case "array":
      return { kind: "array", items: value.items.map((item: any) => productionValue(item, actor)) };
    case "object":
      return {
        kind: "object",
        entries: value.entries.map((entry: any) => ({
          key: entry.key,
          value: productionValue(entry.value, actor),
        })),
      };
    default:
      throw new Error(`unsupported semantic value ${String(value.type)}`);
  }
};

const affinity = (value: { start: "fixed" | "expand"; end: "fixed" | "expand" }): number =>
  (value.start === "expand" ? 2 : 0) | (value.end === "expand" ? 1 : 0);

const authored = (operation: any, actor: Uint8Array): AuthoredOperation => {
  const address =
    operation.containerId === undefined || operation.containerId === "root"
      ? null
      : productionIdentity(operation.containerId, actor);
  switch (operation.type) {
    case "containerCreate":
      return { type: "containerCreate", kind: CONTAINER_KINDS.indexOf(operation.kind) };
    case "mapAssign":
      return {
        type: "mapAssign",
        address,
        key: encoder.encode(operation.key),
        value: productionValue(operation.value, actor),
      };
    case "treeInsert":
      return {
        type: "treeInsert",
        address,
        parent:
          operation.parentNodeId === null
            ? null
            : productionIdentity(operation.parentNodeId, actor),
        after:
          operation.afterPositionId === null
            ? null
            : productionIdentity(operation.afterPositionId, actor),
        value: productionValue(operation.value, actor),
      };
    case "textInsert":
      return {
        type: "textInsert",
        address,
        after:
          operation.afterScalarId === null
            ? null
            : productionIdentity(operation.afterScalarId, actor),
        text: encoder.encode(operation.text),
      };
    case "textMarkAssign":
      return {
        type: "textMarkAssign",
        address,
        scalarIds: operation.scalarIds.map((id: string) => productionIdentity(id, actor)),
        key: encoder.encode(operation.key),
        value: productionValue(operation.value, actor),
        affinity: affinity(operation.affinity),
      };
    default:
      throw new Error(`unsupported semantic producer operation ${String(operation.type)}`);
  }
};

const remapIdentity = (value: string, actorHex: string): string =>
  value.replace(/^alice:/, `${actorHex}:`);

const remapValue = (value: unknown, actorHex: string): unknown => {
  if (Array.isArray(value)) return value.map((item) => remapValue(item, actorHex));
  if (value === null || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value).map(([key, item]) => {
      if ((key === "containerId" || key === "id" || key === "item") && typeof item === "string") {
        return [key, remapIdentity(item, actorHex)];
      }
      if (key === "scalars" && Array.isArray(item)) {
        return [
          key,
          item.map((scalar) =>
            typeof scalar === "string" ? remapIdentity(scalar, actorHex) : scalar,
          ),
        ];
      }
      return [key, remapValue(item, actorHex)];
    }),
  );
};

const remapObservation = (value: unknown, actorHex: string): unknown => {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("semantic expected observation is not a table");
  }
  return Object.fromEntries(
    Object.entries(value).map(([key, item]) => [
      key === "root" ? "" : remapIdentity(key, actorHex),
      remapValue(item, actorHex),
    ]),
  );
};

const producer = (vector: ObservationCase) => {
  const scenario = readMergeFixture<any>(vector.scenario);
  const group = scenario.groups.find((candidate: any) => candidate.id === vector.group);
  if (group === undefined) throw new Error(`${vector.scenario} has no group ${vector.group}`);
  const actor = unhex(vector.actorHex);
  const groupId = concat(actor, u64(BigInt(group.counter)));
  const bytes = new Frame(
    {
      groupId,
      epoch: BigInt(vector.epoch),
      authorContextRoot: unhex(
        ClockTrie.EMPTY.root(new Uint8Array(32), BigInt(vector.epoch)).slice(3),
      ),
    },
    group.operations.map((operation: any) => authored(operation, actor)),
  ).bytes;
  return {
    bytes,
    expected: {
      kind: vector.kind,
      epoch: vector.epoch,
      version: vector.version,
      observation: remapObservation(scenario.expected, vector.actorHex),
    },
  };
};

describe("production observation corpus", () => {
  it("has cases", () => {
    expect(corpus.cases.length).toBeGreaterThan(0);
  });

  for (const vector of corpus.cases) {
    it(`${vector.name} has one canonical production encoding`, () => {
      expect(hex(producer(vector).bytes)).toBe(vector.expectedGroupHex);
    });

    it(`${vector.name} crosses the storage binding without projected identity`, async () => {
      const produced = producer(vector);
      const binding = {
        mergeObservationRead: async (table: string, rowId: string, field: string) => {
          expect({ table, rowId, field }).toEqual({
            table: "notes",
            rowId: "note-1",
            field: "body",
          });
          return JSON.stringify(produced.expected);
        },
        mergeValueRead: async () => {
          throw new Error("plain projection is not an identity source");
        },
      } as unknown as NativeBinding;
      const store = new Store(new NativeStore(binding));
      const merge = store.merge as MergeSurface & {
        observation: {
          read(table: string, rowId: string, field: string): Promise<unknown>;
        };
      };

      await expect(
        merge.observation.read({ table: "notes", rowId: "note-1", field: "body" }),
      ).resolves.toEqual(produced.expected);
    });
  }
});
