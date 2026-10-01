import {
  internalMutationGeneric,
  mutationGeneric,
  queryGeneric,
  type ArgsArrayForOptionalValidator,
  type ArgsArrayToObject,
  type DefaultArgsForOptionalValidator,
  type GenericDataModel,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type RegisteredMutation,
  type RegisteredQuery,
  type ReturnValueForOptionalValidator,
} from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";

import type {
  EmbeddedDatabaseWriter,
  EmbeddedMergeWriter,
  FieldRead,
  MergeIntentWriter,
} from "../schema/field";
import type { Installation } from "./installation";
import { replicatedMutation } from "./mutation";
import { replicatedQuery, type QueryMergeDisclosure } from "./query";

export type EmbeddedMutationCtx<DataModel extends GenericDataModel> = Omit<
  GenericMutationCtx<DataModel>,
  "db"
> & {
  db: EmbeddedDatabaseWriter<DataModel> & EmbeddedMergeWriter<DataModel>;
};

/** A replicated query's context: Convex's, with what it reads of a collaborative field. */
export type EmbeddedQueryCtx<DataModel extends GenericDataModel> = Omit<
  GenericQueryCtx<DataModel>,
  "db"
> & {
  db: GenericQueryCtx<DataModel>["db"] & { field: FieldRead<DataModel> };
};

/** A replicated mutation's context as the deployment builds it, whatever the data model. */
export type MutationCtx = Omit<GenericMutationCtx<GenericDataModel>, "db"> & {
  db: EmbeddedDatabaseWriter<GenericDataModel> & MergeIntentWriter;
};

type ArgsValidator = PropertyValidators | void | GenericValidator;
type ReturnsValidator = PropertyValidators | GenericValidator | void;

/** A replicated function's definition: Convex's, plus the merge fields its handler reads. */
type Definition<
  Ctx,
  Args extends ArgsValidator,
  Returns extends ReturnsValidator,
  Value,
  Rest extends unknown[],
> = {
  args?: Args;
  returns?: Returns;
  /**
   * The merge fields this function reads, per table. A field left out is neither materialized on
   * the deployment nor readable by the handler, and its read witness is not verified on push:
   * the handler could not have depended on it. Every declared field still replicates. Omit it to
   * read every declared field.
   */
  merge?: QueryMergeDisclosure;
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
 * The builders for functions that can execute on a device as well as on the deployment. Each
 * takes a Convex definition and returns the registered function to export.
 *
 * @typeParam DataModel The replicated data model of the application schema.
 */
export class Replicated<DataModel extends GenericDataModel> {
  readonly query: Builder<EmbeddedQueryCtx<DataModel>, "query", "public"> = (definition) =>
    replicatedQuery(queryGeneric, this.installation, definition);
  readonly mutation: Builder<EmbeddedMutationCtx<DataModel>, "mutation", "public"> = (definition) =>
    replicatedMutation(mutationGeneric, this.installation, definition);
  readonly internalMutation: Builder<EmbeddedMutationCtx<DataModel>, "mutation", "internal"> = (
    definition,
  ) => replicatedMutation(internalMutationGeneric, this.installation, definition);

  constructor(private readonly installation: Installation) {}
}
