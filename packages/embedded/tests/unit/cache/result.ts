import { resultReader as reader } from "../../testkit/result";
import { convexToJson } from "convex/values";
import type { Value } from "convex/values";
import { describe, expect, test } from "vitest";

import type { ResultEntry } from "../../../src/storage/types";
import { Pointer } from "../../../src/lib/pointer";
import { Retained } from "../../../src/runtime/cache";

function skeletonBytes(value: unknown): Uint8Array {
  return new TextEncoder().encode(JSON.stringify(convexToJson(value as Value)));
}

type Member = { table: string; rowId: string };

function pathsBytes(
  rows: Array<{ path: string; table: string; rowId: string }>,
  members: Member[] = [],
): Uint8Array {
  return new TextEncoder().encode(JSON.stringify({ rows, members }));
}

function stored(skeleton: unknown, paths: Uint8Array): ResultEntry {
  return {
    key: "k",
    function: "f",
    args: "{}",
    schemaHash: "local",
    moduleHash: "local",
    skeleton: skeletonBytes(skeleton),
    paths,
    skeletonHash: "h",
    clock: 1,
  };
}

function paths(bytes: Uint8Array): Array<{ path: string; table: string; rowId: string }> {
  return new Retained(stored(null, bytes), reader(new Map(), new Map(), [])).rows;
}

describe("retained-result skeleton codec", () => {
  test("decodes an Int64/Bytes transformed result through the value codec (S3 round-trip)", async () => {
    const value = {
      count: 9_007_199_254_740_993n,
      digest: new Uint8Array([1, 2, 3, 255]).buffer,
      label: "server",
      ratio: 1.5,
    };
    const retained = new Retained(stored(value, pathsBytes([])), reader(new Map(), new Map(), []));
    const decoded = (await retained.reconstruct({ tables: [] })) as {
      count: bigint;
      digest: ArrayBuffer;
      label: string;
      ratio: number;
    };
    expect(decoded.count).toBe(9_007_199_254_740_993n);
    expect(new Uint8Array(decoded.digest)).toEqual(new Uint8Array([1, 2, 3, 255]));
    expect(decoded.label).toBe("server");
    expect(decoded.ratio).toBe(1.5);
  });

  test("decodePaths recovers the resultRows array", () => {
    const rows = [{ path: "/latest", table: "documents", rowId: "j57" }];
    expect(paths(pathsBytes(rows))).toEqual(rows);
    expect(paths(pathsBytes([]))).toEqual([]);
  });

  test("decodePaths splices only the addressed rows, never the entry's ownership edges", () => {
    const rows = [{ path: "/latest", table: "documents", rowId: "j57" }];
    const stored = new TextEncoder().encode(
      JSON.stringify({ rows, members: [{ table: "documents", rowId: "j99" }] }),
    );
    expect(paths(stored)).toEqual(rows);
  });

  test("decodePaths rejects a result path payload outside the current object shape", () => {
    const bytes = new TextEncoder().encode(JSON.stringify([]));
    expect(() => paths(bytes)).toThrow(expect.objectContaining({ code: "EMBEDDED_INVARIANT" }));
  });

  test("decodePaths rejects malformed result row fields", () => {
    const bytes = new TextEncoder().encode(
      JSON.stringify({ rows: [{ path: "/latest", table: "documents", rowId: 1 }], members: [] }),
    );
    expect(() => paths(bytes)).toThrow(expect.objectContaining({ code: "EMBEDDED_INVARIANT" }));
  });

  test("decodePaths rejects malformed member fields", () => {
    const bytes = new TextEncoder().encode(
      JSON.stringify({ rows: [], members: [{ table: "documents", rowId: 1 }] }),
    );
    expect(() => paths(bytes)).toThrow(
      "retained result paths.members entry.rowId must be a string",
    );
  });

  test("splicePointer follows RFC-6901 escapes and array indices", () => {
    expect(Pointer.write({ latest: null }, "/latest", { title: "x" })).toEqual({
      latest: { title: "x" },
    });
    expect(Pointer.write([null, null], "/1", "z")).toEqual([null, "z"]);
    expect(Pointer.write({ "a/b": { "c~d": null } }, "/a~1b/c~0d", 5)).toEqual({
      "a/b": { "c~d": 5 },
    });
    expect(Pointer.write({ any: 1 }, "", "whole")).toBe("whole");
  });
});
