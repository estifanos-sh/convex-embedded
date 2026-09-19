import type { GenericDataModel } from "convex/server";
import type { GenericValidator, ObjectType, PropertyValidators, Validator } from "convex/values";
import type {
  ActionCtx,
  FunctionPlacement,
  FunctionVisibility,
  MutationCtx,
  QueryCtx,
  RegisteredAction,
  RegisteredMutation,
  RegisteredQuery,
} from "../../src/runtime/functions";

interface QueryDefinition<DM extends GenericDataModel, Args extends PropertyValidators, Output> {
  args?: Args;
  returns?: Validator<Output, any, any>;
  visibility?: FunctionVisibility;
  merge?: Readonly<Record<string, readonly string[]>>;
  handler: (ctx: QueryCtx<DM>, args: ObjectType<Args>) => Output | Promise<Output>;
}

interface MutationDefinition<DM extends GenericDataModel, Args extends PropertyValidators, Output> {
  args?: Args;
  returns?: Validator<Output, any, any>;
  visibility?: FunctionVisibility;
  merge?: Readonly<Record<string, readonly string[]>>;
  handler: (ctx: MutationCtx<DM>, args: ObjectType<Args>) => Output | Promise<Output>;
}

interface ActionDefinition<DM extends GenericDataModel, Args extends PropertyValidators, Output> {
  args?: Args;
  returns?: Validator<Output, any, any>;
  visibility?: FunctionVisibility;
  handler: (ctx: ActionCtx<DM>, args: ObjectType<Args>) => Output | Promise<Output>;
}

interface QueryBuilder<DM extends GenericDataModel> {
  <Args extends PropertyValidators, Output>(
    def: QueryDefinition<DM, Args, Output>,
  ): RegisteredQuery;
}

interface MutationBuilder<DM extends GenericDataModel> {
  <Args extends PropertyValidators, Output>(
    def: MutationDefinition<DM, Args, Output>,
  ): RegisteredMutation;
}

interface Functions<DM extends GenericDataModel> {
  replicated: { query: QueryBuilder<DM>; mutation: MutationBuilder<DM> };
  remote: {
    query: QueryBuilder<DM>;
    mutation: MutationBuilder<DM>;
    action: <Args extends PropertyValidators, Output>(
      def: ActionDefinition<DM, Args, Output>,
    ) => RegisteredAction;
  };
}

export function defineFunctions<DM extends GenericDataModel>(): Functions<DM> {
  const query =
    (placement: FunctionPlacement): QueryBuilder<DM> =>
    (def) => ({
      kind: "query",
      placement,
      args: def.args,
      returns: def.returns as GenericValidator | undefined,
      visibility: def.visibility,
      merge: def.merge,
      handler: def.handler as unknown as RegisteredQuery["handler"],
    });
  const mutation =
    (placement: FunctionPlacement): MutationBuilder<DM> =>
    (def) => ({
      kind: "mutation",
      placement,
      args: def.args,
      returns: def.returns as GenericValidator | undefined,
      visibility: def.visibility,
      merge: def.merge,
      handler: def.handler as unknown as RegisteredMutation["handler"],
    });
  return {
    replicated: { query: query("replicated"), mutation: mutation("replicated") },
    remote: {
      query: query("remote"),
      mutation: mutation("remote"),
      action: (def) => ({
        kind: "action",
        placement: "remote",
        args: def.args,
        returns: def.returns as GenericValidator | undefined,
        visibility: def.visibility,
        handler: def.handler as unknown as RegisteredAction["handler"],
      }),
    },
  };
}
