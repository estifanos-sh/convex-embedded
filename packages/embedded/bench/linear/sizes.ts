import type { Sizes } from "./measure";
import type { Fits } from "../../../../docs/spec/runtime/limits/fields.yaml";

/**
 * How much the field and file workloads write, from the environment `run.ts` sets: the
 * second audit's runs (10,000 keystrokes, a 50 MiB file read 20 times) unless it names others,
 * and 200 reads of a page of cards.
 * The list holds 8,192 items, the most an inline field's array may ({@link Fits}): one more
 * is refused `limitExceeded`, as the law says.
 */
export function linearSizes(env: Record<string, string | undefined>): Sizes {
  const number = (value: string | undefined, fallback: number): number =>
    value === undefined || value === "" ? fallback : Number(value);
  return {
    keystrokes: number(env.EMBEDDED_LINEAR_KEYSTROKES, 10_000),
    items: number(env.EMBEDDED_LINEAR_ITEMS, 8192),
    fileBytes: number(env.EMBEDDED_LINEAR_FILE_BYTES, 50 * 1024 * 1024),
    fileReads: number(env.EMBEDDED_LINEAR_FILE_READS, 20),
    pages: number(env.EMBEDDED_LINEAR_PAGES, 200),
  };
}
