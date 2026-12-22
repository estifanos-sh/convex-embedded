import { ConvexError } from "convex/values";
import type {
  ArgsArrayForOptionalValidator,
  ArgsArrayToObject,
  DataModelFromSchemaDefinition,
  DefaultArgsForOptionalValidator,
  DocumentByName,
  GenericMutationCtx,
  GenericQueryCtx,
  QueryMeta,
  RegisteredMutation,
  RegisteredQuery,
  ReturnValueForOptionalValidator,
  TableNamesInDataModel,
} from "convex/server";
import {
  internalMutationGeneric,
  internalQueryGeneric,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";

import { EmbeddedError, errorMessage, hostedError, hostedFailure } from "../lib/error";
import { Overrun } from "./overrun";
import type schema from "./schema";
import type { Bridged } from "../../../../docs/spec/errors/codes.yaml";

export type DataModel = DataModelFromSchemaDefinition<typeof schema>;
export type QueryCtx = GenericQueryCtx<DataModel>;
export type MutationCtx = GenericMutationCtx<DataModel>;
export type Doc<Table extends TableNamesInDataModel<DataModel>> = DocumentByName<DataModel, Table>;
export type Id<Table extends TableNamesInDataModel<DataModel>> = Doc<Table>["_id"];

type Validated = PropertyValidators | GenericValidator | void;

type ComponentBuilder<
  Ctx,
  Registered extends "query" | "mutation",
  Visibility extends "public" | "internal",
> = <
  Args extends Validated,
  Returns extends Validated,
  Value extends ReturnValueForOptionalValidator<Returns> = ReturnValueForOptionalValidator<Returns>,
  Rest extends ArgsArrayForOptionalValidator<Args> = DefaultArgsForOptionalValidator<Args>,
>(definition: {
  args?: Args;
  returns?: Returns;
  handler: (ctx: Ctx, ...args: Rest) => Value;
}) => Registered extends "query"
  ? RegisteredQuery<Visibility, ArgsArrayToObject<Rest>, Promise<Awaited<Value>>>
  : RegisteredMutation<Visibility, ArgsArrayToObject<Rest>, Promise<Awaited<Value>>>;

/** {@link Bridged} */
// docs/engineering/shape.yaml, Builders
class Component {
  readonly query: ComponentBuilder<QueryCtx, "query", "public"> = (definition) =>
    queryGeneric({
      get args() {
        return definition.args;
      },
      get returns(): Validated {
        return definition.returns;
      },
      handler: async (ctx, ...args) => await Component.run(ctx, definition.handler, args),
    });
  readonly internalQuery: ComponentBuilder<QueryCtx, "query", "internal"> = (definition) =>
    internalQueryGeneric({
      get args() {
        return definition.args;
      },
      get returns(): Validated {
        return definition.returns;
      },
      handler: async (ctx, ...args) => await Component.run(ctx, definition.handler, args),
    });
  readonly mutation: ComponentBuilder<MutationCtx, "mutation", "public"> = (definition) =>
    mutationGeneric({
      get args() {
        return definition.args;
      },
      get returns(): Validated {
        return definition.returns;
      },
      handler: async (ctx, ...args) => await Component.run(ctx, definition.handler, args),
    });
  readonly internalMutation: ComponentBuilder<MutationCtx, "mutation", "internal"> = (definition) =>
    internalMutationGeneric({
      get args() {
        return definition.args;
      },
      get returns(): Validated {
        return definition.returns;
      },
      handler: async (ctx, ...args) => await Component.run(ctx, definition.handler, args),
    });

  private static async run<Ctx extends { meta: QueryMeta }, Rest extends unknown[], Value>(
    ctx: Ctx,
    handler: (ctx: Ctx, ...args: Rest) => Value,
    args: Rest,
  ): Promise<Awaited<Value>> {
    try {
      return await handler(ctx, ...args);
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      if (error instanceof ConvexError) throw error;
      throw (
        (await new Overrun(ctx).refuse(error)) ??
        hostedError("EMBEDDED_INVARIANT", errorMessage(error))
      );
    }
  }
}

const component = new Component();

export const query: ComponentBuilder<QueryCtx, "query", "public"> = component.query;
export const internalQuery: ComponentBuilder<QueryCtx, "query", "internal"> =
  component.internalQuery;
export const mutation: ComponentBuilder<MutationCtx, "mutation", "public"> = component.mutation;
export const internalMutation: ComponentBuilder<MutationCtx, "mutation", "internal"> =
  component.internalMutation;
