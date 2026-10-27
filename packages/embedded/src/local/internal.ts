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

import { EmbeddedSchema, type DeviceDataModel } from "../schema/define";
import type { FunctionVisibility } from "../client/functions";
import type { LocalBuilder } from "./types";

/**
 * The builders for functions that execute only in the device runtime. Each takes a Convex-style
 * definition and returns the registration the generated device manifest carries. The generated
 * `convex/embedded.generated.ts` exports one as `local`; its functions live in the directories
 * the bundler's `local` option names, outside `convex/`, are never deployed, and run online or
 * offline. Each is a Convex `FunctionReference`, imported from its module, so Convex's hooks and
 * client take it as they take `api.module.name`: `useQuery(pinned)`,
 * `client.mutation(toggle, args)`. See `/guide/functions`.
 *
 * @typeParam DataModel The device data model of the application schema.
 */
export class Local<DataModel extends GenericDataModel = GenericDataModel> {
  /** A query over local and replicated tables, answered from the store. */
  readonly query: LocalBuilder<"query", DataModel, "public"> = (definition) =>
    registration("query", "public", definition);
  /**
   * A mutation that writes local tables and reads replicated ones, resolving once committed to the
   * store. Bound by no Convex transaction limit. Its `ctx.scheduler` schedules local functions only,
   * with the mutation's commit; any other is `EMBEDDED_INVALID_ARGUMENT`.
   */
  readonly mutation: LocalBuilder<"mutation", DataModel, "public"> = (definition) =>
    registration("mutation", "public", definition);
  /** {@link Local.mutation}, reached only by other local functions and the scheduler. */
  readonly internalMutation: LocalBuilder<"mutation", DataModel, "internal"> = (definition) =>
    registration("mutation", "internal", definition);
  /**
   * An action with Convex's action context on the device, online or offline: for `fetch` from the
   * device, its own secrets, its network. Each `runQuery` and `runMutation` is its own
   * transaction, and a replicated mutation it runs replicates as a client's does. `ctx.storage`
   * works offline; `ctx.runAction` is refused `EMBEDDED_UNSUPPORTED`. Its scheduled jobs take
   * effect at once, whatever its outcome.
   *
   * @example
   * ```ts
   * export const attach = local.action({
   *   args: {
   *     bytes: v.bytes(),
   *     contentType: v.string(),
   *     documentId: v.id("documents"),
   *     name: v.string(),
   *     token: v.string(),
   *   },
   *   returns: v.string(),
   *   handler: async (ctx, { bytes, contentType, documentId, name, token }) => {
   *     const storageId = await ctx.storage.store(new Blob([bytes], { type: contentType }));
   *     // ...
   *     return token;
   *   },
   * });
   * ```
   */
  readonly action: LocalBuilder<"action", DataModel, "public"> = (definition) =>
    registration("action", "public", definition);
  /** {@link Local.action}, reached only through the scheduler. */
  readonly internalAction: LocalBuilder<"action", DataModel, "internal"> = (definition) =>
    registration("action", "internal", definition);

  constructor(schema: EmbeddedSchema) {
    if (EmbeddedSchema.decode(schema) === undefined) {
      throw new EmbeddedDefinitionError(
        "defineLocal requires the schema exported by defineEmbeddedSchema.",
      );
    }
  }
}

interface Definition {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: never, ...args: never) => unknown;
}

/**
 * The registration a builder returns, typed as the `FunctionReference` its builder declares: as
 * Convex's own references, its `_args` and `_returnType` exist only in the type.
 */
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
    // A getter, so the name follows whichever stamp binds it: in place, or on a facade's copy.
    get [Reference.NAME]() {
      return this[EMBEDDED_LOCAL_REFERENCE];
    },
  };
  return local;
}

/** The `local` receiver whose builders define the device-only functions over `schema`. */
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

/** A module's exports with every local registration bound, immutably, to `graphHash`. */
export function localFacade<T extends Record<string, unknown>>(
  moduleId: string,
  graphHash: string,
  exports: T,
): T {
  const facade: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(exports)) {
    const local = Registration.decode(value);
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
