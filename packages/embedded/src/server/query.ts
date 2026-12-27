import { Loaded } from "../component/loaded";
import {
  EmbeddedDefinitionError,
  type EmbeddedErrorCode,
  hostedError,
  mistaken,
  uncaught,
  unreached,
  vouched,
} from "../lib/error";
import { reach } from "../contract/reach";
import { record } from "../lib/record";
import type {
  AdvancedRunQueryOptions,
  ArgsAndOptions,
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  GenericQueryCtx,
  QueryBuilder,
  RegisteredQuery,
  TransactionLimits as Limits,
} from "convex/server";
import { getFunctionName } from "convex/server";
import {
  asObjectValidator,
  v,
  type GenericValidator,
  type PropertyValidators,
} from "convex/values";

import { Value } from "../client/value";
import { pinned } from "../runtime/context/scheduler";
import { argued as given, limited, staled } from "../runtime/context/values";
import { callable, Declared } from "./declared";
import { Evaluation, type Draw } from "./evaluation";
import { Lineages } from "./lineage";
import { Reader } from "./reader";
import { Rows } from "../lib/rows";
import { applicationName, componentPath, installedPath, referencePath } from "./hosted";
import { GET_SESSION } from "./session";
import type { Installation } from "./installation";
import { Transport } from "./transport";
import { Clones } from "./clones";
import { Syscalls } from "./syscalls";
import { Watched } from "./watched";
import { Nest } from "./nest";
import { Meter } from "../component/meter";
import { Limit } from "../lib/limit";
import type { Internal } from "../../../../docs/spec/runtime/meta.yaml";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Nested } from "../../../../docs/spec/sync/pages.yaml";
import type { Arguments, Unplaced, RefusalCodes } from "../../../../docs/spec/queries/watches.yaml";
import type { Bound } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Random, Serial } from "../../../../docs/spec/mutations/nested.yaml";

export type FunctionManifest = Record<
  string,
  Record<
    string,
    {
      kind: "query" | "mutation" | "action";
      placement: "replicated" | "remote";
      visibility: "public" | "internal";
      /** {@link Rooted} */
      audiences?: Readonly<Record<string, string>>;
    }
  >
>;
export type Placements = Readonly<
  Record<
    string,
    Readonly<
      Record<
        string,
        Pick<FunctionManifest[string][string], "kind" | "placement" | "visibility" | "audiences">
      >
    >
  >
>;

export type QueryDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

export type QueryArgs = Extract<ReturnType<typeof asObjectValidator>, { kind: "object" }>;

export type QueryHandler = (ctx: GenericQueryCtx<GenericDataModel>, args: unknown) => unknown;

export function replicatedQuery<Visibility extends FunctionVisibility, Ctx>(
  base: QueryBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: QueryDefinition<Ctx>,
): RegisteredQuery<Visibility, never, unknown> {
  const args = definition.args ? asObjectValidator(definition.args) : undefined;
  if (args !== undefined && args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded query arguments must be an object validator.");
  }
  const declared = new Declared(args?.fields, definition.returns ?? undefined);
  const handler: QueryHandler = callable(definition.handler);
  const run = new QueryRun(installation, handler, args, declared);
  const registered = base({
    ...(args === undefined ? {} : { args }),
    ...(definition.returns === undefined ? {} : { returns: definition.returns }),
    handler: async (ctx: GenericQueryCtx<GenericDataModel>, authored: Record<string, unknown>) => {
      return await run.called(
        Meter.guard(ctx, new Loaded(ctx.meta, installation.loads, { kind: "unstarted" })),
        authored,
      );
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: run,
  });
}

export class QueryRun {
  constructor(
    readonly installation: Installation,
    readonly handler: QueryHandler,
    /** {@link Arguments} */
    readonly args: QueryArgs | undefined,
    /** {@link Nested} */
    readonly declared: Declared,
  ) {}

  /** {@link Arguments} */
  get transport(): GenericValidator {
    return v.object({ [Transport.FIELD]: v.any(), [Transport.ARGS]: this.args ?? v.any() });
  }

  /** {@link Arguments}, {@link Caller} */
  lineages(ctx: GenericQueryCtx<GenericDataModel>): Lineages {
    return new Lineages(ctx, this.installation, {
      get: async (table, id) => await ctx.db.get(table, id),
      asks: true,
    });
  }

  /** {@link Caller}, {@link SupersededLaw} */
  async called(
    ctx: GenericQueryCtx<GenericDataModel>,
    authored: unknown,
    watched?: Watched,
  ): Promise<unknown> {
    const { installation } = this;
    const lineages = this.lineages(ctx);
    const scoped = new Rows<true>();
    const db = new Reader(ctx.db, installation, () => lineages, scoped, false, watched);
    const run: Parameters<typeof replicatedRunQuery>[2] = (reference, args, options) =>
      ctx.runQuery(reference, args, options);
    /** {@link SupersededLaw} */
    const nested: Parameters<typeof replicatedRunQuery>[3] =
      watched === undefined
        ? run
        : (reference, args, options, drawn) =>
            new Nest(ctx, watched).query(reference, args, options, drawn);
    const runQuery = queryCall(
      "query",
      undefined,
      replicatedRunQuery(installation, lineages, run, nested),
    );
    /** docs/spec/runtime/globals.yaml, Drawn */
    const clones = watched === undefined ? undefined : new Clones();
    const syscalls = new Syscalls();
    clones?.open();
    syscalls.open();
    try {
      const { bound } = await lineages.bind({ bound: Value.clone(authored) });
      return await this.handler({ ...ctx, db, runQuery }, bound);
    } catch (thrown) {
      /** {@link RefusalCodes} */
      const error = uncaught(thrown);
      throw (await new Meter(ctx).refuse(error)) ?? error;
    } finally {
      syscalls.close();
      clones?.close();
    }
  }
}

type Reference<Kind extends "query" | "mutation"> = FunctionReference<Kind, "public" | "internal">;

type Future<Kind extends "query" | "mutation"> = FunctionReference_future<
  Kind,
  "public" | "internal"
>;

type Called = { transactionLimits?: Limits | undefined; useStaleSnapshot?: boolean };

/** {@link Random}, {@link Serial} */
export function queryCall<DataModel extends GenericDataModel>(
  kind: "query" | "mutation",
  evaluation: Evaluation | undefined,
  call: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options: Called | undefined,
    drawn: Draw | undefined,
  ) => Promise<unknown>,
): GenericQueryCtx<DataModel>["runQuery"] {
  const sent = async (
    reference: Reference<"query">,
    args: Record<string, unknown> | undefined,
    limits: Called["transactionLimits"],
    stale: boolean,
  ) => {
    const taken = given(args);
    const target = pinned(reference);
    return await call(
      target,
      taken,
      { ...(stale ? { useStaleSnapshot: true } : {}), ...limited(limits) },
      applicationName(target) === undefined
        ? undefined
        : (evaluation?.draw() ?? Evaluation.drawn()),
    );
  };
  function called<Query extends Reference<"query"> | Future<"query">>(
    reference: Query,
    ...rest: ArgsAndOptions<Query, AdvancedRunQueryOptions>
  ): Promise<FunctionReturnType<Query>>;
  function called(
    reference: Reference<"query">,
    args?: Record<string, unknown>,
    options?: Called,
  ): Promise<unknown> {
    const stale = staled(kind, options);
    return sent(reference, args, options?.transactionLimits, stale);
  }
  return called;
}

/** {@link Serial} */
export function mutationCall<DataModel extends GenericDataModel>(
  call: (
    reference: Reference<"mutation">,
    args: Record<string, unknown>,
    options?: { transactionLimits?: Limits | undefined },
  ) => Promise<unknown>,
): GenericMutationCtx<DataModel>["runMutation"] {
  const sent = async (
    reference: Reference<"mutation">,
    args: Record<string, unknown> | undefined,
    limits: Limits | undefined,
  ) => {
    const taken = given(args);
    return await call(pinned(reference), taken, limited(limits));
  };
  function called<Mutation extends Reference<"mutation"> | Future<"mutation">>(
    reference: Mutation,
    ...rest: ArgsAndOptions<Mutation, { transactionLimits?: Limits }>
  ): Promise<FunctionReturnType<Mutation>>;
  function called(
    reference: Reference<"mutation">,
    args?: Record<string, unknown>,
    options?: { transactionLimits?: Limits | undefined },
  ): Promise<unknown> {
    return sent(reference, args, options?.transactionLimits);
  }
  return called;
}

/** {@link Unplaced} */
export function ensureReplicated(
  manifest: Placements | undefined,
  target: FunctionReference<"query" | "mutation", "public" | "internal"> | string,
  kind: "query" | "mutation",
): void {
  const refusal = unplaced(manifest, target, kind);
  if (refusal === undefined) return;
  throw refusal.convex === true
    ? mistaken(refusal.message)
    : hostedError(refusal.code, refusal.message);
}

/** {@link Internal}, {@link Unplaced} */
export function unplaced(
  manifest: Placements | undefined,
  target: FunctionReference<"query" | "mutation", "public" | "internal"> | string,
  kind: "query" | "mutation",
): { code: EmbeddedErrorCode; message: string; convex?: true } | undefined {
  const name = typeof target === "string" ? target : getFunctionName(target);
  const separator = name.indexOf(":");
  const moduleId = separator < 0 ? name : name.slice(0, separator);
  const exportName = separator < 0 ? "default" : name.slice(separator + 1);
  const declared = manifest?.[moduleId]?.[exportName];
  const code = "EMBEDDED_INVALID_ARGUMENT";
  if (declared === undefined && manifest === undefined)
    return typeof target === "string"
      ? undefined
      : {
          code: "EMBEDDED_UNSUPPORTED",
          message: `Embedded replicated functions cannot call app function ${name} without trusted placement metadata.`,
        };
  if (declared === undefined && typeof target !== "string" && name.startsWith("local/"))
    return { code, message: reach("called", `local function ${name}`) };
  if (declared === undefined || (typeof target === "string" && declared.visibility === "internal"))
    return { code, message: reach("absent", name) };
  if (typeof target !== "string" && declared.kind !== kind) {
    const word = { query: "Query", mutation: "Mutation", action: "Action" } as const;
    return {
      code,
      convex: true,
      message: `Trying to execute ${Limit.path(name)} as ${word[kind]}, but it is defined as ${word[declared.kind]}.`,
    };
  }
  if (declared.kind !== kind || declared.placement !== "replicated")
    return {
      code: "EMBEDDED_UNSUPPORTED",
      message:
        typeof target === "string"
          ? `Embedded ${kind} replication cannot invoke ${declared.placement} ${declared.kind} ${name}.`
          : reach("called", `${declared.placement} ${declared.kind} ${name}`),
    };
  return undefined;
}

/** {@link Principal} */
export function replicatedRunQuery(
  { replicated, manifest }: Installation,
  lineages: Lineages,
  call: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options: Called,
  ) => Promise<unknown>,
  nested: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options: Called,
    drawn: Draw | undefined,
  ) => Promise<unknown>,
): Parameters<typeof queryCall>[2] {
  return async (reference, args, options = {}, drawn) => {
    const component = componentPath(reference);
    if (component !== undefined) {
      /** {@link Bound} */
      const where = component.endsWith("/rev/list") ? record(args.where) : undefined;
      let bound = args;
      if (where !== undefined) {
        const lineage = await lineages.bound(String(where.table), String(where.rowId));
        bound = { ...args, where: { ...where, lineage, hosted: where.rowId } };
      } else if (component.endsWith("/rev/placed"))
        bound = {
          ...args,
          lineage: await lineages.refusal(String(args.place)),
          hosted: args.place,
        };
      return projectComponentQueryResult(
        replicated,
        component,
        await call(reference, bound, options).catch((error: unknown) => {
          throw vouched(error);
        }),
      );
    }
    if (referencePath(reference) === referencePath(GET_SESSION))
      return await call(reference, args, options);
    const installed = installedPath(reference);
    if (installed !== undefined) throw unreached(`component function ${installed}`);
    ensureReplicated(manifest, reference, "query");
    return await nested(reference, args, options, drawn);
  };
}

export function projectComponentQueryResult(
  replicated: ReadonlySet<string>,
  path: string,
  result: unknown,
): unknown {
  if (path.endsWith("/rev/get") || path.endsWith("/rev/scoped"))
    return projectRevision(replicated, result);
  if (path.endsWith("/rev/newest")) {
    if (!Array.isArray(result))
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "Embedded newest revisions returned a malformed result.",
      );
    return result.map((revision) => projectRevision(replicated, revision));
  }
  if (path.endsWith("/rev/list")) {
    if (
      typeof result !== "object" ||
      result === null ||
      !("page" in result) ||
      !Array.isArray(result.page)
    ) {
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "Embedded revision list returned a malformed result.",
      );
    }
    return {
      ...result,
      page: result.page.map((revision) => projectRevision(replicated, revision)),
    };
  }
  return result;
}

export function projectRevision(replicated: ReadonlySet<string>, revision: unknown): unknown {
  if (revision === null) return null;
  const fields = record(revision);
  if (fields === undefined) {
    throw hostedError("EMBEDDED_INVARIANT", "Embedded revision returned a malformed result.");
  }
  const table = String(fields.table);
  if (!replicated.has(table)) throw unreached(reach("revisions", table));
  const value = fields.deleted === true ? undefined : record(fields.value);
  return value === undefined ? fields : { ...fields, value };
}
