import { Value, commitTsPlaceholder } from "../../src/runtime/value";
import { convexToJson, jsonToConvex, v } from "convex/values";
import { describe, expect, test } from "vitest";

import { validatorJson } from "../../src/schema/meta";
import { validateJson } from "../../src/runtime/validate";

describe("pending commit timestamps", () => {
  test("uses Convex's single placeholder, validates it, and resolves only marked values", () => {
    expect(jsonToConvex({ $commitTs: null })).toBe(commitTsPlaceholder);
    validateJson(commitTsPlaceholder, validatorJson(v.commitTs()), "timestamp");

    const normalized = Value.check({ nested: [commitTsPlaceholder] });
    expect(Value.pending(normalized)).toBe(true);
    expect(convexToJson(normalized as never)).toEqual({ nested: [{ $commitTs: null }] });

    const timestamp = 123n;
    expect(Value.resolve(normalized, timestamp)).toEqual({ nested: [timestamp] });
    expect(Value.resolve((1n << 63n) - 1n, timestamp)).toBe((1n << 63n) - 1n);
  });

  test("trusted flagged payload resolution preserves byte containers", () => {
    const bytes = new Uint8Array([1, 2, 3]);
    const resolved = Value.resolve({ bytes, nested: commitTsPlaceholder }, 123n);
    expect(resolved).toEqual({ bytes, nested: 123n });
    expect(resolved.bytes).toBe(bytes);
  });

  test("rejects a marker revived from durable storage", () => {
    const persisted = { stamp: { $commitTs: null } };
    Value.revive(persisted);
    expect(() => Value.settled(persisted, "persisted storage document")).toThrow(
      "persisted storage document cannot contain db.vars.commitTs",
    );
  });
});
