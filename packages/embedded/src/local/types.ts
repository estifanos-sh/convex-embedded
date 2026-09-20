import type {
  ArgsArrayForOptionalValidator,
  ArgsArrayToObject,
  DefaultArgsForOptionalValidator,
  GenericDataModel,
  ReturnValueForOptionalValidator,
} from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";

import type {
  ActionCtx as RuntimeActionCtx,
  FunctionVisibility,
  MutationCtx as RuntimeMutationCtx,
  QueryCtx as RuntimeQueryCtx,
} from "../runtime/functions";
import type { LedgerReader } from "../runtime/ledger";

/** Local-query context without host storage. @typeParam DataModel Application data model. */
export type LocalQueryCtx<DataModel extends GenericDataModel> = Omit<
  RuntimeQueryCtx<DataModel>,
  "storage"
>;

/** Local-mutation context without host scheduling or storage. @typeParam DataModel Application data model. */
export type LocalMutationCtx<DataModel extends GenericDataModel> = Omit<
  RuntimeMutationCtx<DataModel>,
  "scheduler" | "storage"
>;

/** Local-action context with read-only ledger access. @typeParam DataModel Application data model. */
export type LocalActionCtx<DataModel extends GenericDataModel> = Omit<
  RuntimeActionCtx<DataModel>,
  "scheduler" | "storage" | "runAction"
> & {
  readonly ledger: LedgerReader;
};

declare const localFunction: unique symbol;

/**
 * Opaque declaration of a function that executes only in the device runtime.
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
  Args,
  Returns,
> = {
  readonly kind: Kind;
  readonly placement: "local";
  readonly visibility: Visibility;
  readonly [localFunction]: [Args, Returns];
};

/** Any public local query, as a constraint. */
export type PublicLocalQuery = LocalQuery<"public", any, any>;
/** Any public local mutation, as a constraint. */
export type PublicLocalMutation = LocalMutation<"public", any, any>;

/** Local-only query declaration. @typeParam Visibility Function visibility. @typeParam Args Argument object. @typeParam Returns Query result. */
export type LocalQuery<Visibility extends FunctionVisibility, Args, Returns> = LocalFunction<
  "query",
  Visibility,
  Args,
  Returns
>;

/** Local-only mutation declaration. @typeParam Visibility Function visibility. @typeParam Args Argument object. @typeParam Returns Mutation result. */
export type LocalMutation<Visibility extends FunctionVisibility, Args, Returns> = LocalFunction<
  "mutation",
  Visibility,
  Args,
  Returns
>;

/** Local-only action declaration. @typeParam Visibility Function visibility. @typeParam Args Argument object. @typeParam Returns Action result. */
export type LocalAction<Visibility extends FunctionVisibility, Args, Returns> = LocalFunction<
  "action",
  Visibility,
  Args,
  Returns
>;

type LocalKind = "query" | "mutation" | "action";

/** Extracts a local function's argument object. @typeParam F Local function declaration. */
export type LocalFunctionArgs<F> =
  F extends LocalFunction<LocalKind, FunctionVisibility, infer Args, unknown> ? Args : never;

/** Extracts the promise-wrapped return type of a local function. @typeParam F Local function declaration. */
export type LocalFunctionReturns<F> =
  F extends LocalFunction<LocalKind, FunctionVisibility, unknown, infer Returns>
    ? Promise<Awaited<Returns>>
    : never;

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
}) => LocalFunction<
  Kind,
  Visibility,
  ArgsArrayToObject<OneOrZeroArgs>,
  Kind extends "action" ? Awaited<ReturnValue> : ReturnValue
>;

/** Device-only function builders bound to an application data model. @typeParam DataModel Application data model. */
export type LocalBuilders<DataModel extends GenericDataModel> = {
  query: LocalBuilder<"query", DataModel, "public">;
  mutation: LocalBuilder<"mutation", DataModel, "public">;
  internalQuery: LocalBuilder<"query", DataModel, "internal">;
  internalMutation: LocalBuilder<"mutation", DataModel, "internal">;
  internalAction: LocalBuilder<"action", DataModel, "internal">;
};
