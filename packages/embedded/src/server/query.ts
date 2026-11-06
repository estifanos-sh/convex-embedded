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

import { pullMergeValidator } from "../component/model";
import { Lineage } from "../component/sequenced/lineage";
import { canonicalJson, hashValue, omitFields } from "../lib/hash";
import { Domain } from "../lib/domain";
import { Value } from "../client/value";
import { currentRuntime } from "../contract/wire";
import { fieldValue } from "../schema/field";
import { pointerPart } from "../schema/id";
import { syncWireValidator } from "../schema/sync";
import { Asked } from "./asked";
import { Shared } from "./shared";
import { Capture, memberKey } from "./capture";
import { Lineages } from "./lineage";
import { Heads } from "./heads";
import { boundaryValidator, readValidator } from "../component/pages";
import type { Read } from "./reads";
import { componentPath, referencePath } from "./hosted";
import type { Installation } from "./installation";
import { Transport } from "./transport";
import { Bounds } from "./bounds";
import { Position } from "./position";
import { Disclosure, type Unread } from "../schema/disclosure";
import type { MergeFields } from "./define";
import { Meter } from "../component/meter";
import { Limit, type Usage } from "../lib/limit";
import { LIMITS } from "../lib/limits";
import { DocumentSize } from "../lib/size";
import { REPLICA_TABLE } from "../component/revision";
import type { Again, Outlined, Returned } from "../../../../docs/spec/fields/disclosure.yaml";
import type {
  Caller,
  Fingerprint,
  Lean,
  Predicted,
  Projected,
  Stand,
} from "../../../../docs/spec/sync/pages.yaml";
import type { Query as PageLimits } from "../../../../docs/spec/runtime/limits/transactions.yaml";

type TransactionLimits = { bytesRead: number; databaseQueries: number; documentsRead: number };

type EmbeddedComponent = ComponentApi<string | undefined>;
/**
 * What one run of a page's handler may read itself: the render of the collaborative fields of the
 * rows it read is the deployment's work apart from it, as the device, whose store holds the values,
 * counts none (`Heads.spent`).
 */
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
export type QueryRow = Infer<typeof trackedRowValidator>;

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

/** What a run carries beside its arguments; a span's run is `unsealed` ({@link Caller}). */
const transportValidator = v.object({
  installation: v.string(),
  stack: v.array(v.string()),
  /** A page's run: a handler that throws answers the reads it made before the throw. */
  page: v.optional(v.boolean()),
  /** Where the run's first paginated read starts, when no hosted cursor names it. */
  boundary: v.optional(boundaryValidator),
  /** The boundary a page's end is pinned past: the run's paginated read counts its rows up to it. */
  measure: v.optional(boundaryValidator),
  /**
   * The collaborative fields the run builds before its handler reads them (`memberKey` of table
   * and field), what its page's last run read; every one it declares when absent. Any other field
   * the handler reads, it builds then (`Disclosure`).
   */
  built: v.optional(v.array(v.string())),
  /** {@link Returned} */
  returned: v.optional(v.array(v.string())),
  outlined: v.optional(v.array(v.string())),
  carry: v.optional(v.bytes()),
  unsealed: v.optional(v.literal(true)),
});

const unreadValidator = v.object({
  path: v.string(),
  table: v.string(),
  rowId: v.string(),
  field: v.string(),
  at: v.optional(v.string()),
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
  /**
   * The merge fields the query's handler read, when narrower than `mergeFields`. A field outside
   * it is replicated as a manifest only: its ref travels, its history and its live
   * cursor do not, so a keystroke in it never re-executes this query.
   */
  disclosedFields: v.array(v.string()).optional(),
  /** The row's sync state on the deployment, from which its page answers. */
  sync: syncWireValidator.optional(),
  opened: v.optional(v.array(v.object({ field: v.string(), seq: v.number(), opened: v.bytes() }))),
});

const transportResultValidator = v.union(
  v.object({
    embeddedResult: v.literal("eligible"),
    result: v.any(),
    rows: v.array(trackedRowValidator),
    reads: v.array(readValidator),
    unread: v.optional(v.array(unreadValidator)),
    returned: v.optional(v.array(v.string())),
    outlined: v.optional(v.array(v.string())),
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

/**
 * A row a page's answer carries: its body, as a pull carries one, but for `_id`, which `rowId`
 * names, its files' ids (`files`) and its manifests (`merge`), as {@link Lean} names them.
 */
const pageChangeValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  lineage: v.optional(v.string()),
  files: v.optional(v.array(v.string())),
  merge: v.optional(
    v.array(
      v.object({
        field: v.string(),
        ref: v.optional(v.string()),
        lazy: v.optional(v.literal(true)),
        seq: v.optional(v.number()),
        cap: v.optional(v.string()),
      }),
    ),
  ),
});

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
  resultFields: v.array(
    v.object({
      path: v.string(),
      table: v.string(),
      rowId: v.string(),
      field: v.string(),
      seq: v.number(),
      at: v.string(),
    }),
  ),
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
  const run = new QueryRun(installation, definition.handler as QueryHandler, definition.returns);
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
      const { capture, disclosure } = ran;
      const { returned: unread, read } = disclosure;
      const returned = [
        ...new Set(
          unread.flatMap(({ table, field }) =>
            read.get(table)?.has(field) === true ? [] : [memberKey(table, field)],
          ),
        ),
      ].sort();
      const outlined = [...disclosure.outlines].flatMap(([table, fields]) =>
        [...fields].map((field) => memberKey(table, field)),
      );
      return {
        embeddedResult: "eligible",
        result: ran.value,
        rows: capture.read(),
        reads: capture.reads?.list() ?? [],
        ...(unread.length === 0 ? {} : { unread: [...unread], returned }),
        ...(outlined.length === 0 ? {} : { outlined: outlined.sort() }),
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
  | { kind: "returned"; value: unknown; capture: Capture; disclosure: Disclosure }
  | { kind: "thrown"; error: unknown; capture: Capture | undefined };

/**
 * One replicated query's runs on the deployment: the application's own call, which reads through
 * the same projection and returns its handler's bare result, as does any query it runs; and its
 * transport's, which captures what the run read, and runs each replicated query it calls through
 * that query's transport.
 */
class QueryRun {
  #declared: readonly string[] | undefined;

  constructor(
    private readonly installation: Installation,
    private readonly handler: QueryHandler,
    private readonly returns: QueryDefinition<unknown>["returns"],
  ) {}

  /** {@link Predicted} */
  get declared(): readonly string[] {
    this.#declared ??=
      this.returns === undefined
        ? []
        : [
            ...QueryRun.#declare(
              asObjectValidator(this.returns),
              this.installation.mergeFields,
              new Set(),
            ),
          ];
    return this.#declared;
  }

  static #declare(
    validator: GenericValidator,
    fields: MergeFields,
    into: Set<string>,
  ): Set<string> {
    if (validator.kind === "array") QueryRun.#declare(validator.element, fields, into);
    if (validator.kind === "record") QueryRun.#declare(validator.value, fields, into);
    if (validator.kind === "union")
      for (const member of validator.members) QueryRun.#declare(member, fields, into);
    if (validator.kind !== "object") return into;
    const id = validator.fields._id;
    if (id?.kind === "id")
      for (const field of fields.get(id.tableName)?.keys() ?? [])
        if (Object.hasOwn(validator.fields, field)) into.add(memberKey(id.tableName, field));
    for (const field of Object.values(validator.fields)) QueryRun.#declare(field, fields, into);
    return into;
  }

  /** {@link Caller} */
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
    let capture: Capture | undefined;
    const asked = new Asked(new Lineages(ctx, installation));
    const paged: Capture["paged"] = { documentsRead: 0, bytesRead: 0 };
    const heads = new Heads(
      ctx,
      installation,
      transport?.carry,
      transport === undefined || transport.unsealed === true,
    );
    const meter = new Meter(ctx);
    const bounds = new Bounds(ctx, installation.component);
    const minted: Minted[] = [];
    const from = transport?.page === true ? await meter.used() : undefined;
    const returned = new Set(transport?.returned);
    const predicted = this.declared.filter((key) => !returned.has(key));
    const pass = async (disclosure: Disclosure): Promise<unknown> => {
      const run = new Capture(
        ctx,
        installation,
        disclosure,
        heads,
        undefined,
        transport !== undefined,
      );
      // A pass's native `paginate` stays spent in the transaction the next pass runs in.
      run.journaled = capture?.journaled ?? false;
      capture = run;
      run.asked = asked;
      run.bounds = bounds;
      run.minted = minted;
      run.paged = paged;
      run.seek = transport?.boundary;
      run.measure = transport?.measure;
      const shared = (
        reference: Reference<"query">,
        args: Record<string, unknown>,
        options: Nested,
      ): Promise<unknown> =>
        run.call(called(reference, args, options), () => runQuery(ctx, reference, args, options));
      const appCtx = {
        ...ctx,
        db: run,
        storage: Shared.storage(run, ctx.storage),
        runQuery: replicatedRunQuery(
          installation,
          run.lineages,
          transport === undefined
            ? shared
            : (reference, args, options) =>
                disclosedRevisions(shared, run, reference, args, options),
          transport === undefined
            ? undefined
            : async (reference, args, options) => {
                const name = getFunctionName(reference);
                const nested = transported(
                  await run.call(called(reference, args, options), () =>
                    runQuery(
                      ctx,
                      Transport.reference<"query">(name),
                      withTransport(args, {
                        installation: transport.installation,
                        stack,
                        ...(transport.page === undefined ? {} : { page: transport.page }),
                        ...(transport.built === undefined
                          ? {}
                          : { built: [...transport.built, ...(transport.returned ?? [])] }),
                        ...(transport.carry === undefined ? {} : { carry: transport.carry }),
                        ...(transport.unsealed === undefined
                          ? {}
                          : { unsealed: transport.unsealed }),
                      }),
                      options,
                    ),
                  ),
                );
                if (nested.embeddedResult === "ineligible") {
                  throw ineligibleQuery(
                    "EMBEDDED_QUERY_INELIGIBLE: nested query is not local-capable.",
                  );
                }
                run.reads?.add(nested.reads);
                if (nested.journaled === true) run.journaled = true;
                if (nested.embeddedResult === "refused") throw nestedRefusal(nested);
                if (nested.reads.length > 0) run.page();
                run.add(nested.rows);
                run.minted.push(...(nested.minted ?? []));
                return nested.result;
              },
        ),
      };
      return await this.handler(appCtx, await run.lineages.bind(Value.clone(authored)));
    };
    let value: unknown;
    let disclosure: Disclosure;
    try {
      ({ value, disclosure } = await Disclosure.run(
        pass,
        built([...(transport?.built ?? []), ...predicted]),
        undefined,
        transport?.page === true && transport.stack.length === 0
          ? built(transport.returned ?? [])
          : undefined,
        async (table) => {
          if (capture === undefined)
            throw hostedError("EMBEDDED_INVARIANT", "A replicated query's run made no pass.");
          return await capture.fill(table);
        },
        built(transport?.outlined ?? []),
      ));
      if (from !== undefined) QueryRun.#held(from, await meter.used(), heads.spent, paged);
    } catch (thrown) {
      // A run past a Convex limit is refused typed, naming the limit, as a write is.
      return { kind: "thrown", error: (await meter.refuse(thrown)) ?? thrown, capture };
    } finally {
      await asked.close();
    }
    if (capture === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A replicated query's run made no pass.");
    return { kind: "returned", value, capture, disclosure };
  }

  /**
   * Refuses a page's run whose handler read past `PAGE_LIMITS` itself ({@link PageLimits}), between
   * `from` and `to` beside what `rendered` spent and its paginated read yielded (`paged`), with
   * Convex's text for the first limit it crossed, as the device's meter refuses its run
   * (`crates/kernel/src/handlers/meter.rs`, `Meter::pages`). Its passes share their reads, so
   * that is what one pass read ({@link Again}).
   */
  static #held(
    this: void,
    from: Usage,
    to: Usage,
    rendered: Partial<Usage>,
    paged: Partial<Usage>,
  ): void {
    for (const metric of Limit.METRICS) {
      const limit = PAGE_LIMITS[metric];
      if (limit === undefined) continue;
      const apart = (rendered[metric] ?? 0) + (paged[metric] ?? 0);
      if (to[metric] - from[metric] - apart > limit)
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
  fields?: readonly string[],
  carry?: ArrayBuffer,
  returned?: readonly string[],
  outlined?: readonly string[],
  unsealed?: true,
): Promise<{
  result: unknown;
  rows: QueryRow[];
  reads: Read[];
  unread?: Unread[];
  returned?: string[];
  outlined?: string[];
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
        ...(fields === undefined ? {} : { built: [...fields] }),
        ...(returned === undefined ? {} : { returned: [...returned] }),
        ...(outlined === undefined || outlined.length === 0 ? {} : { outlined: [...outlined] }),
        ...(carry === undefined ? {} : { carry }),
        ...(unsealed === undefined ? {} : { unsealed }),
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
    ...(result.unread === undefined ? {} : { unread: result.unread }),
    ...(result.returned === undefined ? {} : { returned: result.returned }),
    ...(result.outlined === undefined ? {} : { outlined: result.outlined }),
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

/** The fields `keys` names (`memberKey` of table and field), by table. */
function built(keys: readonly string[]): Map<string, Set<string>> {
  const out = new Map<string, Set<string>>();
  for (const key of keys) {
    const at = key.indexOf("\u0000");
    const table = key.slice(0, at);
    const fields = out.get(table) ?? new Set<string>();
    fields.add(key.slice(at + 1));
    out.set(table, fields);
  }
  return out;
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
  const path = referencePath(component.rows.render);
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

function called(
  reference: Reference<"query">,
  args: Record<string, unknown>,
  options: Nested,
): string {
  return canonicalJson({
    call: componentPath(reference) ?? getFunctionName(reference),
    args,
    options,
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

/**
 * A page's answer for the rows it carries: each as a change with its member hash and files, and
 * their merge manifests. Which rows are the page's members, and whether its result goes, is the
 * caller's to name.
 */
export function completeQueryRows(
  runtime: { schemaHash: string; moduleGraphHash: string; contractId: string },
  sent: readonly SentRow[],
) {
  currentRuntime(runtime);
  return { changes: answerRows(sent) };
}

/**
 * A run's result as a page part: the skeleton, each row it splices in and each collaborative
 * value it names, and their digest (`resultHash`), which never covers a row's body: a watch's
 * answer carries the part only when the digest differs from the one the device last took up.
 */
export function resultPart(
  authored: unknown,
  rows: QueryRow[],
  unread: readonly Unread[] = [],
  minted: readonly Minted[] = [],
) {
  const matched = matchResult(authored, rows, unread);
  const part =
    minted.length === 0 ? matched : { ...matched, result: stood(matched.result, rows, minted) };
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
type ResultField = { table: string; rowId: string; field: string; seq: number; at: string };

/**
 * Each collaborative value a run read, and each member of one, by what it holds: a string by its
 * text, any other value by its identity, the object the handler was handed, and, for a result
 * object no identity names, by the digest of its one encoding, taken once a result asks. A result
 * holding an equal value names it instead of carrying its bytes, which the device reads from its
 * own field store at the seq.
 */
function readValues(rows: readonly QueryRow[]): (value: unknown) => ResultField | undefined {
  const strings = new Map<string, ResultField>();
  const objects = new Map<unknown, ResultField>();
  const values: (readonly [unknown, ResultField])[] = [];
  const file = (value: unknown, named: ResultField) => {
    if (typeof value === "string") {
      if (!strings.has(value)) strings.set(value, named);
      return;
    }
    if (!objects.has(value)) objects.set(value, named);
    values.push([value, named]);
  };
  for (const row of rows) {
    const read = row.disclosedFields === undefined ? undefined : new Set(row.disclosedFields);
    for (const held of row.sync?.fields ?? []) {
      if (held.seq === undefined || (read !== undefined && !read.has(held.field))) continue;
      const value: unknown = record(row.fields)?.[held.field];
      if (value === undefined) continue;
      const named = { table: row.table, rowId: row.rowId, field: held.field, seq: held.seq };
      file(value, { ...named, at: "" });
      const members = record(value);
      if (members !== undefined && !Array.isArray(value))
        for (const [key, member] of Object.entries(members))
          if (member !== null && typeof member !== "number" && typeof member !== "boolean")
            file(member, { ...named, at: `/${pointerPart(key)}` });
    }
  }
  let digests: Map<string, ResultField> | undefined;
  return (value) => {
    if (typeof value === "string") return strings.get(value);
    const same = objects.get(value);
    if (same !== undefined || values.length === 0) return same;
    if (digests === undefined) {
      digests = new Map();
      for (const [held, named] of values) {
        const digest = hashValue(Domain.PLAIN, held);
        if (!digests.has(digest)) digests.set(digest, named);
      }
    }
    return digests.get(hashValue(Domain.PLAIN, value));
  };
}

/** {@link Returned}, {@link Outlined}, {@link Projected} */
function matchResult(
  authored: unknown,
  rows: QueryRow[],
  unread: readonly Unread[],
): { result: unknown; resultRows: ResultRow[]; resultFields: (ResultField & { path: string })[] } {
  const byId = new Map<string, QueryRow>();
  for (const row of rows) {
    if (!byId.has(row.rowId)) byId.set(row.rowId, row);
  }
  const resultRows: ResultRow[] = [];
  const resultFields: (ResultField & { path: string })[] = [];
  const find = readValues(rows);
  const named = (value: unknown, path: string): boolean => {
    const field = find(value);
    if (field !== undefined) resultFields.push({ path, ...field });
    return field !== undefined;
  };
  const unreadAt = new Map(unread.map((entry) => [entry.path, entry]));
  const without = (fields: Record<string, unknown>, path: string): Record<string, unknown> => {
    const kept = Object.entries(fields).filter(
      ([key]) => !unreadAt.has(`${path}/${pointerPart(key)}`),
    );
    return kept.length === Object.keys(fields).length ? fields : Object.fromEntries(kept);
  };
  const spliced = (row: QueryRow, held: Record<string, unknown>, path: string): boolean =>
    (row.sync?.fields ?? []).every(
      ({ field, seq }) =>
        seq === undefined ||
        fieldValue(held, field) !== undefined ||
        unreadAt.has(`${path}/${pointerPart(field)}`),
    );
  const encode = (value: unknown, path: string): unknown => {
    const left = unreadAt.get(path);
    if (left !== undefined) {
      const { table, rowId, field, at = "" } = left;
      const seq = byId.get(rowId)?.sync?.fields.find((held) => held.field === field)?.seq;
      if (seq === undefined)
        throw hostedError("EMBEDDED_INVARIANT", `A result holds ${table}.${field} undisclosed.`);
      resultFields.push({ path, table, rowId, field, seq, at });
      return null;
    }
    if (typeof value === "string") return named(value, path) ? null : value;
    if (Array.isArray(value)) {
      if (named(value, path)) return null;
      return value.map((child, index) => encode(child, `${path}/${index}`));
    }
    const fields = record(value);
    if (fields === undefined || value instanceof ArrayBuffer) return value;
    if (typeof fields._id === "string") {
      const candidate = byId.get(fields._id);
      const held = record(candidate?.fields);
      if (candidate !== undefined && held !== undefined) {
        const own = without(fields, path);
        const row = without(held, path);
        if (Value.equal(own, row) && spliced(candidate, held, path)) {
          resultRows.push({ path, table: candidate.table, rowId: fields._id });
          return null;
        }
        if (
          Object.entries(own).every(
            ([key, value]) => Object.hasOwn(row, key) && Value.equal(value, row[key]),
          )
        ) {
          const keys = Object.keys(fields);
          resultRows.push({ path, table: candidate.table, rowId: fields._id, keys });
          return null;
        }
      }
    }
    if (named(value, path)) return null;
    return Object.fromEntries(
      Object.entries(fields).map(([key, child]) => [
        key,
        encode(child, `${path}/${pointerPart(key)}`),
      ]),
    );
  };
  return { result: encode(authored, ""), resultRows, resultFields };
}

/**
 * A page's rows as the replica receives them, read from the rows alone: each row's lineage id and
 * each collaborative field's manifest are the sync state the row keeps. Only the `sent` rows go,
 * plain: the device renders a collaborative value from its own field store, which the feed keeps.
 */
/** A row a page's answer carries, with what its member hash covers. */
export interface SentRow {
  row: QueryRow;
  plainHash: string;
  /** {@link Fingerprint}, as hex. */
  print: string;
  merge: Manifest[];
  files: string[];
}

type Manifest = Infer<typeof pullMergeValidator>;

function answerRows(sent: readonly SentRow[]) {
  return sent.map(({ row, merge, files }) => {
    const lineage = row.sync?.lineage ?? row.rowId;
    const manifests = wireManifests(row, merge);
    return {
      table: row.table,
      rowId: row.rowId,
      fields: omitFields(row.fields, [...row.mergeFields, "_id"]),
      ...(lineage === row.rowId ? {} : { lineage }),
      ...(files.length === 0 ? {} : { files }),
      ...(manifests.length === 0 ? {} : { merge: manifests }),
    };
  });
}

/** {@link Lean} */
export function wireManifests(row: QueryRow, merge: readonly Manifest[]) {
  const lineage = row.sync?.lineage ?? row.rowId;
  return merge.map(({ table, rowId: _row, ref, ...manifest }) =>
    ref === Lineage.ref(table, lineage, manifest.field) ? manifest : { ...manifest, ref },
  );
}

/** Each collaborative field of `row` as a page names it: its merge manifest. */
export function rowManifest(row: QueryRow): Manifest[] {
  const synced = new Map(row.sync?.fields.map((entry) => [entry.field, entry]));
  const disclosed = row.disclosedFields === undefined ? undefined : new Set(row.disclosedFields);
  return row.mergeFields.flatMap((field): Manifest[] => {
    const held = synced.get(field);
    if (held === undefined) return [];
    const address = { table: row.table, rowId: row.rowId, field, ref: held.ref };
    // A field at seq 0 holds its kind's empty value, which discloses nothing the schema does
    // not: every page holding its row discloses it, so a mutation reading the row builds it.
    if (
      held.seq === undefined ||
      (held.seq > 0 && disclosed !== undefined && !disclosed.has(field))
    )
      return [{ ...address, lazy: true as const }];
    return [{ ...address, seq: held.seq, ...(held.cap === undefined ? {} : { cap: held.cap }) }];
  });
}
