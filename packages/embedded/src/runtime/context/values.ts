import { convexToJson, type Value } from "convex/values";

/** Convex's value walk over any input, which checks its input at runtime as it walks. */
interface Walk {
  check(value: unknown): unknown;
}

const VALUES: Walk = { check: convexToJson };

/**
 * Convex's error for `value` when it is no Convex value, in `convexToJson`'s words, or `undefined`
 * when it is one: Convex's ctx refuses such a value before its syscall, its builders as the call
 * is made, and its runner a function's return, in these words, where the engine refuses it in
 * words of its own.
 */
export function refusal(value: unknown): Error | undefined {
  try {
    VALUES.check(value);
    return undefined;
  } catch (error) {
    return error instanceof Error ? error : undefined;
  }
}

/** `write()`, refused as Convex refuses it when the engine cannot encode `value`. */
export function checked<T>(value: unknown, write: () => T): T {
  try {
    return write();
  } catch (error) {
    throw refusal(value) ?? error;
  }
}

/**
 * `input` as a Convex value, rebuilt, or `undefined` when it is none. Keys are defined, never
 * assigned, so a `__proto__` key arrives as data.
 */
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
