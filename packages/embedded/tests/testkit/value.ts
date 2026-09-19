import { record } from "../../src/lib/record";

/** The value at a key path of an untyped result, or `undefined` where the path leaves it. */
export function at(value: unknown, ...keys: readonly (string | number | symbol)[]): unknown {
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

/** The string a result is, for tests that compare text; anything else fails loudly. */
export function text(value: unknown): string {
  if (typeof value !== "string") throw new Error(`expected a string, got ${typeof value}`);
  return value;
}

/** The buffer a result holds, for tests that read stored bytes; anything else fails loudly. */
export function bytes(value: unknown): ArrayBuffer {
  if (!(value instanceof ArrayBuffer)) throw new Error("expected an ArrayBuffer");
  return value;
}

/** The last item a test expects to exist; an empty list fails with the message rather than a `!`. */
export function last<T>(items: readonly T[], what = "item"): T {
  const item = items.at(-1);
  if (item === undefined) throw new Error(`expected a ${what}`);
  return item;
}

/** The bigint a result is, for tests that compare exact counts and stamps. */
export function big(value: unknown): bigint {
  if (typeof value !== "bigint") throw new Error(`expected a bigint, got ${typeof value}`);
  return value;
}

/** The rows a result lists, for tests that read a list; anything else fails loudly. */
export function rows(value: unknown): unknown[] {
  if (!Array.isArray(value)) throw new Error(`expected an array, got ${typeof value}`);
  return value;
}

/** A member of an object called by name, bound to it; tests reach private methods this way. */
export function method(target: unknown, name: string): (...args: unknown[]) => unknown {
  const member = at(target, name);
  if (typeof member !== "function") throw new Error(`${name} is not a method`);
  return (...args) => Reflect.apply(member, target, args);
}

/** One key from every row of a list result. */
export const pluck = (value: unknown, key: string): unknown[] =>
  rows(value).map((row) => at(row, key));
