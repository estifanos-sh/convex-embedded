import { describe, expect, test } from "vitest";

import { projectContainer } from "../../../src/kernel/project";
import { Refusal } from "../../../src/kernel/value";

/** The placeholder both frame decoders write for every reference, whatever kind it names. */
const reference = (id: string) => ({ type: "container", containerId: id, kind: "text" });

const codeOf = (run: () => unknown): string => {
  try {
    run();
  } catch (error) {
    if (error instanceof Refusal) return error.code;
    throw error;
  }
  return "";
};

describe("observation projection", () => {
  test("resolves a reference by the kind of the container it names, not the placeholder", () => {
    const table = {
      "": {
        kind: "map",
        entries: [
          { key: "body", value: reference("a:1:0") },
          { key: "meta", value: reference("a:1:1") },
        ],
      },
      "a:1:0": { kind: "text", text: "hello", scalars: [], marks: [] },
      "a:1:1": {
        kind: "map",
        entries: [
          {
            key: "tags",
            value: { type: "array", items: [{ type: "string", value: "x" }, reference("a:1:2")] },
          },
        ],
      },
      "a:1:2": { kind: "count", value: "7" },
    };
    expect(projectContainer(table, "")).toEqual({ body: "hello", meta: { tags: ["x", 7] } });
  });

  test("reads a register through the same walk, and an unassigned one as null", () => {
    const table = {
      "": { kind: "register", assigned: true, value: reference("a:1:0") },
      "a:1:0": { kind: "register", assigned: false },
    };
    expect(projectContainer(table, "")).toBeNull();
  });

  test("refuses a reference to a container the table does not hold", () => {
    const table = { "": { kind: "map", entries: [{ key: "b", value: reference("gone") }] } };
    expect(codeOf(() => projectContainer(table, ""))).toBe("unknownReference");
  });

  test("refuses a cycle rather than walking it to the depth bound", () => {
    const table = {
      "": { kind: "map", entries: [{ key: "a", value: reference("a:1:0") }] },
      "a:1:0": { kind: "map", entries: [{ key: "back", value: reference("") }] },
    };
    expect(codeOf(() => projectContainer(table, ""))).toBe("ownershipCycle");
  });

  test("refuses nesting past the owner-path bound of sixty-four", () => {
    const id = (level: number) => `a:1:${level}`;
    const table: Record<string, unknown> = {
      "": { kind: "map", entries: [{ key: "next", value: reference(id(0)) }] },
    };
    for (let level = 0; level < 70; level += 1) {
      table[id(level)] = {
        kind: "map",
        entries: [{ key: "next", value: reference(id(level + 1)) }],
      };
    }
    table[id(70)] = { kind: "count", value: "1" };
    expect(codeOf(() => projectContainer(table, ""))).toBe("limitExceeded");
  });

  test("refuses the kinds the runtime engine does not implement", () => {
    for (const kind of ["sequence", "tree"]) {
      const table = {
        "": { kind: "map", entries: [{ key: "x", value: reference("a:1:0") }] },
        "a:1:0": { kind },
      };
      expect(codeOf(() => projectContainer(table, ""))).toBe("unsupportedKind");
    }
  });
});
