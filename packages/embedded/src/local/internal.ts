import { EmbeddedDefinitionError } from "../lib/error";
import { Reference } from "../lib/reference";
import type { GenericDataModel } from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";

import {
  EMBEDDED_LOCAL_GRAPH_HASH,
  EMBEDDED_LOCAL_REFERENCE,
  Registration,
  type LocalRegistration,
} from "./registration";

import type { EmbeddedSchema, DeviceDataModel } from "../schema/define";
import type { FunctionVisibility } from "../client/functions";
import type { LocalBuilder } from "./types";
import type {
  Action,
  Device,
  Internal,
  Mutation,
  Query,
  Stamped,
  Typed,
} from "../../../../docs/spec/runtime/local.yaml";

/** {@link Device} */
export class Local<DataModel extends GenericDataModel = GenericDataModel> {
  /** {@link Query} */
  readonly query: LocalBuilder<"query", DataModel, "public"> = (definition) =>
    registration("query", "public", definition);
  /** {@link Mutation} */
  readonly mutation: LocalBuilder<"mutation", DataModel, "public"> = (definition) =>
    registration("mutation", "public", definition);
  /** {@link Internal} */
  readonly internalMutation: LocalBuilder<"mutation", DataModel, "internal"> = (definition) =>
    registration("mutation", "internal", definition);
  /** {@link Action} */
  readonly action: LocalBuilder<"action", DataModel, "public"> = (definition) =>
    registration("action", "public", definition);
  /** {@link Internal} */
  readonly internalAction: LocalBuilder<"action", DataModel, "internal"> = (definition) =>
    registration("action", "internal", definition);
}

interface Definition {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: never, ...args: never) => unknown;
}

/** {@link Device} */
function registration<Fn>(
  kind: LocalRegistration["kind"],
  visibility: FunctionVisibility,
  definition: Definition,
): Fn;
function registration(
  kind: LocalRegistration["kind"],
  visibility: FunctionVisibility,
  definition: Definition,
): unknown {
  const { args, returns, handler } = definition;
  const local: LocalRegistration = {
    kind,
    placement: "local",
    visibility,
    args: args ?? undefined,
    returns: returns ?? undefined,
    handler,
    __embeddedHandler: handler,
    __embeddedPlacement: "local",
    /** {@link Stamped} */
    get [Reference.NAME]() {
      return this[EMBEDDED_LOCAL_REFERENCE];
    },
  };
  return local;
}

/** {@link Typed} */
export function defineLocal<Schema extends EmbeddedSchema>(): Local<DeviceDataModel<Schema>> {
  return new Local();
}

/** {@link Stamped} */
export function stampLocal(
  moduleId: string,
  exports: Record<string, unknown>,
  graphHash?: string,
): void {
  for (const [name, value] of Object.entries(exports)) {
    const local = Registration.decode(value);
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

/** {@link Stamped} */
export function localFacade<T extends Record<string, unknown>>(
  moduleId: string,
  graphHash: string,
  exports: T,
): T {
  const facade: T = { ...exports };
  for (const [name, value] of Object.entries(exports)) {
    const local = Registration.decode(value);
    if (local !== undefined) {
      Reflect.set(facade, name, bound(local, `${moduleId}:${name}`, graphHash));
    }
  }
  Object.freeze(facade);
  return facade;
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
