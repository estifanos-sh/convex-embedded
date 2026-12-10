import type { GenericValidator, PropertyValidators } from "convex/values";

import { record } from "../lib/record";
import { Reference } from "../lib/reference";
import type { FunctionVisibility } from "../client/functions";
import type { Device, Placed, Stamped } from "../../../../docs/spec/runtime/local.yaml";

export const EMBEDDED_LOCAL_REFERENCE = "__embeddedLocalReference";
export const LOCAL_FUNCTION_PREFIX = "local/";
export const LOCAL_UNCONFIGURED_ERROR =
  "No local directory is configured; pass the local option to the bundler adapter.";
export const EMBEDDED_LOCAL_GRAPH_HASH = "__embeddedLocalGraphHash";

/** {@link Device}; {@link Stamped} */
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

/** {@link Placed} */
export class Registration {
  static decode(value: unknown): LocalRegistration | undefined {
    const candidate = record(value);
    return candidate?.__embeddedPlacement === "local" && candidate.placement === "local"
      ? (candidate as LocalRegistration)
      : undefined;
  }
}
