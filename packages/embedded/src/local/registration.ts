import type { GenericValidator, PropertyValidators } from "convex/values";

import { record } from "../lib/record";
import { Reference } from "../lib/reference";
import type { FunctionVisibility } from "../client/functions";

export const EMBEDDED_LOCAL_REFERENCE = "__embeddedLocalReference";
export const LOCAL_FUNCTION_PREFIX = "local/";
export const LOCAL_UNCONFIGURED_ERROR =
  "No local directory is configured; pass the local option to the bundler adapter.";
export const EMBEDDED_LOCAL_GRAPH_HASH = "__embeddedLocalGraphHash";

/**
 * A device-local registration as a module exports it and the runtime reads it back: the
 * definition's validators and handler, and once stamped, the `moduleId:name` it is addressed by
 * and the application artifact it belongs to. That name is also its Convex function name, so
 * Convex's hooks and client take it as they take any `FunctionReference`.
 */
export interface LocalRegistration<
  Kind extends "query" | "mutation" | "action" = "query" | "mutation" | "action",
  Visibility extends FunctionVisibility = FunctionVisibility,
> extends Record<string, unknown> {
  readonly kind: Kind;
  readonly placement: "local";
  readonly visibility: Visibility;
  readonly args: PropertyValidators | GenericValidator | undefined;
  readonly returns: PropertyValidators | GenericValidator | undefined;
  readonly handler: (ctx: never, ...args: never) => unknown;
  readonly __embeddedHandler: (ctx: never, ...args: never) => unknown;
  readonly __embeddedPlacement: "local";
  [EMBEDDED_LOCAL_REFERENCE]?: string;
  [EMBEDDED_LOCAL_GRAPH_HASH]?: string;
  readonly [Reference.NAME]: string | undefined;
}

/** Reads a device-local registration back from a module export. */
export class Registration {
  /** The registration a module export is, or `undefined` for any other value. */
  static decode(value: unknown): LocalRegistration | undefined {
    const candidate = record(value);
    // The two placement fields are the only ones checked: a registration is authored by the
    // local builders, and the runtime reads the rest as the module wrote them.
    return candidate?.__embeddedPlacement === "local" && candidate.placement === "local"
      ? (candidate as LocalRegistration)
      : undefined;
  }
}
