import { convexToJson, type Value } from "convex/values";
import type { Checked } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Checked} */
interface Walk {
  check(value: unknown): unknown;
}

const VALUES: Walk = { check: convexToJson };

/** {@link Checked} */
export function refusal(value: unknown): Error | undefined {
  try {
    VALUES.check(value);
    return undefined;
  } catch (error) {
    return error instanceof Error ? error : undefined;
  }
}

/** {@link Checked} */
export function checked<T>(value: unknown, write: () => T): T {
  try {
    return write();
  } catch (error) {
    throw refusal(value) ?? error;
  }
}

/** {@link Checked} */
export function decodeValue(input: unknown): Value | undefined {
  if (
    input === null ||
    typeof input === "bigint" ||
    typeof input === "number" ||
    typeof input === "boolean" ||
    typeof input === "string" ||
    input instanceof ArrayBuffer
  )
    return input;
  if (Array.isArray(input)) {
    const out: Value[] = [];
    for (const entry of input) {
      const value = decodeValue(entry);
      if (value === undefined) return undefined;
      out.push(value);
    }
    return out;
  }
  if (typeof input !== "object") return undefined;
  const out: Record<string, Value> = {};
  for (const [key, entry] of Object.entries(input)) {
    const value = decodeValue(entry);
    if (value === undefined) return undefined;
    Object.defineProperty(out, key, {
      value,
      enumerable: true,
      writable: true,
      configurable: true,
    });
  }
  return out;
}
