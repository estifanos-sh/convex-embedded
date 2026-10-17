import { readFileSync } from "node:fs";

export type Json = { readonly [key: string]: unknown };

export const record = (value: unknown): value is Json =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** The objects `value` holds when it is an array; none otherwise. */
export const records = (value: unknown): Json[] =>
  Array.isArray(value) ? value.filter((item) => record(item)) : [];

/** The JSON object at `path`, or `undefined` when there is none. */
export const load = (path: string): Json | undefined => {
  try {
    const loaded: unknown = JSON.parse(readFileSync(path, "utf8"));
    return record(loaded) ? loaded : undefined;
  } catch {
    return undefined;
  }
};

export const text = (value: unknown): string =>
  typeof value === "string" ? value : (JSON.stringify(value) ?? "");

export const median = (values: readonly number[]): number => {
  const sorted = [...values].sort((a, b) => a - b);
  const middle = sorted.length >> 1;
  const high = sorted[middle] ?? 0;
  return sorted.length % 2 === 1 ? high : ((sorted[middle - 1] ?? high) + high) / 2;
};
