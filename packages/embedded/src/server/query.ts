import { Loaded } from "../component/loaded";
import {
  EMBEDDED_ERROR_CODES,
  EmbeddedDefinitionError,
  type EmbeddedErrorCode,
  EmbeddedInvalidArgumentError,
  hostedError,
  mistaken,
  uncaught,
  unreached,
  vouched,
} from "../lib/error";
import { reach } from "../contract/reach";
import { record } from "../lib/record";
import { inlineFields } from "../schema/embedded";
import type { ComponentApi } from "../component/_generated/component";
import type {
  FunctionReference,
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  GenericQueryCtx,
  TransactionMetrics,
  QueryBuilder,
  RegisteredQuery,
  TransactionLimits as Limits,
} from "convex/server";
import { getFunctionName } from "convex/server";
import {
  asObjectValidator,
  ConvexError,
  type GenericId,
  v,
  type GenericValidator,
  type Infer,
  type PropertyValidators,
} from "convex/values";

import { valueText } from "../client/shown";
import { validateJson, worded } from "../client/validate";
import { Value } from "../client/value";
import type { Readings } from "./readings";
import { pinned } from "../runtime/context/scheduler";
import { argued as given, limited, staled } from "../runtime/context/values";
import { type Answered, type Ask } from "./answer";
import type { QueryTransport } from "./queried";
import { Bounds } from "./bounds";
import { Capture } from "./capture";
import type { Walked } from "./walked";
import { Declared } from "./declared";
import { Evaluation, type Draw } from "./evaluation";
import { Lineages } from "./lineage";
import { applicationName, componentPath, installedPath, referencePath } from "./hosted";
import { GET_SESSION } from "./session";
import type { Installation } from "./installation";
import { Transport } from "./transport";
import { Clones } from "./clones";
import { Syscalls } from "./syscalls";
import { Nest } from "./nest";
import type { Queries } from "./queries";
import { Meter } from "../component/meter";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { REPLICA_TABLE } from "../component/revision";
import type { Internal } from "../../../../docs/spec/runtime/meta.yaml";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Nested, Reduced, Stand, Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Arguments, Unplaced, RefusalCodes } from "../../../../docs/spec/queries/watches.yaml";
import type {
  Query as PageLimits,
  Text,
} from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Hosted } from "../../../../docs/spec/sync/reset.md";
import type { Behind } from "../../../../docs/spec/storage/ids.md";
import type { Replicas, Bound } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";
import type { Random, Serial } from "../../../../docs/spec/mutations/nested.yaml";

export type TransactionLimits = {
  bytesRead: number;
  databaseQueries: number;
  documentsRead: number;
};

type EmbeddedComponent = ComponentApi<string | undefined>;

/** {@link PageLimits} */
export const PAGE_HELD: Partial<Usage> = {
  documentsRead: LIMITS.pageDocumentsRead,
  bytesRead: LIMITS.pageBytesRead,
  databaseQueries: LIMITS.pageIndexRanges,
};

export const PAGE_LIMITS: Partial<Usage> = {
  documentsRead: LIMITS.documentsRead - LIMITS.pageDocumentsRead,
  bytesRead: LIMITS.bytesRead - LIMITS.pageBytesRead,
  databaseQueries: LIMITS.indexRanges - LIMITS.pageIndexRanges,
};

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

/** {@link Unreturned} */
export type QueryRow = Infer<ReturnType<typeof trackedRowValidator>>;

export type QueryDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

export type QueryArgs = Extract<ReturnType<typeof asObjectValidator>, { kind: "object" }>;

export type QueryHandler = (ctx: GenericQueryCtx<GenericDataModel>, args: unknown) => unknown;

/** {@link Stand} */
export const mintedValidator = () =>
  v.object({
    cursor: v.string(),
    table: v.string(),
    fields: v.array(v.string()),
    rows: v.array(v.string()),
  });
export type Minted = Infer<ReturnType<typeof mintedValidator>>;

/** {@link Unreturned} */
export const rangedValidator = () =>
  v.union(v.literal("scan"), v.literal("unique"), v.literal("both"));
export type Ranged = Infer<ReturnType<typeof rangedValidator>>;

export const trackedRowValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    fields: v.any(),
    /** docs/spec/fields/disclosure.yaml, Capability */
    merged: v.array(v.object({ field: v.string(), digest: v.string() })),
    lazy: v.optional(v.array(v.string())),
    /** {@link Unreturned} */
    handed: v.optional(v.any()),
    /** {@link Unreturned} */
    ranged: v.optional(rangedValidator()),
    /** docs/spec/runtime/schema.yaml, Versioned */
    embedded: v.optional(v.any()),
    /** docs/spec/sync/peers.yaml, Snapshot */
    units: v.optional(v.bytes()),
    ...inlineFields(),
  });

export const transportResultValidator = () =>
  v.union(
    v.object({
      embeddedResult: v.literal("answered"),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
      paged: v.optional(v.literal(true)),
    }),
    v.object({
      embeddedResult: v.literal("refused"),
      message: v.string(),
      data: v.optional(v.string()),
      /** docs/spec/errors/codes.yaml, Forged */
      embedded: v.optional(v.literal(true)),
    }),
    v.object({
      embeddedResult: v.literal("ineligible"),
      reason: v.union(v.literal("foreign"), v.literal("cycle")),
    }),
  );

/** docs/spec/queries/pagination.yaml, Single */
export const paginatedValidator = () => v.object({ usage: v.record(v.string(), v.number()) });
export type Paginated = Infer<ReturnType<typeof paginatedValidator>>;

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
  const run = new QueryRun(installation, definition.handler as QueryHandler, args, declared);
  const registered = base({
    ...(args === undefined ? {} : { args }),
    ...(definition.returns === undefined ? {} : { returns: definition.returns }),
    handler: async (ctx: GenericQueryCtx<GenericDataModel>, authored: Record<string, unknown>) => {
      const ran = await run.hosted(
        Meter.guard(ctx, new Loaded(ctx.meta, installation.loads, { kind: "unstarted" })),
        authored,
      );
      if (ran.kind === "thrown") throw ran.error;
      return ran.walked.value;
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: run,
  });
}

export type Ran =
  | { kind: "returned"; walked: Walked; capture: Capture }
  | { kind: "thrown"; error: unknown; capture: Capture | undefined };

export class QueryRun {
  constructor(
    readonly installation: Installation,
    private readonly handler: QueryHandler,
    /** {@link Arguments} */
    readonly args: QueryArgs | undefined,
    /** {@link Nested} */
    readonly declared: Declared,
  ) {}

  /** {@link Arguments} */
  get transport(): GenericValidator {
    return v.object({ [Transport.FIELD]: v.any(), [Transport.ARGS]: this.args ?? v.any() });
  }

  /** {@link Hosted} */
  hosted(
    ctx: GenericQueryCtx<GenericDataModel>,
    authored: Record<string, unknown>,
    watched = false,
    evaluation?: Evaluation,
    readings?: Readings,
  ): Promise<Ran> {
    return this.#run(ctx, authored, undefined, watched, evaluation, readings);
  }

  carried(
    ctx: GenericQueryCtx<GenericDataModel>,
    authored: unknown,
    transport: QueryTransport,
    stack: string[],
    evaluation?: Evaluation,
    readings?: Readings,
    bounds?: Bounds,
  ): Promise<Ran> {
    return this.#run(ctx, authored, { transport, stack }, false, evaluation, readings, bounds);
  }

  /** {@link Caller} */
  async #run(
    called: GenericQueryCtx<GenericDataModel>,
    authored: unknown,
    carried: { transport: QueryTransport; stack: string[] } | undefined,
    watched: boolean,
    evaluation: Evaluation | undefined,
    readings: Readings | undefined,
    given?: Bounds,
  ): Promise<Ran> {
    const transport = carried?.transport;
    const { installation } = this;
    const bounds = given ?? new Bounds(called, installation.component.rows.page);
    const ctx = bounds.observe(called);
    const meter = new Meter(ctx);
    const capture = new Capture(
      ctx,
      installation,
      undefined,
      transport !== undefined,
      bounds,
      undefined,
      readings,
    );
    if (watched) capture.watch();
    const { turn, tally } = capture;
    const metrics = async (): Promise<TransactionMetrics> => {
      const held = await ctx.meta.getTransactionMetrics();
      if (tally === undefined) return held;
      return (await readings?.read(async () => tally.shown(held))) ?? tally.shown(held);
    };
    const queries = replicatedRunQuery(
      installation,
      capture.lineages,
      transport === undefined
        ? (reference, args, options) => ctx.runQuery(reference, args, options)
        : (reference, args, options) =>
            disclosedRevisions(
              (held, heldArgs, heldOptions) => ctx.runQuery(held, heldArgs, heldOptions),
              capture,
              reference,
              args,
              options,
            ),
      (reference, args, options, drawn) =>
        new Nest(ctx, capture).query(
          reference,
          args,
          options,
          drawn,
          carried === undefined
            ? undefined
            : {
                installation: carried.transport.installation,
                stack: carried.stack,
                ...(carried.transport.page === undefined ? {} : { page: carried.transport.page }),
              },
        ),
    );
    /** {@link Serial} */
    const appCtx = {
      ...ctx,
      db: capture,
      meta: {
        ...(evaluation?.pin(ctx.meta) ?? ctx.meta),
        getTransactionMetrics: () => turn.after(async () => Meter.shown(await metrics())),
      },
      storage: {
        ...ctx.storage,
        getUrl: async (id: GenericId<"_storage">) => {
          const url = await turn.act(() => ctx.storage.getUrl(id));
          capture.asked.url(id, url);
          return url;
        },
        getMetadata: async (id: GenericId<"_storage">) => {
          const metadata = await turn.act(() => ctx.storage.getMetadata(id));
          capture.asked.document(id, metadata);
          return metadata;
        },
      },
      runQuery: queryCall("query", evaluation, async (reference, args, options, drawn) => {
        const call = () => queries(reference, args, options, drawn);
        const queued = carried !== undefined && applicationName(reference) !== undefined;
        return await (queued ? turn.queue(call) : turn.after(call));
      }),
    };
    const clones = new Clones();
    const syscalls = new Syscalls();
    clones.open();
    syscalls.open();
    try {
      const { bound } = await capture.lineages.bind({ bound: Value.clone(authored) });
      /** {@link Arguments}, {@link Behind} */
      if (transport?.page === true) {
        if (this.args !== undefined && Value.plain(bound) === undefined)
          throw new EmbeddedInvalidArgumentError(
            worded.argument(
              `Expected to receive an object as the function's argument. Instead received: ${valueText(bound)}`,
            ),
          );
        validateJson(bound, this.declared.authored, worded.argument, capture.lineages);
      }
      const from = transport?.page === true ? await meter.used() : undefined;
      const handled = async (): Promise<Walked> => {
        const answered: unknown = await this.handler(appCtx, bound);
        await turn.settle();
        return capture.answer(answered, transport?.ask !== undefined);
      };
      const walked = await (evaluation?.run(handled) ?? handled());
      if (from !== undefined) QueryRun.#held(from, await meter.used(), capture.paging?.usage ?? {});
      return { kind: "returned", walked, capture };
    } catch (thrown) {
      await turn.settle();
      /** {@link RefusalCodes} */
      const error = uncaught(thrown);
      return { kind: "thrown", error: (await meter.refuse(error)) ?? error, capture };
    } finally {
      syscalls.close();
      clones.close();
    }
  }

  /** {@link PageLimits}, {@link Text} */
  static #held(this: void, from: Usage, to: Usage, paged: Partial<Usage>): void {
    for (const metric of Limit.METRICS) {
      const limit = PAGE_LIMITS[metric];
      if (limit === undefined) continue;
      if (to[metric] - from[metric] - (paged[metric] ?? 0) > limit)
        throw new ConvexError({
          code: "EMBEDDED_INADMISSIBLE",
          refusal: "limitExceeded",
          message: Limit.text(metric),
        });
    }
  }
}

type Reference<Kind extends "query" | "mutation"> = FunctionReference<Kind, "public" | "internal">;

type Called = { transactionLimits?: TransactionLimits | undefined; useStaleSnapshot?: boolean };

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
  const called = (
    reference: Reference<"query">,
    args?: Record<string, unknown>,
    options?: Called,
  ) => {
    const stale = staled(kind, options);
    return sent(reference, args, options?.transactionLimits, stale);
  };
  return called as GenericQueryCtx<DataModel>["runQuery"];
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
  const called = (
    reference: Reference<"mutation">,
    args?: Record<string, unknown>,
    options?: { transactionLimits?: Limits | undefined },
  ) => sent(reference, args, options?.transactionLimits);
  return called as GenericMutationCtx<DataModel>["runMutation"];
}

/** {@link Reduced} */
export async function invokeQueryCapture(
  ctx: GenericQueryCtx<GenericDataModel>,
  component: EmbeddedComponent,
  functionName: string,
  args: unknown,
  ask: Ask,
  queries: Queries,
  evaluation: Evaluation,
  bounds: Bounds,
): Promise<{
  answered?: Answered;
  continueCursor: string | null;
  isDone: boolean;
  refused?: Refused;
}> {
  const transport: QueryTransport = {
    installation: componentIdentity(component),
    stack: [],
    page: true,
    ask,
  };
  const inline = queries.find(functionName);
  if (inline === undefined)
    throw hostedError(
      "EMBEDDED_INVARIANT",
      `${functionName} is placed but its read's module holds no such query.`,
    );
  const result = await inline.inline(ctx, transport, args, evaluation, bounds);
  if (result.embeddedResult === "ineligible") {
    throw ineligibleQuery(`${result.reason}.`);
  }
  if (result.embeddedResult === "refused") {
    return {
      continueCursor: null,
      isDone: true,
      refused: decodeRefused(result.message, result.data, result.embedded === true),
    };
  }
  const { embeddedResult: _answered, ...answer } = result;
  return answer;
}

/** {@link RefusalCodes} */
export interface Refused {
  message: string;
  code?: string;
  refusal?: string;
  data?: string;
}

function decodeRefused(message: string, data: string | undefined, embedded: boolean): Refused {
  if (data === undefined) return { message };
  const fields = record(Value.parse(data));
  const code = fields?.code;
  if (!embedded || typeof code !== "string" || !Object.hasOwn(EMBEDDED_ERROR_CODES, code))
    return { message, data };
  return {
    message: typeof fields?.message === "string" ? fields.message : message,
    code,
    ...(typeof fields?.refusal === "string" ? { refusal: fields.refusal } : {}),
  };
}

export function componentIdentity(component: EmbeddedComponent): string {
  const path = referencePath(component.fields.tails);
  if (path === undefined) {
    throw hostedError(
      "EMBEDDED_INVARIANT",
      "Embedded component pull reference has no component path.",
    );
  }
  return path;
}

function ineligibleQuery(message: string) {
  return hostedError("EMBEDDED_DEFINITION", message);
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

/** {@link Replicas} */
async function disclosedRevisions(
  read: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options: Called,
  ) => Promise<unknown>,
  capture: Capture,
  reference: Reference<"query">,
  args: Record<string, unknown>,
  options: Called,
): Promise<unknown> {
  const path = componentPath(reference) ?? "";
  const listed = path.endsWith("/rev/list");
  const newest = path.endsWith("/rev/newest");
  const single = path.endsWith("/rev/get") || path.endsWith("/rev/scoped");
  if (!listed && !newest && !single) return await read(reference, args, options);
  const answered = await read(reference, { ...args, disclose: true }, options);
  const held = record(answered);
  const revisions = newest
    ? Array.isArray(answered)
      ? answered
      : []
    : listed
      ? Array.isArray(held?.page)
        ? held.page
        : []
      : held
        ? [held]
        : [];
  const bare = revisions.map((revision: unknown) => {
    if (revision === null) return null;
    const { row, ...rest } = record(revision) ?? {};
    const disclosed = record(row);
    if (disclosed !== undefined) {
      capture.add([
        {
          table: REPLICA_TABLE,
          rowId: String(disclosed.id),
          fields: disclosed.fields,
          merged: [],
          handed: rest,
          ...(single ? {} : { ranged: "scan" as const }),
        },
      ]);
    }
    return rest;
  });
  if (newest) return bare;
  if (!listed) return held === undefined ? answered : bare[0];
  return { ...held, page: bare };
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
