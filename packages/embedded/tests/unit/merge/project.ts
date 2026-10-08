import { describe, expect, test } from "vitest";

import type { MergeScalar } from "../../../src/merge/model.js";
import { Materialized, type ObservationTable } from "../../../src/merge/materialize.js";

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
