import type { GenericValidator, PropertyValidators } from "convex/values";

import type { LocalBuilders } from "./types";
import {
  embeddedMeta,
  type ConvexEmbeddedSchema,
  type DeviceDataModel,
  type EmbeddedSchemaDefinition,
} from "../schema/define";
import type { FunctionVisibility } from "../runtime/functions";

export const EMBEDDED_LOCAL_REFERENCE = "__embeddedLocalReference";
export const EMBEDDED_LOCAL_GRAPH_HASH = "__embeddedLocalGraphHash";

export function createLocalFacade<T extends Record<string, unknown>>(
  moduleId: string,
  graphHash: string,
  exports: T,
): T {
  const facade: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(exports)) {
    facade[name] = localFunction(value)
      ? immutableLocalReference(value, `${moduleId}:${name}`, graphHash)
      : value;
  }
  return Object.freeze(facade) as T;
}

/** Whether a module export is a function stamped for device-local placement. */
export function localFunction(value: unknown): value is Record<string, unknown> {
  return (
    typeof value === "object" &&
    value !== null &&
    "__embeddedPlacement" in value &&
    value.__embeddedPlacement === "local"
  );
}

export function localReferenceName(value: unknown): string | undefined {
  if (!localFunction(value)) return undefined;
  const name = value[EMBEDDED_LOCAL_REFERENCE];
  return typeof name === "string" ? name : undefined;
}

export async function validateLocalSetup(
  setup: { graphHash: string; reference: string },
  modules: Record<string, () => Promise<unknown>> | undefined,
  environment: "browser" | "local",
): Promise<void> {
  const separator = setup.reference.lastIndexOf(":");
  const moduleId = separator < 0 ? "" : setup.reference.slice(0, separator);
  const exportName = separator < 0 ? "" : setup.reference.slice(separator + 1);
  const load = modules?.[moduleId];
  if (load === undefined || exportName.length === 0) {
    throw new Error(
      `Candidate setup ${setup.reference} is not registered in the loaded ${environment} module graph.`,
    );
  }
  const loaded = (await load()) as Record<string, unknown>;
  const value = loaded[exportName];
  if (localReferenceName(value) !== setup.reference || localGraphHash(value) !== setup.graphHash) {
    throw new Error(
      `Candidate setup ${setup.reference} does not match the loaded ${environment} module graph.`,
    );
  }
}

export function stampLocal(moduleId: string, exports: Record<string, unknown>): void;
export function stampLocal(
  moduleId: string,
  graphHash: string,
  exports: Record<string, unknown>,
): void;
export function stampLocal(
  moduleId: string,
  graphHashOrExports: string | Record<string, unknown>,
  maybeExports?: Record<string, unknown>,
): void {
  const graphHash = typeof graphHashOrExports === "string" ? graphHashOrExports : undefined;
  const exports =
    typeof graphHashOrExports === "string" ? (maybeExports ?? {}) : graphHashOrExports;
  for (const [name, value] of Object.entries(exports)) {
    if (!localFunction(value)) continue;
    const reference = `${moduleId}:${name}`;
    const existing = localReferenceName(value);
    if (existing !== undefined && Object.isFrozen(value)) {
      if (graphHash !== undefined && existing !== reference) {
        throw new Error(`Embedded local export ${reference} conflicts with immutable ${existing}.`);
      }
      const existingGraph = localGraphHash(value);
      if (graphHash !== undefined && existingGraph !== graphHash) {
        throw new Error(
          `Embedded local export ${reference} belongs to a different application artifact.`,
        );
      }
      continue;
    }
    if (Object.isFrozen(value)) {
      throw new Error(
        `Embedded local export ${reference} is immutable without a generated application artifact.`,
      );
    }
    value[EMBEDDED_LOCAL_REFERENCE] = reference;
    if (graphHash !== undefined) stampLocalGraph(value, graphHash);
  }
}

export function defineLocal<Schema extends EmbeddedSchemaDefinition>(
  schema: Schema,
): LocalBuilders<DeviceDataModel<Schema>> {
  if (embeddedMeta(schema) === undefined) {
    throw new Error("defineLocal requires the schema exported by defineEmbeddedSchema.");
  }
  return {
    query: builder("query", "public", schema),
    mutation: builder("mutation", "public", schema),
    internalQuery: builder("query", "internal", schema),
    internalMutation: builder("mutation", "internal", schema),
    internalAction: builder("action", "internal", schema),
  } as unknown as LocalBuilders<DeviceDataModel<Schema>>;
}

function builder(
  kind: "query" | "mutation" | "action",
  visibility: FunctionVisibility,
  _schema: ConvexEmbeddedSchema,
) {
  return (definition: {
    args?: PropertyValidators | GenericValidator;
    returns?: PropertyValidators | GenericValidator;
    handler: (ctx: unknown, args: Record<string, unknown>) => unknown;
  }) => {
    return {
      kind,
      placement: "local" as const,
      visibility,
      args: definition.args,
      returns: definition.returns,
      handler: definition.handler,
      __embeddedHandler: definition.handler,
      __embeddedPlacement: "local" as const,
    };
  };
}

export function stampLocalGraph(value: Record<string, unknown>, graphHash: string): void {
  value[EMBEDDED_LOCAL_GRAPH_HASH] = graphHash;
}

export function localGraphHash(value: unknown): string | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  const hash = (value as Record<string, unknown>)[EMBEDDED_LOCAL_GRAPH_HASH];
  return typeof hash === "string" ? hash : undefined;
}

function immutableLocalReference(
  value: Record<string, unknown>,
  reference: string,
  graphHash: string,
): Record<string, unknown> {
  const existing = localReferenceName(value);
  const existingGraph = localGraphHash(value);
  if (existing !== undefined && (existing !== reference || existingGraph !== graphHash)) {
    throw new Error(
      `Embedded local export ${reference} has already been bound to another artifact.`,
    );
  }
  if (existing === reference && existingGraph === graphHash && Object.isFrozen(value)) return value;
  const facade = Object.create(
    Object.getPrototypeOf(value),
    Object.getOwnPropertyDescriptors(value),
  ) as Record<string, unknown>;
  Object.defineProperties(facade, {
    [EMBEDDED_LOCAL_GRAPH_HASH]: {
      configurable: false,
      enumerable: false,
      value: graphHash,
      writable: false,
    },
    [EMBEDDED_LOCAL_REFERENCE]: {
      configurable: false,
      enumerable: false,
      value: reference,
      writable: false,
    },
  });
  return Object.freeze(facade);
}
