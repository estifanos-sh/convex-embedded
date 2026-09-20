/**
 * An object's fields when `value` is a non-null, non-array object, else `undefined`. This is the
 * one place a checked object becomes indexable; every field read from the result stays `unknown`.
 */
export function record(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

export function text(value: unknown): string | undefined {
  return typeof value === "string" ? value : undefined;
}

export function number(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

/**
 * The decoded fields as the shape they were decoded for: a field decoded to `undefined` fails
 * the whole, one decoded to `null` was absent and is left out. The one place checked fields
 * become their shape, since each value passed its own decoder.
 */
export function shaped<T extends object>(fields: { [K in keyof T]-?: T[K] | null | undefined }):
  | T
  | undefined {
  const present = Object.entries(fields).filter(([, field]) => field !== null);
  return present.every(([, field]) => field !== undefined)
    ? (Object.fromEntries(present) as T)
    : undefined;
}

/** An absent value as `null` for `shaped`, a present one decoded. */
export function optional<T>(
  value: unknown,
  decode: (value: unknown) => T | undefined,
): T | null | undefined {
  return value === undefined ? null : decode(value);
}
