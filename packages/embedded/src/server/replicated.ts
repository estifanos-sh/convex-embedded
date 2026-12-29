import {
  internalMutationGeneric,
  internalQueryGeneric,
  mutationGeneric,
  queryGeneric,
  type ArgsArrayForOptionalValidator,
  type ArgsArrayToObject,
  type DefaultFunctionArgs,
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

import type { Loads } from "../../../../docs/spec/queries.yaml";
import type { Internal } from "../../../../docs/spec/runtime/meta.yaml";
import type { Installation } from "./installation";
import type { MutationDefinition } from "./write";
import type { QueryDefinition } from "./query";
import type { Opened, Plain, Sealed } from "../schema/sealed";
import type { Opened as OpenedLaw } from "../../../../docs/spec/fields/sealed.yaml";
import type { Mutated } from "../../../../docs/spec/runtime/client.yaml";
import type { Truth } from "../../../../docs/spec/mutations/replay.yaml";

type TableName<DataModel extends GenericDataModel> = TableNamesInDataModel<DataModel>;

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

/** {@link OpenedLaw} */
export type Open = <const Inputs extends readonly unknown[], Result>(
  inputs: Inputs,
  compute: (opened: { -readonly [Key in keyof Inputs]: Plain<Inputs[Key]> }) => Result,
) => Promise<Sealed<Result>>;

/** {@link OpenedLaw} */
export interface Opener {
  open: Open;
}

export type EmbeddedMutationCtx<DataModel extends GenericDataModel> = Omit<
  GenericMutationCtx<DataModel>,
  "db"
> & {
  db: Writer<DataModel>;
};

export type EmbeddedQueryCtx<DataModel extends GenericDataModel> = Omit<
  GenericQueryCtx<DataModel>,
  "db"
> & {
  db: Reader<DataModel>;
};

export type MutationCtx = Omit<GenericMutationCtx<GenericDataModel>, "db"> & {
  db: GenericDatabaseWriter<GenericDataModel>;
  open: (inputs: unknown, compute?: unknown) => Promise<unknown>;
};

type ArgsValidator = PropertyValidators | void | GenericValidator;
type ReturnsValidator = PropertyValidators | GenericValidator | void;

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

type Handler<Ctx, Value, Rest extends unknown[]> = (ctx: Ctx, ...args: Rest) => Value;

type OpenedArgs<Args extends DefaultFunctionArgs> = { [Key in keyof Args]: Plain<Args[Key]> };

/** docs/spec/fields/sealed.yaml, Blind */
type Signature<
  Ctx,
  Registered extends "query" | "mutation",
  Visibility extends "public" | "internal",
  Accepted,
> = <
  Args extends ArgsValidator,
  Returns extends ReturnsValidator,
  Value extends ReturnValueForOptionalValidator<Returns> = ReturnValueForOptionalValidator<Returns>,
  Rest extends ArgsArrayForOptionalValidator<Args> = DefaultArgsForOptionalValidator<Args>,
>(
  definition: (Definition<Ctx, Args, Returns, Value, Rest> | Handler<Ctx, Value, Rest>) & Accepted,
) => Registered extends "query"
  ? RegisteredQuery<Visibility, OpenedArgs<ArgsArrayToObject<Rest>>, Opened<Value>>
  : RegisteredMutation<Visibility, OpenedArgs<ArgsArrayToObject<Rest>>, Opened<Value>>;

declare const unreachable: unique symbol;

interface Unreachable {
  readonly [unreachable]: never;
}

type Builder<
  Ctx,
  Convex,
  Registered extends "query" | "mutation",
  Visibility extends "public" | "internal",
> = Signature<Ctx, Registered, Visibility, unknown> &
  Signature<Convex, Registered, Visibility, Unreachable>;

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

// docs/engineering/shape.yaml, Builders
export class Replicated<
  DataModel extends GenericDataModel,
  Reached extends GenericDataModel = DataModel,
> {
  /** {@link Loads} */
  readonly query: Builder<
    EmbeddedQueryCtx<DataModel>,
    GenericQueryCtx<DataModel>,
    "query",
    "public"
  > = (definition) =>
    this.registrar.query(queryGeneric, this.installation, Replicated.define(definition));
  /** {@link Internal} */
  readonly internalQuery: Builder<
    EmbeddedQueryCtx<DataModel>,
    GenericQueryCtx<DataModel>,
    "query",
    "internal"
  > = (definition) =>
    this.registrar.query(internalQueryGeneric, this.installation, Replicated.define(definition));
  /** {@link Mutated}, {@link Truth} */
  readonly mutation: Builder<
    EmbeddedMutationCtx<Reached> & Opener,
    GenericMutationCtx<Reached>,
    "mutation",
    "public"
  > = (definition) =>
    this.registrar.mutation(mutationGeneric, this.installation, Replicated.define(definition));
  /** {@link Internal} */
  readonly internalMutation: Builder<
    EmbeddedMutationCtx<Reached> & Opener,
    GenericMutationCtx<Reached>,
    "mutation",
    "internal"
  > = (definition) =>
    this.registrar.mutation(
      internalMutationGeneric,
      this.installation,
      Replicated.define(definition),
    );

  constructor(
    private readonly installation: Installation,
    private readonly registrar: Registrar,
  ) {}

  private static define<
    Ctx,
    Args extends ArgsValidator,
    Returns extends ReturnsValidator,
    Value,
    Rest extends unknown[],
  >(
    definition: Definition<Ctx, Args, Returns, Value, Rest> | Handler<Ctx, Value, Rest>,
  ): Definition<Ctx, Args, Returns, Value, Rest> {
    return typeof definition === "function" ? { handler: definition } : definition;
  }
}
