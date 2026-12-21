import {
  EMBEDDED_ERROR_CODES,
  EmbeddedDefinitionError,
  type EmbeddedErrorCode,
  hostedError,
  RedactedError,
  vouched,
} from "../lib/error";
import { record } from "../lib/record";
import { inlineFields, unitValidator } from "../schema/embedded";
import type { ComponentApi } from "../component/_generated/component";
import type {
  FunctionReference,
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
  ConvexError,
  v,
  type GenericValidator,
  type Infer,
  type PropertyValidators,
} from "convex/values";

import { Value } from "../client/value";
import { answeredValidator, type Answered, type Ask } from "./answer";
import { Crossed } from "./crossed";
import type { QueryTransport, QueryTransportResult } from "./queried";
import type { Queries } from "./queries";
import { type Keyring } from "./bounds";
import { Capture } from "./capture";
import { Lineages } from "./lineage";
import { boundaryValidator, readValidator } from "../component/pages";
import type { Read } from "./reads";
import { componentPath, installedPath, referencePath } from "./hosted";
import { GET_SESSION } from "./session";
import type { Installation } from "./installation";
import { Transport } from "./transport";
import { Clones } from "./clones";
import { Syscalls } from "./syscalls";
import { Meter } from "../component/meter";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { REPLICA_TABLE } from "../component/revision";
import type { Internal } from "../../../../docs/spec/runtime/meta.yaml";
import type { Principal } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Reduced, Stand, Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Arguments, Unplaced, RefusalCodes } from "../../../../docs/spec/queries/watches.yaml";
import type { Query as PageLimits } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Hosted } from "../../../../docs/spec/sync/reset.md";
import type { Replicas, Bound } from "../../../../docs/spec/mutations/revisions.yaml";
import type { Rooted } from "../../../../docs/spec/fields/sealed.yaml";

type TransactionLimits = { bytesRead: number; databaseQueries: number; documentsRead: number };

type EmbeddedComponent = ComponentApi<string | undefined>;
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
export type Boundary = Infer<ReturnType<typeof boundaryValidator>>;
export type Start = Infer<ReturnType<typeof startValidator>>;
export type Measured = Infer<ReturnType<typeof measuredValidator>>;

/** {@link Unreturned} */
export type QueryRow = Infer<ReturnType<typeof trackedRowValidator>>;

export type QueryDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

export type QueryArgs = Extract<ReturnType<typeof asObjectValidator>, { kind: "object" }>;

export type QueryHandler = (
  ctx: GenericQueryCtx<GenericDataModel>,
  args: Record<string, unknown>,
) => unknown;

/** {@link Stand} */
export const mintedValidator = () =>
  v.object({
    cursor: v.string(),
    table: v.string(),
    fields: v.array(v.string()),
    rows: v.array(v.string()),
  });
export type Minted = Infer<ReturnType<typeof mintedValidator>>;

export const startValidator = () =>
  v.object({ cursor: v.union(v.string(), v.null()), near: v.bytes() });

export const measuredValidator = () => v.object({ rows: v.number(), reached: v.boolean() });

export const trackedRowValidator = () =>
  v.object({
    table: v.string(),
    rowId: v.string(),
    fields: v.any(),
    mergeFields: v.array(v.string()),
    lazy: v.optional(v.array(v.string())),
    /** {@link Unreturned} */
    handed: v.optional(v.any()),
    /** docs/spec/runtime/schema.yaml, Versioned */
    embedded: v.optional(v.any()),
    /** docs/spec/sync/peers.yaml, Ranked */
    units: v.optional(v.array(unitValidator())),
    ...inlineFields(),
  });

export const transportResultValidator = () =>
  v.union(
    v.object({
      embeddedResult: v.literal("answered"),
      answered: v.optional(answeredValidator()),
      bytes: v.optional(v.number()),
      continueCursor: v.union(v.string(), v.null()),
      isDone: v.boolean(),
      reads: v.array(readValidator()),
      start: v.optional(startValidator()),
      measured: v.optional(measuredValidator()),
      journaled: v.optional(v.literal(true)),
    }),
    v.object({
      embeddedResult: v.literal("eligible"),
      result: v.any(),
      rows: v.array(trackedRowValidator()),
      reads: v.array(readValidator()),
      start: v.optional(startValidator()),
      measured: v.optional(measuredValidator()),
      journaled: v.optional(v.literal(true)),
      minted: v.optional(v.array(mintedValidator())),
    }),
    v.object({
      embeddedResult: v.literal("refused"),
      message: v.string(),
      data: v.optional(v.string()),
      /** docs/spec/errors/codes.yaml, Forged */
      embedded: v.optional(v.literal(true)),
      reads: v.array(readValidator()),
      /** docs/spec/queries/pagination.yaml, Single */
      journaled: v.optional(v.literal(true)),
    }),
    v.object({
      embeddedResult: v.literal("ineligible"),
      reason: v.union(v.literal("foreign"), v.literal("cycle")),
    }),
  );

export function replicatedQuery<Visibility extends FunctionVisibility, Ctx>(
  base: QueryBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: QueryDefinition<Ctx>,
): RegisteredQuery<Visibility, never, unknown> {
  const args = asObjectValidator(definition.args ?? {});
  if (args.kind !== "object") {
    throw new EmbeddedDefinitionError("Embedded query arguments must be an object validator.");
  }
  if (Object.hasOwn(args.fields, Transport.FIELD)) {
    throw new EmbeddedDefinitionError(`Embedded query argument ${Transport.FIELD} is reserved.`);
  }
  const run = new QueryRun(installation, definition.handler as QueryHandler, args);
  const registered = base({
    args,
    ...(definition.returns === undefined ? {} : { returns: definition.returns }),
    handler: async (ctx: GenericQueryCtx<GenericDataModel>, authored: Record<string, unknown>) => {
      const ran = await run.hosted(Meter.guard(ctx, installation.loads), authored);
      if (ran.kind === "thrown") throw ran.error;
      return ran.value;
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: run,
  });
}

export type Ran =
  | { kind: "returned"; value: unknown; capture: Capture }
  | { kind: "thrown"; error: unknown; capture: Capture | undefined };

export class QueryRun {
  constructor(
    readonly installation: Installation,
    private readonly handler: QueryHandler,
    readonly args: QueryArgs,
  ) {}

  /** {@link Hosted} */
  hosted(ctx: GenericQueryCtx<GenericDataModel>, authored: Record<string, unknown>): Promise<Ran> {
    return this.#run(ctx, authored, undefined, []);
  }

  carried(
    ctx: GenericQueryCtx<GenericDataModel>,
    authored: Record<string, unknown>,
    transport: QueryTransport,
    stack: string[],
  ): Promise<Ran> {
    return this.#run(ctx, authored, transport, stack);
  }

  async #run(
    ctx: GenericQueryCtx<GenericDataModel>,
    authored: Record<string, unknown>,
    transport: QueryTransport | undefined,
    stack: string[],
  ): Promise<Ran> {
    const { installation } = this;
    const meter = new Meter(ctx);
    const from = transport?.page === true ? await meter.used() : undefined;
    const capture = new Capture(
      ctx,
      installation,
      undefined,
      undefined,
      transport !== undefined,
      transport?.keys,
      undefined,
      {
        ...(transport?.boundary === undefined ? {} : { boundary: transport.boundary }),
        ...(transport?.measure === undefined ? {} : { measure: transport.measure }),
        ...(transport?.ask?.bytes === undefined ? {} : { room: transport.ask.bytes }),
        tails: transport?.ask?.follows !== undefined,
      },
    );
    const appCtx = {
      ...ctx,
      db: capture,
      runQuery: replicatedRunQuery(
        installation,
        capture.lineages,
        transport === undefined
          ? (reference, args, options) => runQuery(ctx, reference, args, options)
          : (reference, args, options) =>
              disclosedRevisions(
                (held, heldArgs, heldOptions) => runQuery(ctx, held, heldArgs, heldOptions),
                capture,
                reference,
                args,
                options,
              ),
        transport === undefined
          ? undefined
          : async (reference, args, options) => {
              // docs/spec/sync/pages.yaml, Nested
              const name = getFunctionName(reference);
              const nested = transported(
                await runQuery(
                  ctx,
                  new Transport(name).reference<"query">(),
                  withTransport(args, {
                    installation: transport.installation,
                    stack,
                    ...(transport.page === undefined ? {} : { page: transport.page }),
                    ...(transport.keys === undefined ? {} : { keys: transport.keys }),
                  }),
                  options,
                ),
              );
              if (nested.embeddedResult === "ineligible") {
                throw ineligibleQuery("nested query is not local-capable.");
              }
              if (nested.embeddedResult === "answered")
                throw hostedError("EMBEDDED_INVARIANT", "A nested query answered a page's read.");
              capture.reads?.add(nested.reads);
              if (nested.journaled === true) capture.journal();
              if (nested.embeddedResult === "refused") throw nestedRefusal(nested);
              if (nested.reads.length > 0) capture.page();
              capture.add(nested.rows);
              capture.minted.push(...(nested.minted ?? []));
              return nested.result;
            },
      ),
    };
    const clones = new Clones();
    const syscalls = new Syscalls();
    clones.open();
    syscalls.open();
    try {
      const value = await this.handler(appCtx, await capture.lineages.bind(Value.clone(authored)));
      if (from !== undefined) QueryRun.#held(from, await meter.used(), capture.paged);
      return { kind: "returned", value, capture };
    } catch (thrown) {
      /** {@link RefusalCodes} */
      return { kind: "thrown", error: (await meter.refuse(thrown)) ?? thrown, capture };
    } finally {
      syscalls.close();
      clones.close();
    }
  }

  /** {@link Reduced} */
  static discards(this: void, ran: Extract<Ran, { kind: "returned" }>, transport: QueryTransport) {
    const { measured } = ran.capture;
    if (transport.measure === undefined || measured === undefined) return false;
    if (measured.rows === 0) return transport.ask?.past === true;
    return measured.rows < (ran.capture.reads?.list().at(-1)?.page.rows ?? 0);
  }

  /** {@link PageLimits} */
  static #held(this: void, from: Usage, to: Usage, paged: Partial<Usage>): void {
    for (const metric of Limit.METRICS) {
      const limit = PAGE_LIMITS[metric];
      if (limit === undefined) continue;
      if (to[metric] - from[metric] - (paged[metric] ?? 0) > limit)
        throw new ConvexError({
          code: "EMBEDDED_INADMISSIBLE",
          refusal: "limitExceeded",
          message: new Limit(metric, limit).text,
        });
    }
  }
}

type Reference<Kind extends "query" | "mutation"> = FunctionReference<Kind, "public" | "internal">;

type Nested = { transactionLimits?: TransactionLimits | undefined; useStaleSnapshot?: boolean };

export function queryCall<DataModel extends GenericDataModel>(
  call: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options?: Nested,
  ) => Promise<unknown>,
): GenericQueryCtx<DataModel>["runQuery"] {
  return call as GenericQueryCtx<DataModel>["runQuery"];
}

export function mutationCall<DataModel extends GenericDataModel>(
  call: (
    reference: Reference<"mutation">,
    args: Record<string, unknown>,
    options?: { transactionLimits?: Limits | undefined },
  ) => Promise<unknown>,
): GenericMutationCtx<DataModel>["runMutation"] {
  return call as GenericMutationCtx<DataModel>["runMutation"];
}

/** {@link Reduced} */
export async function invokeQueryCapture(
  ctx: GenericQueryCtx<GenericDataModel>,
  component: EmbeddedComponent,
  functionName: string,
  args: unknown,
  ask: Ask,
  queries: Queries,
  boundary?: Boundary,
  measure?: Boundary,
  keys?: Keyring,
): Promise<{
  answered?: Answered;
  continueCursor: string | null;
  isDone: boolean;
  reads: Read[];
  refused?: Refused;
  start?: Start;
  measured?: Measured;
  journaled?: true;
  bytes?: number;
}> {
  const transport: QueryTransport = {
    installation: componentIdentity(component),
    stack: [],
    page: true,
    ask,
    ...(boundary === undefined ? {} : { boundary }),
    ...(measure === undefined ? {} : { measure }),
    ...(keys === undefined ? {} : { keys }),
  };
  const inline = queries.find(functionName);
  if (inline === undefined)
    throw hostedError(
      "EMBEDDED_INVARIANT",
      `${functionName} is placed but defineEmbedded's modules hold no such query.`,
    );
  let result: QueryTransportResult;
  try {
    /** {@link Reduced} */
    await runQuery(
      ctx,
      new Transport(functionName).reference<"query">(),
      withTransport(args, { ...transport, validate: true }),
    );
    result = await inline.inline(ctx, transport, record(args) ?? {});
  } catch (thrown) {
    const refused = argumentRefused(thrown);
    if (refused === undefined) throw thrown;
    return { continueCursor: null, isDone: true, reads: [], refused };
  }
  if (result.embeddedResult === "ineligible") {
    throw ineligibleQuery(`${result.reason}.`);
  }
  if (result.embeddedResult === "refused") {
    return {
      continueCursor: null,
      isDone: true,
      reads: result.reads,
      refused: decodeRefused(result.message, result.data, result.embedded === true),
      ...(result.journaled === undefined ? {} : { journaled: result.journaled }),
    };
  }
  if (result.embeddedResult === "eligible")
    throw hostedError("EMBEDDED_INVARIANT", "A page's run answered no reduced answer.");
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

/** {@link Arguments} */
function argumentRefused(thrown: unknown): Refused | undefined {
  if (thrown instanceof ConvexError || !(thrown instanceof Error)) return undefined;
  if (!thrown.message.includes("ArgumentValidationError")) return undefined;
  return { message: thrown.message, code: "EMBEDDED_INVALID_ARGUMENT" };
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

function withTransport(args: unknown, transport: QueryTransport): Record<string, unknown> {
  if (typeof args !== "object" || args === null || Array.isArray(args)) {
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Embedded query arguments must be an object.");
  }
  if (Object.hasOwn(args, Transport.FIELD)) {
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      `Embedded query argument ${Transport.FIELD} is reserved.`,
    );
  }
  return { ...args, [Transport.FIELD]: transport };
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

async function runQuery(
  ctx: GenericQueryCtx<GenericDataModel>,
  reference: FunctionReference<"query", "public" | "internal">,
  args: Record<string, unknown>,
  options: Nested = {},
): Promise<unknown> {
  return await ctx.runQuery(reference, args, {
    ...options,
    transactionLimits: options.transactionLimits ?? {},
  });
}

function ineligibleQuery(message: string) {
  return hostedError("EMBEDDED_DEFINITION", message);
}

function nestedRefusal(
  refused: Extract<QueryTransportResult, { embeddedResult: "refused" }>,
): Error {
  if (refused.data === undefined) return new RedactedError(refused.message);
  const data = new ConvexError(Value.convex(Value.parse(refused.data)));
  return refused.embedded === true ? vouched(data) : data;
}

function transported(value: unknown): QueryTransportResult {
  const answer = record(value);
  if (
    answer?.embeddedResult === "answered" ||
    answer?.embeddedResult === "eligible" ||
    answer?.embeddedResult === "ineligible" ||
    answer?.embeddedResult === "refused"
  )
    return Crossed.decode(transportResultValidator(), answer);
  throw hostedError(
    "EMBEDDED_INVARIANT",
    "An Embedded query transport answered no transport result.",
  );
}

/** {@link Unplaced} */
export function ensureReplicated(
  manifest: Placements | undefined,
  target: FunctionReference<"query" | "mutation", "public" | "internal"> | string,
  kind: "query" | "mutation",
): void {
  const refusal = unplaced(manifest, target, kind);
  if (refusal !== undefined) throw hostedError(refusal.code, refusal.message);
}

/** {@link Internal}, {@link Unplaced} */
export function unplaced(
  manifest: Placements | undefined,
  target: FunctionReference<"query" | "mutation", "public" | "internal"> | string,
  kind: "query" | "mutation",
): { code: EmbeddedErrorCode; message: string } | undefined {
  const name = typeof target === "string" ? target : getFunctionName(target);
  const separator = name.indexOf(":");
  const moduleId = separator < 0 ? name : name.slice(0, separator);
  const exportName = separator < 0 ? "default" : name.slice(separator + 1);
  const declared = manifest?.[moduleId]?.[exportName];
  if (declared === undefined) {
    if (typeof target === "string")
      return manifest === undefined
        ? undefined
        : {
            code: "EMBEDDED_INVALID_ARGUMENT",
            message: `Could not find public function for '${name}'.`,
          };
    return {
      code: "EMBEDDED_UNSUPPORTED",
      message: `Embedded replicated functions cannot call app function ${name} without trusted placement metadata.`,
    };
  }
  if (typeof target === "string" && declared.visibility === "internal")
    return {
      code: "EMBEDDED_INVALID_ARGUMENT",
      message: `Could not find public function for '${name}'.`,
    };
  if (declared.kind !== kind || declared.placement !== "replicated")
    return {
      code: "EMBEDDED_UNSUPPORTED",
      message:
        typeof target === "string"
          ? `Embedded ${kind} replication cannot invoke ${declared.placement} ${declared.kind} ${name}.`
          : `Embedded replicated functions cannot call ${declared.placement} ${declared.kind} ${name}.`,
    };
  return undefined;
}

/** {@link Principal} */
export function replicatedRunQuery<DataModel extends GenericDataModel>(
  { tableNames, manifest }: Installation,
  lineages: Lineages,
  call: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options: Nested,
  ) => Promise<unknown>,
  nested: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options: Nested,
  ) => Promise<unknown> = call,
): GenericQueryCtx<DataModel>["runQuery"] {
  return queryCall(async (reference, args, options = {}) => {
    const component = componentPath(reference);
    if (component !== undefined) {
      /** {@link Bound} */
      const where = component.endsWith("/rev/list") ? record(args.where) : undefined;
      const bound =
        where === undefined
          ? args
          : {
              ...args,
              where: {
                ...where,
                lineage: (await lineages.row(String(where.table), String(where.rowId), undefined))
                  .id,
              },
            };
      return projectComponentQueryResult(
        tableNames,
        component,
        await call(reference, bound, options).catch((error: unknown) => {
          throw vouched(error);
        }),
      );
    }
    if (referencePath(reference) === referencePath(GET_SESSION))
      return await call(reference, args, options);
    const installed = installedPath(reference);
    if (installed !== undefined)
      throw hostedError(
        "EMBEDDED_UNSUPPORTED",
        `Replicated functions cannot access component function ${installed}.`,
      );
    ensureReplicated(manifest, reference, "query");
    return await nested(reference, args, options);
  });
}

/** {@link Replicas} */
async function disclosedRevisions(
  read: (
    reference: Reference<"query">,
    args: Record<string, unknown>,
    options: Nested,
  ) => Promise<unknown>,
  capture: Capture,
  reference: Reference<"query">,
  args: Record<string, unknown>,
  options: Nested,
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
          mergeFields: [],
          handed: rest,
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
  tableNames: string[],
  path: string,
  result: unknown,
): unknown {
  if (path.endsWith("/rev/get") || path.endsWith("/rev/scoped"))
    return projectRevision(tableNames, result);
  if (path.endsWith("/rev/newest")) {
    if (!Array.isArray(result))
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "Embedded newest revisions returned a malformed result.",
      );
    return result.map((revision) => projectRevision(tableNames, revision));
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
      page: result.page.map((revision) => projectRevision(tableNames, revision)),
    };
  }
  return result;
}

export function projectRevision(tableNames: string[], revision: unknown): unknown {
  if (revision === null) return null;
  const fields = record(revision);
  if (fields === undefined) {
    throw hostedError("EMBEDDED_INVARIANT", "Embedded revision returned a malformed result.");
  }
  const table = String(fields.table);
  if (!tableNames.includes(table)) {
    throw hostedError(
      "EMBEDDED_UNSUPPORTED",
      `Replicated functions cannot access revisions for non-replicated table ${table}.`,
    );
  }
  const value = fields.deleted === true ? undefined : record(fields.value);
  return value === undefined ? fields : { ...fields, value };
}
