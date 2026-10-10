import type { Sizes } from "./measure";

/**
 * How much the field and file workloads write, from the environment `tool bench` sets: the
 * second audit's runs (10,000 keystrokes, 10,000 list items, a 50 MiB file read 20 times) unless
 * it names others.
 */
export function linearSizes(env: Record<string, string | undefined>): Sizes {
  const number = (value: string | undefined, fallback: number): number =>
    value === undefined || value === "" ? fallback : Number(value);
  return {
    keystrokes: number(env.EMBEDDED_LINEAR_KEYSTROKES, 10_000),
    items: number(env.EMBEDDED_LINEAR_ITEMS, 10_000),
    fileBytes: number(env.EMBEDDED_LINEAR_FILE_BYTES, 50 * 1024 * 1024),
    fileReads: number(env.EMBEDDED_LINEAR_FILE_READS, 20),
  };
}
