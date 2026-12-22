import type { PaginationOptions } from "convex/server";
import { convexToJson, type Value } from "convex/values";
import { Value as Values } from "../../client/value";
import { record } from "../../lib/record";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Stale } from "../../../../../docs/spec/runtime/meta.yaml";
import type { Checked, Surfaced } from "../../../../../docs/spec/runtime/shim.yaml";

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

/** {@link Surfaced} */
export function argsOf(args: unknown): Record<string, unknown> {
  if (args === undefined) return {};
  const fields = record(args);
  if (
    fields === undefined ||
    (Object.getPrototypeOf(args) !== Object.prototype && Object.getPrototypeOf(args) !== null)
  ) {
    throw new Error(
      `The arguments to a Convex function must be an object. Received: ${String(args)}`,
    );
  }
  return fields;
}

/** {@link Serial} */
export function called(args: unknown): Record<string, unknown> {
  const taken = Values.clone(argsOf(args));
  VALUES.check(taken);
  return taken;
}

/** {@link Stale} */
export function staled(
  kind: "query" | "mutation",
  options: { readonly useStaleSnapshot?: boolean } | undefined,
): boolean {
  const stale = Boolean(options?.useStaleSnapshot);
  if (stale && kind === "query")
    throw new Error("`useStaleSnapshot` is only supported in mutations, not queries.");
  return stale;
}

/** {@link Serial} */
export function limited<Limits extends object>(
  limits: Limits | undefined,
): { transactionLimits?: Limits } {
  return limits ? { transactionLimits: { ...limits } } : {};
}

/** {@link Serial} */
export function paged(options: PaginationOptions): PaginationOptions;
export function paged(options: unknown): unknown;
export function paged(options: unknown): unknown {
  const fields = record(options);
  if (fields === undefined) return options;
  const { numItems, cursor, endCursor, maximumRowsRead, maximumBytesRead } = fields;
  return { numItems, cursor, endCursor, maximumRowsRead, maximumBytesRead };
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
