import {
  EMBEDDED_ERROR_CODES,
  EmbeddedDefinitionError,
  type EmbeddedErrorCode,
  hostedError,
  RedactedError,
  redacted,
} from "../lib/error";
import { record } from "../lib/record";
import type { ComponentApi } from "../component/_generated/component";
import type {
  FunctionReference,
  FunctionVisibility,
  GenericDataModel,
  GenericMutationCtx,
  GenericQueryCtx,
  QueryBuilder,
  RegisteredQuery,
} from "convex/server";
import { getFunctionName, internalQueryGeneric } from "convex/server";
import {
  asObjectValidator,
  ConvexError,
  v,
  type GenericValidator,
  type Infer,
  type PropertyValidators,
} from "convex/values";

import { hashValue } from "../lib/hash";
import { Domain } from "../lib/domain";
import { Value } from "../client/value";
import { pointerPart } from "../schema/id";
import { fieldValue } from "../schema/field";
import { keysValidator, type Keyring } from "./bounds";
import { Capture, memberKey } from "./capture";
import { Lineages } from "./lineage";
import { boundaryValidator, readValidator } from "../component/pages";
import type { Read } from "./reads";
import { componentPath, referencePath } from "./hosted";
import type { Installation } from "./installation";
import { Transport } from "./transport";
import { Position } from "./position";
import { Meter } from "../component/meter";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { REPLICA_TABLE } from "../component/revision";
import type {
  Fingerprint,
  Lean,
  Projected,
  Stand,
  Unreturned,
} from "../../../../docs/spec/sync/pages.yaml";
import type { Query as PageLimits } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Hosted } from "../../../../docs/spec/sync/reset.md";

type TransactionLimits = { bytesRead: number; databaseQueries: number; documentsRead: number };

type EmbeddedComponent = ComponentApi<string | undefined>;
export const PAGE_LIMITS: Partial<Usage> = {
  documentsRead: LIMITS.pageDocumentsRead,
  bytesRead: LIMITS.pageBytesRead,
  databaseQueries: LIMITS.pageIndexRanges,
};

export type FunctionManifest = Record<
  string,
  Record<
    string,
    {
      kind: "query" | "mutation" | "action";
      placement: "replicated" | "remote";
      visibility: "public" | "internal";
    }
  >
>;
/** Where each function a manifest names runs, by module and name: all a refusal reads of it. */
export type Placements = Readonly<
  Record<
    string,
    Readonly<Record<string, Pick<FunctionManifest[string][string], "kind" | "placement">>>
  >
>;
type QueryTransport = Infer<typeof transportValidator>;
export type Boundary = Infer<typeof boundaryValidator>;
export type Start = Infer<typeof startValidator>;
export type Measured = Infer<typeof measuredValidator>;

type QueryTransportResult = Infer<typeof transportResultValidator>;
export type QueryRow = Infer<typeof trackedRowValidator> & {
  /** {@link Unreturned} */
  withheld?: true;
};

/**
 * A replicated query as its builder's implementation receives it: the typed overload has already
 * checked the handler against the definition's validators, so only its presence matters here.
 */
export type QueryDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  handler: (ctx: Ctx, ...args: never) => unknown;
};

type QueryHandler = (
  ctx: GenericQueryCtx<GenericDataModel>,
  args: Record<string, unknown>,
) => unknown;

const transportValidator = v.object({
  installation: v.string(),
  stack: v.array(v.string()),
  /** A page's run: a handler that throws answers the reads it made before the throw. */
  page: v.optional(v.boolean()),
  /** Where the run's first paginated read starts, when no hosted cursor names it. */
  boundary: v.optional(boundaryValidator),
  /** The boundary a page's end is pinned past: the run's paginated read counts its rows up to it. */
  measure: v.optional(boundaryValidator),
  keys: v.optional(keysValidator),
});

/** {@link Stand} */
const mintedValidator = v.object({
  cursor: v.string(),
  table: v.string(),
  fields: v.array(v.string()),
  rows: v.array(v.string()),
});
export type Minted = Infer<typeof mintedValidator>;

/** The hosted cursor a boundary resolved to, and the bound its page's coverage starts past. */
const startValidator = v.object({ cursor: v.union(v.string(), v.null()), near: v.bytes() });

/** The rows a paginated read returned up to a measured boundary, and whether it read past it. */
const measuredValidator = v.object({ rows: v.number(), reached: v.boolean() });

const trackedRowValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  mergeFields: v.array(v.string()),
  lazy: v.optional(v.array(v.string())),
  /** {@link Unreturned} */
  handed: v.optional(v.any()),
});

const transportResultValidator = v.union(
  v.object({
    embeddedResult: v.literal("eligible"),
    result: v.any(),
    rows: v.array(trackedRowValidator),
    reads: v.array(readValidator),
    start: v.optional(startValidator),
    measured: v.optional(measuredValidator),
    journaled: v.optional(v.literal(true)),
    minted: v.optional(v.array(mintedValidator)),
  }),
  v.object({
    embeddedResult: v.literal("refused"),
    message: v.string(),
    /** A `ConvexError`'s data as its Convex JSON text, which its caller rethrows whole. */
    data: v.optional(v.string()),
    reads: v.array(readValidator),
    /** The run spent its call's one Convex `paginate` (`Capture.journaled`). */
    journaled: v.optional(v.literal(true)),
  }),
  v.object({
    embeddedResult: v.literal("ineligible"),
    reason: v.union(v.literal("foreign"), v.literal("cycle")),
  }),
);

/**
 * A file a row a page's answer carries names, as the deployment holds it where it ran the page:
 * its metadata (the digest lowercase hex, the creation time in whole milliseconds) and the URL its
 * bytes are read from, or `null` once it holds no such file.
 */
const pageFileValidator = v.object({
  storageId: v.string(),
  file: v.union(
    v.null(),
    v.object({
      sha256: v.string(),
      size: v.number(),
      contentType: v.optional(v.string()),
      creationTime: v.number(),
      url: v.string(),
    }),
  ),
});

/** {@link Lean}, {@link Unreturned} */
const pageChangeValidator = v.union(
  v.object({
    table: v.string(),
    rowId: v.string(),
    fields: v.any(),
    files: v.optional(v.array(v.string())),
    caps: v.optional(v.array(v.object({ field: v.string(), cap: v.string(), upTo: v.int64() }))),
  }),
  v.object({ table: v.string(), rowId: v.string(), withheld: v.literal(true) }),
);

/**
 * The rows a page's answer carries, with the files they name (`files`): what changed of the
 * page's members, never the members it leaves alone, each hash of them the device's to name
 * ({@link Lean}).
 */
export const pageRowsValidator = v.object({
  changes: v.array(pageChangeValidator),
  files: v.array(pageFileValidator),
});

/** A page's part of its query's result (`resultPart`). */
export const resultPartValidator = v.object({
  result: v.any(),
  /** {@link Lean} */
  resultRows: v.optional(
    v.array(
      v.object({
        path: v.string(),
        table: v.string(),
        rowId: v.string(),
        keys: v.optional(v.array(v.string())),
      }),
    ),
  ),
  /** {@link Lean} */
  resultKeys: v.optional(v.array(v.string())),
  /** {@link Unreturned} */
  withheld: v.optional(v.literal(true)),
  resultHash: v.string(),
});

/**
 * Registers one replicated query: the application's function, with exactly the arguments and return
 * value it declared, and beside it, for the generated module to export (`Transport`), the internal
 * query a page's run calls, which runs the same handler and answers what it read with its result.
 */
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
  // The overload typed the handler's context by the application's data model; the projected
  // context built here is dynamic, so the handler takes it as the generic one.
  const run = new QueryRun(installation, definition.handler as QueryHandler);
  const registered = base({
    args,
    ...(definition.returns === undefined ? {} : { returns: definition.returns }),
    handler: async (ctx: GenericQueryCtx<GenericDataModel>, authored: Record<string, unknown>) => {
      const ran = await run.hosted(Meter.guard(ctx), authored);
      if (ran.kind === "thrown") throw ran.error;
      return ran.value;
    },
  });
  const visibility =
    "isPublic" in registered && registered.isPublic === true ? "public" : "internal";
  const transport = internalQueryGeneric({
    args: args.extend({ [Transport.FIELD]: transportValidator }),
    returns: transportResultValidator,
    handler: async (
      called: GenericQueryCtx<GenericDataModel>,
      {
        [Transport.FIELD]: transport,
        ...authored
      }: Record<string, unknown> & { [Transport.FIELD]: QueryTransport },
    ): Promise<QueryTransportResult> => {
      const ctx = Transport.ctx(Meter.guard(called), visibility);
      const { name } = await ctx.meta.getFunctionMetadata();
      if (transport.stack.includes(name)) return ineligible("cycle");
      if (componentIdentity(installation.component) !== transport.installation)
        return ineligible("foreign");
      const stack = [...transport.stack, name];
      const ran = await run.carried(ctx, authored, transport, stack);
      if (ran.kind === "thrown") {
        if (transport.page !== true) throw ran.error;
        // A query cannot read its request's id, so its redaction names none.
        const disclosed = redacted(ran.error);
        return {
          embeddedResult: "refused",
          message: disclosed.message,
          ...("data" in disclosed ? await carried(ctx, name, disclosed.data) : {}),
          reads: ran.capture?.reads?.list() ?? [],
          ...(ran.capture?.journaled === true ? { journaled: true as const } : {}),
        };
      }
      const { capture } = ran;
      return {
        embeddedResult: "eligible",
        result: ran.value,
        rows: capture.read(ran.value),
        reads: capture.reads?.list() ?? [],
        ...(capture.start === undefined ? {} : { start: capture.start }),
        ...(capture.measured === undefined ? {} : { measured: capture.measured }),
        ...(capture.journaled ? { journaled: true as const } : {}),
        ...(capture.minted.length === 0 ? {} : { minted: capture.minted }),
      };
    },
  });
  return Object.assign(registered, {
    __embeddedHandler: definition.handler,
    __embeddedPlacement: "replicated" as const,
    [Transport.KEY]: transport,
  });
}

/** How one run of a replicated query ended: its handler's value, or what it threw. */
type Ran =
  | { kind: "returned"; value: unknown; capture: Capture }
  | { kind: "thrown"; error: unknown; capture: Capture | undefined };

/**
 * One replicated query's runs on the deployment: the application's own call, which reads through
 * the same projection and returns its handler's bare result, as does any query it runs; and its
 * transport's, which captures what the run read, and runs each replicated query it calls through
 * that query's transport.
 */
class QueryRun {
  constructor(
    private readonly installation: Installation,
    private readonly handler: QueryHandler,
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
    );
    if (transport?.boundary !== undefined) capture.seek = transport.boundary;
    if (transport?.measure !== undefined) capture.measure = transport.measure;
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
              const name = getFunctionName(reference);
              const nested = transported(
                await runQuery(
                  ctx,
                  Transport.reference<"query">(name),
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
                throw ineligibleQuery(
                  "EMBEDDED_QUERY_INELIGIBLE: nested query is not local-capable.",
                );
              }
              capture.reads?.add(nested.reads);
              if (nested.journaled === true) capture.journaled = true;
              if (nested.embeddedResult === "refused") throw nestedRefusal(nested);
              if (nested.reads.length > 0) capture.page();
              capture.add(nested.rows);
              capture.minted.push(...(nested.minted ?? []));
              return nested.result;
            },
      ),
    };
    try {
      const value = await this.handler(appCtx, await capture.lineages.bind(Value.clone(authored)));
      if (from !== undefined) QueryRun.#held(from, await meter.used(), capture.paged);
      return { kind: "returned", value, capture };
    } catch (thrown) {
      // A run past a Convex limit is refused typed, naming the limit, as a write is.
      return { kind: "thrown", error: (await meter.refuse(thrown)) ?? thrown, capture };
    }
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
          message: Limit.text(metric, limit),
        });
    }
  }
}

type Reference<Kind extends "query" | "mutation"> = FunctionReference<Kind, "public" | "internal">;

/**
 * What a handler's nested `runQuery` takes beside its arguments, forwarded to Convex's own, which
 * applies the budget and runs a stale snapshot, or refuses one in a query, as it does for any call.
 */
type Nested = { transactionLimits?: TransactionLimits | undefined; useStaleSnapshot?: boolean };

/**
 * A `runQuery`/`runMutation` replacement routes on the reference's path and projects the result
 * at runtime, which cannot satisfy Convex's per-reference generic signature; the dynamic call
 * takes that signature here and nowhere else.
 */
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
  call: (reference: Reference<"mutation">, args: Record<string, unknown>) => Promise<unknown>,
): GenericMutationCtx<DataModel>["runMutation"] {
  return call as GenericMutationCtx<DataModel>["runMutation"];
}

export async function invokeQueryCapture(
  ctx: GenericQueryCtx<GenericDataModel>,
  component: EmbeddedComponent,
  functionName: string,
  args: unknown,
  limits?: TransactionLimits,
  page = false,
  boundary?: Boundary,
  measure?: Boundary,
  keys?: Keyring,
): Promise<{
  result: unknown;
  rows: QueryRow[];
  reads: Read[];
  refused?: Refused;
  start?: Start;
  measured?: Measured;
  journaled?: true;
  minted?: Minted[];
}> {
  const installation = componentIdentity(component);
  const result = transported(
    await runQuery(
      ctx,
      Transport.reference<"query">(functionName),
      withTransport(args, {
        installation,
        stack: [],
        ...(page ? { page } : {}),
        ...(boundary === undefined ? {} : { boundary }),
        ...(measure === undefined ? {} : { measure }),
        ...(keys === undefined ? {} : { keys }),
      }),
      { transactionLimits: limits },
    ),
  );
  if (result.embeddedResult === "ineligible") {
    throw ineligibleQuery(`EMBEDDED_QUERY_INELIGIBLE: ${result.reason}.`);
  }
  if (result.embeddedResult === "refused") {
    return {
      result: null,
      rows: [],
      reads: result.reads,
      refused: decodeRefused(result.message, result.data),
      ...(result.journaled === undefined ? {} : { journaled: result.journaled }),
    };
  }
  return {
    result: result.result,
    rows: result.rows,
    reads: result.reads,
    ...(result.start === undefined ? {} : { start: result.start }),
    ...(result.measured === undefined ? {} : { measured: result.measured }),
    ...(result.journaled === undefined ? {} : { journaled: result.journaled }),
    ...(result.minted === undefined ? {} : { minted: result.minted }),
  };
}

/**
 * Why a page's run was refused, as its device reports it: an Embedded error the run threw keeps
 * its code, refusal and text (a run past Convex's limits `EMBEDDED_INADMISSIBLE` `limitExceeded`
 * with Convex's text); any other error reads as Convex's redaction gives it (`redacted`), a
 * `ConvexError` keeping its data.
 */
export interface Refused {
  message: string;
  code?: string;
  refusal?: string;
  /** An application's `ConvexError` data, as its Convex JSON text (`errorData`). */
  data?: string;
}

/** The refusal of a run whose redacted error reads `message`, with the `errorData` it kept. */
function decodeRefused(message: string, data: string | undefined): Refused {
  if (data === undefined) return { message };
  const fields = record(Value.parse(data));
  const code = fields?.code;
  if (typeof code !== "string" || !Object.hasOwn(EMBEDDED_ERROR_CODES, code))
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

function componentIdentity(component: EmbeddedComponent): string {
  const path = referencePath(component.fields.feed);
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

/** A nested query's refusal rethrown as it was thrown: a `ConvexError` whole, else redacted. */
function nestedRefusal(
  refused: Extract<QueryTransportResult, { embeddedResult: "refused" }>,
): Error {
  return refused.data === undefined
    ? new RedactedError(refused.message)
    : new ConvexError(Value.convex(Value.parse(refused.data)));
}

/**
 * A `ConvexError`'s data as Convex hands it from a function to its caller (convex-js
 * `serializeConvexErrorData`, convex-backend `deserialize_udf_custom_error`): its Convex JSON as
 * text, so an answer carrying it nests no deeper than the data itself. Data that is no Convex value
 * within Convex's bounds (64 levels of nesting, 1,024 fields an object, 8,192 items an array)
 * Convex replaces with its own error, which redacts to the same message and carries none.
 */
function errorData(data: unknown): { data?: string } {
  try {
    return { data: JSON.stringify(Value.json(data)) };
  } catch {
    return {};
  }
}

/**
 * `data` as the refused run of `name` carries it ({@link errorData}), or in its place Convex's
 * refusal of a return of `name` it would make too large, `limitExceeded`: a page's rows and what
 * its refusal carries share the answer's one budget ({@link Meter.oversize}).
 */
async function carried(
  ctx: GenericQueryCtx<GenericDataModel>,
  name: string,
  data: unknown,
): Promise<{ data?: string }> {
  const kept = errorData(data);
  if (kept.data === undefined) return kept;
  const bytes = await new Meter(ctx).oversize(DocumentSize.value(kept.data));
  if (bytes === undefined) return kept;
  const message = Limit.result(name, bytes);
  return errorData({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });
}

function ineligible(
  reason: Extract<QueryTransportResult, { embeddedResult: "ineligible" }>["reason"],
): QueryTransportResult {
  return { embeddedResult: "ineligible", reason };
}

/** A transport's answer, which Convex checked against the transport's return validator. */
function transported(value: unknown): QueryTransportResult {
  const answer = record(value);
  if (
    answer?.embeddedResult === "eligible" ||
    answer?.embeddedResult === "ineligible" ||
    answer?.embeddedResult === "refused"
  )
    return answer as QueryTransportResult;
  throw hostedError(
    "EMBEDDED_INVARIANT",
    "An Embedded query transport answered no transport result.",
  );
}

/**
 * Refuses a call from a replicated function to an app function the manifest does not place as a
 * replicated one of `kind` (`unplaced`).
 */
export function assertReplicated(
  manifest: Placements | undefined,
  target: FunctionReference<"query" | "mutation", "public" | "internal"> | string,
  kind: "query" | "mutation",
): void {
  const refusal = unplaced(manifest, target, kind);
  if (refusal !== undefined) throw hostedError(refusal.code, refusal.message);
}

/**
 * Why the manifest does not place `target` as a replicated function of `kind`, or nothing when it
 * does. A name the manifest omits is refused when it arrived as a reference from a handler; as the
 * wire's own target, a device's record or page naming a function this deployment was not deployed
 * with, it is refused with Convex's text for a call of a function a deployment lacks, so the record
 * settles refused and its page is refused, typed.
 */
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

/**
 * A replicated function's `runQuery`: a component read projected to the replicated shape, or an
 * app query the manifest places as replicated, run through `call`.
 */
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
      // A page of a row's revisions binds its cursors to the row as every replica names it,
      // since a device's cursor is carried to the deployment's run of the same page.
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
        await call(reference, bound, options),
      );
    }
    assertReplicated(manifest, reference, "query");
    return await nested(reference, args, options);
  });
}

/**
 * A page's run of a component query: a read of a row's revisions discloses each one it answers
 * as a row of the replica's revisions table, so every replica whose query reads them holds them as
 * it holds the rows it reads.
 */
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
  if (!listed && !path.endsWith("/rev/get")) return await read(reference, args, options);
  const answered = await read(reference, { ...args, disclose: true }, options);
  const held = record(answered);
  const revisions = listed ? (Array.isArray(held?.page) ? held.page : []) : held ? [held] : [];
  const bare = revisions.map((revision: unknown) => {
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
  if (!listed) return held === undefined ? answered : bare[0];
  return { ...held, page: bare };
}

export function projectComponentQueryResult(
  tableNames: string[],
  path: string,
  result: unknown,
): unknown {
  if (path.endsWith("/rev/get")) return projectRevision(tableNames, result);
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

function objects(value: unknown, visit: (held: Record<string, unknown>) => void): void {
  if (Array.isArray(value)) {
    for (const child of value) objects(child, visit);
    return;
  }
  const fields = record(value);
  if (fields === undefined || value instanceof ArrayBuffer) return;
  visit(fields);
  for (const child of Object.values(fields)) objects(child, visit);
}

function whole(held: Record<string, unknown>, row: Record<string, unknown>): boolean {
  return Object.entries(row).every(
    ([key, child]) => Object.hasOwn(held, key) && Value.equal(held[key], child),
  );
}

/** {@link Unreturned} */
export function disclosed(authored: unknown, rows: readonly QueryRow[]): QueryRow[] {
  const named = new Map<string, QueryRow>();
  for (const row of rows) {
    const handed = record(row.handed);
    named.set(typeof handed?.revId === "string" ? handed.revId : row.rowId, row);
  }
  const returned = new Set<QueryRow>();
  objects(authored, (held) => {
    const name = held._id ?? held.revId;
    const row = typeof name === "string" ? named.get(name) : undefined;
    const fields = record(row?.handed ?? row?.fields);
    if (row !== undefined && fields !== undefined && row.lazy === undefined && whole(held, fields))
      returned.add(row);
  });
  return rows.map((row) =>
    returned.has(row)
      ? row
      : { table: row.table, rowId: row.rowId, fields: {}, mergeFields: [], withheld: true },
  );
}

export function resultPart(authored: unknown, rows: QueryRow[], minted: readonly Minted[] = []) {
  const held = rows.filter(({ withheld }) => withheld !== true);
  const matched = matchResult(authored, held);
  const part = {
    ...(minted.length === 0
      ? matched
      : { ...matched, result: stood(matched.result, held, minted) }),
    ...(held.length === rows.length ? {} : { withheld: true as const }),
  };
  return { ...part, resultHash: hashValue(Domain.SKELETON, part) };
}

/** {@link Stand} */
function stood(skeleton: unknown, rows: readonly QueryRow[], minted: readonly Minted[]): unknown {
  const byId = new Map(rows.map((row) => [memberKey(row.table, row.rowId), row]));
  const spelled = new Map<string, string>();
  for (const { cursor, table, fields, rows: handed } of minted) {
    const last = handed.findLast((rowId) => byId.has(memberKey(table, rowId)));
    const row = last === undefined ? undefined : record(byId.get(memberKey(table, last))?.fields);
    spelled.set(
      cursor,
      Position.handed(
        cursor,
        row === undefined
          ? undefined
          : new Position(
              fields.map((field) => fieldValue(row, field)),
              true,
            ),
      ),
    );
  }
  const spell = (value: unknown): unknown => {
    if (typeof value === "string") return spelled.get(value) ?? value;
    if (Array.isArray(value)) return value.map(spell);
    const fields = record(value);
    if (fields === undefined || value instanceof ArrayBuffer) return value;
    return Object.fromEntries(Object.entries(fields).map(([key, child]) => [key, spell(child)]));
  };
  return spell(skeleton);
}

type ResultRow = { path: string; table: string; rowId: string; keys?: string[] };

/** {@link Projected} */
function matchResult(
  authored: unknown,
  rows: QueryRow[],
): { result: unknown; resultRows: ResultRow[] } {
  const byId = new Map<string, QueryRow>();
  for (const row of rows) {
    if (!byId.has(row.rowId)) byId.set(row.rowId, row);
  }
  const resultRows: ResultRow[] = [];
  const encode = (value: unknown, path: string): unknown => {
    if (Array.isArray(value)) return value.map((child, index) => encode(child, `${path}/${index}`));
    const fields = record(value);
    if (fields === undefined || value instanceof ArrayBuffer) return value;
    if (typeof fields._id === "string") {
      const candidate = byId.get(fields._id);
      const held = record(candidate?.fields);
      if (candidate !== undefined && held !== undefined) {
        if (Value.equal(fields, held)) {
          resultRows.push({ path, table: candidate.table, rowId: fields._id });
          return null;
        }
        if (
          Object.entries(fields).every(
            ([key, child]) => Object.hasOwn(held, key) && Value.equal(child, held[key]),
          )
        ) {
          const keys = Object.keys(fields);
          resultRows.push({ path, table: candidate.table, rowId: fields._id, keys });
          return null;
        }
      }
    }
    return Object.fromEntries(
      Object.entries(fields).map(([key, child]) => [
        key,
        encode(child, `${path}/${pointerPart(key)}`),
      ]),
    );
  };
  return { result: encode(authored, ""), resultRows };
}

/** {@link Fingerprint} */
export interface SentRow {
  row: QueryRow;
  print: string;
  files: string[];
}
