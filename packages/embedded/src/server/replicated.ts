import {
  internalMutationGeneric,
  mutationGeneric,
  queryGeneric,
  type ArgsArrayForOptionalValidator,
  type ArgsArrayToObject,
  type DefaultArgsForOptionalValidator,
  type DocumentByName,
  type FunctionVisibility,
  type GenericDatabaseReader,
  type GenericDatabaseWriter,
  type GenericDataModel,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type MutationBuilder,
  type QueryBuilder,
  type RegisteredMutation,
  type RegisteredQuery,
  type ReturnValueForOptionalValidator,
  type TableNamesInDataModel,
  type WithoutSystemFields,
} from "convex/server";
import type { GenericId, GenericValidator, PropertyValidators } from "convex/values";

import type { Installation } from "./installation";
import type { MutationDefinition } from "./mutation";
import type { QueryDefinition } from "./query";

type TableName<DataModel extends GenericDataModel> = TableNamesInDataModel<DataModel>;

/**
 * Convex's reader and writer take a table name as a type parameter, and TypeScript relates two
 * generic methods without checking the parameter's constraint: a database over the replicated
 * tables would pass for one over every table, so a hosted-only table would type-check in a
 * replicated function and refuse at run time. `Name & TableName<DataModel>` keeps a name to the
 * model's tables wherever one context is related to another; every other method stays Convex's, so
 * a helper generic over a table name reads as it does in Convex.
 */
interface Bound<DataModel extends GenericDataModel> {
  normalizeId<Name extends TableName<DataModel>>(
    tableName: Name & TableName<DataModel>,
    id: string,
  ): GenericId<Name> | null;
}

interface Inserts<DataModel extends GenericDataModel> {
  insert<Name extends TableName<DataModel>>(
    table: Name & TableName<DataModel>,
    value: WithoutSystemFields<DocumentByName<DataModel, Name>>,
  ): Promise<GenericId<Name>>;
}

type Reader<DataModel extends GenericDataModel> = Omit<
  GenericDatabaseReader<DataModel>,
  keyof Bound<DataModel>
> &
  Bound<DataModel>;

type Writer<DataModel extends GenericDataModel> = Omit<
  GenericDatabaseWriter<DataModel>,
  keyof Bound<DataModel> | keyof Inserts<DataModel>
> &
  Bound<DataModel> &
  Inserts<DataModel>;

/**
 * A replicated mutation's context: Convex's, its database bound to the replicated tables. A hosted
 * mutation's context is assignable to it, so one helper typed on it serves both.
 */
export type EmbeddedMutationCtx<DataModel extends GenericDataModel> = Omit<
  GenericMutationCtx<DataModel>,
  "db"
> & {
  db: Writer<DataModel>;
};

/**
 * A replicated query's context: Convex's, its database bound to the replicated tables. A hosted
 * query's or mutation's context is assignable to it, so one helper typed on it serves both.
 */
export type EmbeddedQueryCtx<DataModel extends GenericDataModel> = Omit<
  GenericQueryCtx<DataModel>,
  "db"
> & {
  db: Reader<DataModel>;
};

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
