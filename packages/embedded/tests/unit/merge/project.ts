import { describe, expect, test } from "vitest";

import type { MergeScalar } from "../../../src/merge/model.js";
import { Materialized, type ObservationTable } from "../../../src/merge/materialize.js";
import { NativeStore } from "../../../src/storage/native";
import { Store } from "../../../src/storage/store";
import { FakeBinding } from "../../testkit/fake/binding";
import { fields } from "../../testkit/value";

const reference = (id: string, kind: "text" | "count" | "map" = "text"): MergeScalar => ({
  type: "container",
  containerId: id,
  kind,
});

describe("observation projection", () => {
  test("resolves a reference from the observation of the container it names", () => {
    const table: ObservationTable = {
      "": {
        kind: "map",
        entries: [
          { key: "body", value: reference("a:1:0") },
          { key: "meta", value: reference("a:1:1", "map") },
        ],
      },
      "a:1:0": { kind: "text", text: "hello", scalars: [], marks: [] },
      "a:1:1": {
        kind: "map",
        entries: [
          {
            key: "tags",
            value: {
              type: "array",
              items: [{ type: "string", value: "x" }, reference("a:1:2", "count")],
            },
          },
        ],
      },
      "a:1:2": { kind: "count", value: "7" },
    };
    expect(new Materialized(table).project("")).toEqual({
      body: "hello",
      meta: { tags: ["x", 7] },
    });
  });

  test("reads a cell through the same walk, and an unassigned one as null", () => {
    const table: ObservationTable = {
      "": { kind: "cell", assigned: true, value: reference("a:1:0") },
      "a:1:0": { kind: "cell", assigned: false },
    };
    expect(new Materialized(table).project("")).toBeNull();
  });
});

test("the storage adapter decodes projected document float tags", async () => {
  const binding = new FakeBinding({
    merge: () => ({
      valueRead: async () =>
        JSON.stringify({
          nan: { $float: "AAAAAAAA+H8=" },
          negativeInfinity: { $float: "AAAAAAAA8P8=" },
          negativeZero: { $float: "AAAAAAAAAIA=" },
          positiveInfinity: { $float: "AAAAAAAA8H8=" },
        }),
    }),
  });
  const at = { table: "notes", rowId: "note-1", field: "body" };
  const read = await new Store(new NativeStore(binding)).merge.value.read(at);
  const value = fields(read);
  expect(Number.isNaN(value.nan)).toBe(true);
  expect(value.negativeInfinity).toBe(-Infinity);
  expect(Object.is(value.negativeZero, -0)).toBe(true);
  expect(value.positiveInfinity).toBe(Infinity);
});
