import type { GenericValidator, ValidatorJSON } from "convex/values";

import { at, forged } from "./value";

/**
 * What Convex stamps on a registered function and keeps off its declared type: the handler and
 * the validator exports. Tests reach them here, in one place, instead of casting at every call.
 */
interface Internals {
  _handler(ctx: unknown, args: unknown): Promise<unknown>;
  exportArgs(): string;
  exportReturns(): string;
}

// A registered function is the handler function itself with Convex's stamps on it.
function internals(fn: unknown): Internals {
  if (
    (typeof fn !== "function" && typeof fn !== "object") ||
    fn === null ||
    !("_handler" in fn) ||
    typeof fn._handler !== "function"
  ) {
    throw new Error("not a registered Convex function");
  }
  return fn as Internals;
}

/** Runs a registered function's handler with a test context. */
export const invoke = (fn: unknown, ctx: unknown, args: unknown): Promise<unknown> =>
  internals(fn)._handler(ctx, args);

/** A registered function's exported argument validator, parsed. */
export const args = (fn: unknown): unknown => JSON.parse(internals(fn).exportArgs());

/** A registered function's exported return validator, parsed. */
export const returns = (fn: unknown): unknown => JSON.parse(internals(fn).exportReturns());

/** A validator's exported JSON, the getter Convex marks internal. */
export const json = (validator: GenericValidator): ValidatorJSON => forged(at(validator, "json"));

/** A schema definition's export, the JSON text Convex keeps off the declared type. */
export function exported(schema: unknown): string {
  if (typeof schema !== "object" || schema === null || !("export" in schema))
    throw new Error("not an exportable schema");
  return (schema as { export(): string }).export();
}
