import { EmbeddedDefinitionError } from "../lib/error";
import type { GenericDataModel } from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";

import { record } from "../lib/record";
import type { FunctionVisibility } from "../runtime/functions";
import { EmbeddedSchema, type DeviceDataModel } from "../schema/define";
import type { LocalBuilder } from "./types";

export const EMBEDDED_LOCAL_REFERENCE = "__embeddedLocalReference";
export const LOCAL_FUNCTION_PREFIX = "local/";
export const LOCAL_UNCONFIGURED_ERROR =
  "No local directory is configured; pass the local option to the bundler adapter.";
export const EMBEDDED_LOCAL_GRAPH_HASH = "__embeddedLocalGraphHash";

/**
 * A device-local registration as a module exports it and the runtime reads it back: the
 * definition's validators and handler, and once stamped, the `moduleId:name` it is addressed by
 * and the application artifact it belongs to.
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
}

/**
 * The builders for functions that execute only in the device runtime. Each takes a Convex-style
 * definition and returns the registration the generated device manifest carries.
 *
 * @typeParam DataModel The device data model of the application schema.
 */
export class Local<DataModel extends GenericDataModel = GenericDataModel> {
  readonly query: LocalBuilder<"query", DataModel, "public"> = (definition) =>
    registration("query", "public", definition);
  readonly mutation: LocalBuilder<"mutation", DataModel, "public"> = (definition) =>
    registration("mutation", "public", definition);
  readonly internalMutation: LocalBuilder<"mutation", DataModel, "internal"> = (definition) =>
    registration("mutation", "internal", definition);
  readonly action: LocalBuilder<"action", DataModel, "public"> = (definition) =>
    registration("action", "public", definition);
  readonly internalAction: LocalBuilder<"action", DataModel, "internal"> = (definition) =>
    registration("action", "internal", definition);

  constructor(schema: EmbeddedSchema) {
    if (EmbeddedSchema.decode(schema) === undefined) {
      throw new EmbeddedDefinitionError(
        "defineLocal requires the schema exported by defineEmbeddedSchema.",
      );
    }
  }

  /** The registration a module export is, or `undefined` for any other value. */
  static decode(value: unknown): LocalRegistration | undefined {
    const candidate = record(value);
    // The two placement fields are the only ones checked: a registration is authored by the
    // builders above, and the runtime reads the rest as the module wrote them.
    return candidate?.__embeddedPlacement === "local" && candidate.placement === "local"
      ? (candidate as LocalRegistration)
      : undefined;
  }
}

function registration<
  Kind extends LocalRegistration["kind"],
  Visibility extends FunctionVisibility,
>(
  kind: Kind,
  visibility: Visibility,
  definition: {
    args?: PropertyValidators | GenericValidator | void;
    returns?: PropertyValidators | GenericValidator | void;
    handler: (ctx: never, ...args: never) => unknown;
  },
): LocalRegistration<Kind, Visibility> {
  const { args, returns, handler } = definition;
  return {
    kind,
    placement: "local",
    visibility,
    args: args ?? undefined,
    returns: returns ?? undefined,
    handler,
    __embeddedHandler: handler,
    __embeddedPlacement: "local",
  };
}

export function defineLocal<Schema extends EmbeddedSchema>(
  schema: Schema,
): Local<DeviceDataModel<Schema>> {
  return new Local(schema);
}

/** Names each local export `moduleId:name`; with a `graphHash`, binds it to that application artifact. */
export function stampLocal(
  moduleId: string,
  exports: Record<string, unknown>,
  graphHash?: string,
): void {
  for (const [name, value] of Object.entries(exports)) {
    const local = Local.decode(value);
    if (local === undefined) continue;
    const reference = `${moduleId}:${name}`;
    const existing = local[EMBEDDED_LOCAL_REFERENCE];
    if (existing !== undefined && Object.isFrozen(local)) {
      if (graphHash !== undefined && existing !== reference) {
        throw new EmbeddedDefinitionError(
          `Embedded local export ${reference} conflicts with immutable ${existing}.`,
        );
      }
      if (graphHash !== undefined && local[EMBEDDED_LOCAL_GRAPH_HASH] !== graphHash) {
        throw new EmbeddedDefinitionError(
          `Embedded local export ${reference} belongs to a different application artifact.`,
        );
      }
      continue;
    }
    if (Object.isFrozen(local)) {
      throw new EmbeddedDefinitionError(
        `Embedded local export ${reference} is immutable without a generated application artifact.`,
      );
    }
    local[EMBEDDED_LOCAL_REFERENCE] = reference;
    if (graphHash !== undefined) local[EMBEDDED_LOCAL_GRAPH_HASH] = graphHash;
  }
}

/** A module's exports with every local registration bound, immutably, to `graphHash`. */
export function localFacade<T extends Record<string, unknown>>(
  moduleId: string,
  graphHash: string,
  exports: T,
): T {
  const facade: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(exports)) {
    const local = Local.decode(value);
    facade[name] = local === undefined ? value : bound(local, `${moduleId}:${name}`, graphHash);
  }
  return Object.freeze(facade) as T;
}

function bound(local: LocalRegistration, reference: string, graphHash: string): LocalRegistration {
  const existing = local[EMBEDDED_LOCAL_REFERENCE];
  const existingGraph = local[EMBEDDED_LOCAL_GRAPH_HASH];
  if (existing !== undefined && (existing !== reference || existingGraph !== graphHash)) {
    throw new EmbeddedDefinitionError(
      `Embedded local export ${reference} has already been bound to another artifact.`,
    );
  }
  if (existing === reference && existingGraph === graphHash && Object.isFrozen(local)) return local;
  const facade: LocalRegistration = Object.create(Object.getPrototypeOf(local), {
    ...Object.getOwnPropertyDescriptors(local),
    [EMBEDDED_LOCAL_GRAPH_HASH]: { value: graphHash },
    [EMBEDDED_LOCAL_REFERENCE]: { value: reference },
  });
  return Object.freeze(facade);
}
