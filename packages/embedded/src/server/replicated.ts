import {
  internalMutationGeneric,
  mutationGeneric,
  queryGeneric,
  type ArgsArrayForOptionalValidator,
  type ArgsArrayToObject,
  type DefaultArgsForOptionalValidator,
  type FunctionVisibility,
  type GenericDatabaseWriter,
  type GenericDataModel,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type MutationBuilder,
  type QueryBuilder,
  type RegisteredMutation,
  type RegisteredQuery,
  type ReturnValueForOptionalValidator,
} from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";

import type { Installation } from "./installation";
import type { MutationDefinition } from "./mutation";
import type { QueryDefinition } from "./query";

export type EmbeddedMutationCtx<DataModel extends GenericDataModel> = Omit<
  GenericMutationCtx<DataModel>,
  "db"
> & {
  db: GenericDatabaseWriter<DataModel>;
};

/** A replicated query's context: Convex's. */
export type EmbeddedQueryCtx<DataModel extends GenericDataModel> = GenericQueryCtx<DataModel>;

/** A replicated mutation's context as the deployment builds it, whatever the data model. */
export type MutationCtx = Omit<GenericMutationCtx<GenericDataModel>, "db"> & {
  db: GenericDatabaseWriter<GenericDataModel>;
};

type ArgsValidator = PropertyValidators | void | GenericValidator;
type ReturnsValidator = PropertyValidators | GenericValidator | void;

/** A replicated function's definition, as Convex's. */
type Definition<
  Ctx,
  Args extends ArgsValidator,
  Returns extends ReturnsValidator,
  Value,
  Rest extends unknown[],
> = {
  args?: Args;
  returns?: Returns;
  handler: (ctx: Ctx, ...args: Rest) => Value;
};

/** Convex's generic builder signature over a replicated definition. */
type Builder<
  Ctx,
  Registered extends "query" | "mutation",
  Visibility extends "public" | "internal",
> = <
  Args extends ArgsValidator,
  Returns extends ReturnsValidator,
  Value extends ReturnValueForOptionalValidator<Returns> = ReturnValueForOptionalValidator<Returns>,
  Rest extends ArgsArrayForOptionalValidator<Args> = DefaultArgsForOptionalValidator<Args>,
>(
  definition: Definition<Ctx, Args, Returns, Value, Rest>,
) => Registered extends "query"
  ? RegisteredQuery<Visibility, ArgsArrayToObject<Rest>, Value>
  : RegisteredMutation<Visibility, ArgsArrayToObject<Rest>, Value>;

/**
 * How one build registers a replicated function: the deployment's registration also runs a
 * device's record and serves a page, which a device's build never bundles.
 */
export interface Registrar {
  query<Visibility extends FunctionVisibility, Ctx>(
    base: QueryBuilder<GenericDataModel, Visibility>,
    installation: Installation,
    definition: QueryDefinition<Ctx>,
  ): RegisteredQuery<Visibility, never, unknown>;
  mutation<Visibility extends FunctionVisibility, Ctx>(
    base: MutationBuilder<GenericDataModel, Visibility>,
    installation: Installation,
    definition: MutationDefinition<Ctx>,
  ): RegisteredMutation<Visibility, never, unknown>;
}

/**
 * The builders for functions that can execute on a device as well as on the deployment. Each
 * takes a Convex definition and returns the registered function to export.
 *
 * @typeParam DataModel The replicated data model of the application schema.
 */
export class Replicated<DataModel extends GenericDataModel> {
  readonly query: Builder<EmbeddedQueryCtx<DataModel>, "query", "public"> = (definition) =>
    this.registrar.query(queryGeneric, this.installation, definition);
  readonly mutation: Builder<EmbeddedMutationCtx<DataModel>, "mutation", "public"> = (definition) =>
    this.registrar.mutation(mutationGeneric, this.installation, definition);
  readonly internalMutation: Builder<EmbeddedMutationCtx<DataModel>, "mutation", "internal"> = (
    definition,
  ) => this.registrar.mutation(internalMutationGeneric, this.installation, definition);

  constructor(
    private readonly installation: Installation,
    private readonly registrar: Registrar,
  ) {}
}
