export type Json = { readonly [key: string]: unknown };

export const record = (value: unknown): value is Json =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** The objects `value` holds when it is an array; none otherwise. */
export const records = (value: unknown): Json[] =>
  Array.isArray(value) ? value.filter((item) => record(item)) : [];

export const text = (value: unknown): string =>
  typeof value === "string" ? value : (JSON.stringify(value) ?? "");
