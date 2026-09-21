import {
  internalMutationGeneric,
  internalQueryGeneric,
  mutationGeneric,
  queryGeneric,
  type ArgsArrayForOptionalValidator,
  type ArgsArrayToObject,
  type DefaultArgsForOptionalValidator,
  type DocumentByName,
  type GenericDataModel,
  type GenericDatabaseWriter,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type RegisteredMutation,
  type RegisteredQuery,
  type ReturnValueForOptionalValidator,
  type TableNamesInDataModel,
} from "convex/server";
import { v, type GenericId, type GenericValidator, type PropertyValidators } from "convex/values";

import { docField, type DocFieldCapability } from "../schema/document";
import type { Installation } from "./define";
import { replicatedMutation } from "./mutation";
import { replicatedQuery, type QueryMergeDisclosure } from "./query";

export type MergeIntentWriter = {
  field: {
    merge(table: string, id: string, field: string, change: { update: ArrayBuffer }): Promise<void>;
  };
  text: {
    splice(
      table: string,
      id: string,
      field: string,
      change: { index: number; delete: number; insert: string; base?: string },
    ): Promise<void>;
  };
  count: {
    add(table: string, id: string, field: string, value: number): Promise<void>;
  };
  set: {
    add(table: string, id: string, field: string, value: unknown): Promise<void>;
    delete(table: string, id: string, field: string, value: unknown): Promise<void>;
  };
};

export type EmbeddedMutationCtx<DataModel extends GenericDataModel> = Omit<
  GenericMutationCtx<DataModel>,
  "db"
> & {
  db: GenericDatabaseWriter<DataModel> & MergeIntentWriter;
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

type DocAuthorize<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
> = (ctx: GenericQueryCtx<DataModel>, id: GenericId<Table>) => unknown;

type EmbeddedDocFunctions<
  DataModel extends GenericDataModel,
  Table extends TableNamesInDataModel<DataModel>,
  Field extends string & keyof DocumentByName<DataModel, Table>,
> = {
  [K in Field]: RegisteredQuery<
    "public",
    { id: GenericId<Table> },
    Promise<DocFieldCapability<DocumentByName<DataModel, Table>[Field]>>
  >;
} & {
  [K in `${Field}Apply`]: RegisteredMutation<
    "public",
    { id: GenericId<Table>; update: ArrayBuffer },
    Promise<null>
  >;
};

/**
 * The builders for functions that can execute on a device as well as on the deployment. Each
 * takes a Convex definition and returns the registered function to export.
 *
 * @typeParam DataModel The replicated data model of the application schema.
 */
export class Replicated<DataModel extends GenericDataModel> {
  readonly query: Builder<GenericQueryCtx<DataModel>, "query", "public"> = (definition) =>
    replicatedQuery(queryGeneric, this.installation, definition);
  readonly internalQuery: Builder<GenericQueryCtx<DataModel>, "query", "internal"> = (definition) =>
    replicatedQuery(internalQueryGeneric, this.installation, definition);
  readonly mutation: Builder<EmbeddedMutationCtx<DataModel>, "mutation", "public"> = (definition) =>
    replicatedMutation(mutationGeneric, this.installation, definition);
  readonly internalMutation: Builder<EmbeddedMutationCtx<DataModel>, "mutation", "internal"> = (
    definition,
  ) => replicatedMutation(internalMutationGeneric, this.installation, definition);

  constructor(private readonly installation: Installation) {}

  /**
   * The two functions that serve one collaborative document field, ready to export from a
   * module: the capability query an open handle holds live, named after the field, and the
   * mutation that applies the handle's updates, named `<field>Apply`. `authorize` runs for
   * both, against the row's plain columns, and throws to refuse.
   *
   * @example
   * ```ts
   * export const { body, bodyApply } = replicated.doc("documents", "body", {
   *   authorize: async (ctx, id) => {
   *     if (!(await ctx.db.get(id))) throw new Error("Document not found.");
   *   },
   * });
   * ```
   */
  doc<
    Table extends TableNamesInDataModel<DataModel>,
    Field extends string & keyof DocumentByName<DataModel, Table>,
  >(
    table: Table,
    field: Field,
    options: { authorize: DocAuthorize<DataModel, Table> },
  ): EmbeddedDocFunctions<DataModel, Table, Field>;
  doc<Table extends TableNamesInDataModel<DataModel>>(
    table: Table,
    field: string,
    { authorize }: { authorize: DocAuthorize<DataModel, Table> },
  ): Record<
    string,
    RegisteredQuery<"public", never, unknown> | RegisteredMutation<"public", never, unknown>
  > {
    return {
      [field]: this.query({
        merge: { [table]: [] },
        args: { id: v.id(table) },
        returns: v.object({
          field: v.string(),
          kind: v.literal("docField"),
          rowId: v.string(),
          table: v.string(),
        }),
        handler: async (ctx, args) => {
          await authorize(ctx, args.id);
          return docField(table, args.id, field);
        },
      }),
      [`${field}Apply`]: this.mutation({
        merge: { [table]: [] },
        args: { id: v.id(table), update: v.bytes() },
        returns: v.null(),
        handler: async (ctx, args) => {
          await authorize(ctx, args.id);
          await ctx.db.field.merge(table, args.id, field, { update: args.update });
          return null;
        },
      }),
    };
  }
}
