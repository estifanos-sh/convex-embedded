import { resultReader as reader } from "../../testkit/result";
import type { Value } from "convex/values";
import { describe, expect, test } from "vitest";

import type { ResultEntry } from "../../../src/storage/types";
import { Pointer } from "../../../src/lib/pointer";
import { Retained } from "../../../src/runtime/cache";

function stored(skeleton: Value): ResultEntry {
  return { key: "k", skeleton, rows: [], members: [], skeletonHash: "h" };
}

describe("retained-result skeleton codec", () => {
  test("decodes an Int64/Bytes transformed result through the value codec (S3 round-trip)", async () => {
    const value = {
      count: 9_007_199_254_740_993n,
      digest: new Uint8Array([1, 2, 3, 255]).buffer,
      label: "server",
      ratio: 1.5,
    };
    const retained = new Retained(stored(value), reader(new Map(), new Map(), []));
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
