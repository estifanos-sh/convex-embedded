import type {
  ArgsArrayForOptionalValidator,
  ArgsArrayToObject,
  DefaultArgsForOptionalValidator,
  DefaultFunctionArgs,
  FunctionReference,
  GenericDatabaseReader,
  GenericDatabaseWriter,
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
import type { Sandboxed } from "../../../../docs/spec/runtime/bundler.yaml";
import type { Action, Device, Mutation, Query } from "../../../../docs/spec/runtime/local.yaml";

/** {@link Sandboxed} */
type Members<T> = Pick<T, keyof T>;

/** {@link Query} */
export type LocalQueryCtx<DataModel extends GenericDataModel> = Omit<
  RuntimeQueryCtx<DataModel>,
  "db" | "storage"
> & { db: Members<GenericDatabaseReader<DataModel>> };

/** {@link Mutation} */
export type LocalMutationCtx<DataModel extends GenericDataModel> = Omit<
  RuntimeMutationCtx<DataModel>,
  "db" | "scheduler" | "storage"
> & {
  db: Members<GenericDatabaseWriter<DataModel>>;
  scheduler: ActionScheduler;
  storage: StorageWriter;
};

/** {@link Action} */
export type LocalActionCtx<DataModel extends GenericDataModel> = RuntimeActionCtx<DataModel>;

/** {@link Device} */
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

/** {@link Query} */
export type LocalQuery<
  Visibility extends FunctionVisibility,
  Args extends DefaultFunctionArgs,
  Returns,
> = LocalFunction<"query", Visibility, Args, Returns>;

/** {@link Mutation} */
export type LocalMutation<
  Visibility extends FunctionVisibility,
  Args extends DefaultFunctionArgs,
  Returns,
> = LocalFunction<"mutation", Visibility, Args, Returns>;

/** {@link Action} */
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

/** {@link Device} */
export type LocalBuilder<
  Kind extends LocalKind,
  DataModel extends GenericDataModel,
  Visibility extends FunctionVisibility,
> = <
  ArgsValidator extends PropertyValidators | void | GenericValidator,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> =
    ReturnValueForOptionalValidator<ReturnsValidator>,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(definition: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  handler: (ctx: LocalCtx<Kind, DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => LocalFunction<Kind, Visibility, ArgsArrayToObject<OneOrZeroArgs>, Awaited<ReturnValue>>;
