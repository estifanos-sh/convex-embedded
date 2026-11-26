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

import type { Internal } from "../../../../docs/spec/runtime/meta.yaml";
import type { Installation } from "./installation";
import type { MutationDefinition } from "./mutation";
import type { QueryDefinition } from "./query";
import type { Opened, Plain } from "../schema/sealed";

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

/** A replicated function's bare handler, Convex's second form: no validators, the context and arguments alone. */
type Handler<Ctx, Value, Rest extends unknown[]> = (ctx: Ctx, ...args: Rest) => Value;

/** A function's arguments with each sealed one as its plaintext: only a top-level one is sealed. */
type OpenedArgs<Args extends DefaultFunctionArgs> = { [Key in keyof Args]: Plain<Args[Key]> };

/**
 * Convex's generic builder signature over a replicated definition or a bare handler. The handler
 * sees each sealed value as `Sealed<T>`; the registered function takes and answers `T`, which an
 * Embedded client seals at the call and opens at delivery (docs/spec/fields/sealed.yaml, Blind).
 */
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

/** What no definition holds: a signature that takes it accepts nothing. */
interface Unreachable {
  readonly [unreachable]: never;
}

/**
 * A replicated builder: its signature over the replicated context, then one over Convex's that
 * accepts nothing. TypeScript infers a data model from the last signature, and cannot through
 * the replicated context, so the second lets a function taking Convex's
 * `QueryBuilder<DataModel, Visibility>` (convex-helpers' `customQuery`) infer `DataModel`; a
 * handler typed on Convex's context of a wider model matches neither.
 */
type Builder<
  Ctx,
  Convex,
  Registered extends "query" | "mutation",
  Visibility extends "public" | "internal",
> = Signature<Ctx, Registered, Visibility, unknown> &
  Signature<Convex, Registered, Visibility, Unreachable>;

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
 * takes a Convex definition, or a bare handler, and returns the registered function to export, as Convex's `query`
 * and `mutation` do; a query's `ctx.db` reaches the replicated tables, and a mutation's the
 * deployment's own too, whose runs the deployment decides. See `/guide/functions`.
 *
 * @typeParam DataModel The replicated data model of the application schema.
 * @typeParam Reached What a mutation's `ctx.db` reaches: the replicated tables and the deployment's.
 */
export class Replicated<
  DataModel extends GenericDataModel,
  Reached extends GenericDataModel = DataModel,
> {
  /**
   * A query that runs on the device against the rows it holds, and on the deployment. Online, a
   * device's answer waits for the deployment's copy of what it reads; offline the store answers.
   * Paginated queries read as Convex's on either side.
   *
   * @example
   * ```ts
   * export const get = replicated.query({
   *   args: { id: v.id("documents") },
   *   returns: v.union(v.null(), v.object({ likes: v.number(), tags: v.array(v.string()) })),
   *   handler: async (ctx, args) => {
   *     const meta = await ctx.db
   *       .query("meta")
   *       .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
   *       .first();
   *     return meta === null ? null : { likes: meta.likes, tags: [...meta.tags].sort() };
   *   },
   * });
   * ```
   */
  readonly query: Builder<
    EmbeddedQueryCtx<DataModel>,
    GenericQueryCtx<DataModel>,
    "query",
    "public"
  > = (definition) =>
    this.registrar.query(queryGeneric, this.installation, Replicated.define(definition));
  /**
   * An internal replicated query: a replicated function's `ctx.runQuery(internal.x.y, args)` runs
   * it, on the device against the rows it holds and on the deployment, and so do the deployment's
   * own functions. A client never calls it, as with Convex's `internalQuery`: {@link Internal}.
   */
  readonly internalQuery: Builder<
    EmbeddedQueryCtx<DataModel>,
    GenericQueryCtx<DataModel>,
    "query",
    "internal"
  > = (definition) =>
    this.registrar.query(internalQueryGeneric, this.installation, Replicated.define(definition));
  /**
   * A mutation that commits on the device, online or offline, and that the deployment runs again
   * on what it holds; that run is the truth. The device's run sees the clock and random draws the
   * deployment's replays (`Date.now()`, `new Date()`, `Math.random`, `crypto`). A run the handler
   * throws on settles `EMBEDDED_REJECTED`, one past a Convex limit or a record's bound
   * `EMBEDDED_INADMISSIBLE`; neither writes on the deployment, and the device keeps its version as a
   * `rejected` revision. Its `ctx.scheduler` schedules a hosted function (a local one is refused `EMBEDDED_INVALID_ARGUMENT`), from the
   * deployment's run.
   */
  readonly mutation: Builder<
    EmbeddedMutationCtx<Reached>,
    GenericMutationCtx<Reached>,
    "mutation",
    "public"
  > = (definition) =>
    this.registrar.mutation(mutationGeneric, this.installation, Replicated.define(definition));
  /**
   * An internal replicated mutation: the deployment runs it when another function or the
   * scheduler calls it, writing replicated tables as a device's replay does.
   */
  readonly internalMutation: Builder<
    EmbeddedMutationCtx<Reached>,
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
