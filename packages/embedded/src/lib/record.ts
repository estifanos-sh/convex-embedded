/**
 * An object's fields when `value` is a non-null, non-array object, else `undefined`. This is the
 * one place a checked object becomes indexable; every field read from the result stays `unknown`.
 */
export function record(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}
