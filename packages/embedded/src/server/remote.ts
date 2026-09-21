import {
  actionGeneric,
  internalActionGeneric,
  internalMutationGeneric,
  internalQueryGeneric,
  mutationGeneric,
  queryGeneric,
  type ActionBuilder,
  type GenericDataModel,
  type MutationBuilder,
  type QueryBuilder,
} from "convex/server";

/** Stamps a hosted-only registration so the bundler and the device runtime know its placement. */
export function remote<Registered extends object>(
  registered: Registered,
  definition: { handler: unknown } | ((...args: never[]) => unknown),
) {
  return Object.assign(registered, {
    __embeddedHandler: typeof definition === "function" ? definition : definition.handler,
    __embeddedPlacement: "remote" as const,
  });
}

/**
 * The builders for functions that run only on the deployment. Each is Convex's own builder over
 * the server data model, stamped with its placement.
 *
 * @typeParam DataModel The server data model of the application schema.
 */
export class Remote<DataModel extends GenericDataModel> {
  readonly query: QueryBuilder<DataModel, "public"> = (definition) =>
    remote(queryGeneric(definition), definition);
  readonly mutation: MutationBuilder<DataModel, "public"> = (definition) =>
    remote(mutationGeneric(definition), definition);
  readonly action: ActionBuilder<DataModel, "public"> = (definition) =>
    remote(actionGeneric(definition), definition);
  readonly internalQuery: QueryBuilder<DataModel, "internal"> = (definition) =>
    remote(internalQueryGeneric(definition), definition);
  readonly internalMutation: MutationBuilder<DataModel, "internal"> = (definition) =>
    remote(internalMutationGeneric(definition), definition);
  readonly internalAction: ActionBuilder<DataModel, "internal"> = (definition) =>
    remote(internalActionGeneric(definition), definition);
}
