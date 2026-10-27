import type {
  ArgsArrayForOptionalValidator,
  ArgsArrayToObject,
  DefaultArgsForOptionalValidator,
  DefaultFunctionArgs,
  FunctionReference,
  GenericDataModel,
  ReturnValueForOptionalValidator,
  StorageWriter,
} from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";

import type {
  ActionCtx as RuntimeActionCtx,
  ActionScheduler,
  FunctionVisibility,
  MutationCtx as RuntimeMutationCtx,
  QueryCtx as RuntimeQueryCtx,
} from "../client/functions";

/** Local-query context without host storage. @typeParam DataModel Application data model. */
export type LocalQueryCtx<DataModel extends GenericDataModel> = Omit<
  RuntimeQueryCtx<DataModel>,
  "storage"
>;

/**
 * Local-mutation context; its scheduler schedules device-only functions with the mutation's
 * commit, and its storage is Convex's mutation storage, a file it stores uploading as any file the
 * device stores.
 *
 * @typeParam DataModel Application data model.
 */
export type LocalMutationCtx<DataModel extends GenericDataModel> = Omit<
  RuntimeMutationCtx<DataModel>,
  "scheduler" | "storage"
> & { scheduler: ActionScheduler; storage: StorageWriter };

/**
 * Local-action context: Convex's action context on the device. Each `runQuery` and `runMutation`
 * is its own transaction, and the scheduler schedules device-only functions.
 *
 * @typeParam DataModel Application data model.
 */
export type LocalActionCtx<DataModel extends GenericDataModel> = RuntimeActionCtx<DataModel>;

/**
 * A function that executes only in the device runtime: a Convex `FunctionReference`, so Convex's
 * `useQuery`, `useMutation`, `useAction`, `usePaginatedQuery` and the client's `query`,
 * `mutation` and `action` take it, and `FunctionArgs` and `FunctionReturnType` read it.
 *
 * @typeParam Kind Function category.
 * @typeParam Visibility Public or internal visibility.
 * @typeParam Args Validated argument object.
 * @typeParam Returns Handler result.
 * @remarks Local functions are registered in the generated device manifest, never deployed as Convex functions.
 */
export type LocalFunction<
  Kind extends LocalKind,
  Visibility extends FunctionVisibility,
  Args extends DefaultFunctionArgs,
  Returns,
> = FunctionReference<Kind, Visibility, Args, Returns> & {
  readonly kind: Kind;
  readonly placement: "local";
  readonly visibility: Visibility;
};

/** Local-only query declaration. @typeParam Visibility Function visibility. @typeParam Args Argument object. @typeParam Returns Query result. */
export type LocalQuery<
  Visibility extends FunctionVisibility,
  Args extends DefaultFunctionArgs,
  Returns,
> = LocalFunction<"query", Visibility, Args, Returns>;

/** Local-only mutation declaration. @typeParam Visibility Function visibility. @typeParam Args Argument object. @typeParam Returns Mutation result. */
export type LocalMutation<
  Visibility extends FunctionVisibility,
  Args extends DefaultFunctionArgs,
  Returns,
> = LocalFunction<"mutation", Visibility, Args, Returns>;

/** Local-only action declaration. @typeParam Visibility Function visibility. @typeParam Args Argument object. @typeParam Returns Action result. */
export type LocalAction<
  Visibility extends FunctionVisibility,
  Args extends DefaultFunctionArgs,
  Returns,
> = LocalFunction<"action", Visibility, Args, Returns>;

type LocalKind = "query" | "mutation" | "action";

type LocalCtx<Kind extends LocalKind, DataModel extends GenericDataModel> = Kind extends "query"
  ? LocalQueryCtx<DataModel>
  : Kind extends "mutation"
    ? LocalMutationCtx<DataModel>
    : LocalActionCtx<DataModel>;

/**
 * Registers a local function of one kind with Convex-style validators and a device-only handler.
 *
 * @typeParam Kind Query, mutation, or action.
 * @typeParam DataModel Application data model.
 * @typeParam Visibility Public or internal visibility.
 * @returns A typed local declaration for the generated device manifest.
 */
export type LocalBuilder<
  Kind extends LocalKind,
  DataModel extends GenericDataModel,
  Visibility extends FunctionVisibility,
> = <
  ArgsValidator extends PropertyValidators | void | GenericValidator,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> = any,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(definition: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  handler: (ctx: LocalCtx<Kind, DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => LocalFunction<Kind, Visibility, ArgsArrayToObject<OneOrZeroArgs>, Awaited<ReturnValue>>;
