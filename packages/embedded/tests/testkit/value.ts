import { record } from "../../src/lib/record";

/** The value at a key path of an untyped result, or `undefined` where the path leaves it. */
export function at(value: unknown, ...keys: readonly (string | number)[]): unknown {
  let current: unknown = value;
  for (const key of keys) {
    current =
      (typeof current === "object" || typeof current === "function") && current !== null
        ? Reflect.get(current, key)
        : undefined;
  }
  return current;
}

/** The item a test expects to exist; a missing one fails with the message rather than a `!`. */
export function first<T>(items: readonly T[], what = "item"): T {
  const [item] = items;
  if (item === undefined) throw new Error(`expected a ${what}`);
  return item;
}

/** The value as a plain object, for tests that read fields off an untyped result. */
export function fields(value: unknown): Record<string, unknown> {
  return record(value) ?? {};
}

/**
 * A value handed to code that expects another shape, for tests that prove the refusal. The name
 * marks the intent at the call site; nothing else in the tests casts.
 */
export const forged = <T>(value: unknown): T => value as T;
