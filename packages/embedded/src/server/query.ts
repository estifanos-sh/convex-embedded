import { EmbeddedDefinitionError, hostedError } from "../lib/error";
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
import { getFunctionName, makeFunctionReference } from "convex/server";
import {
  asObjectValidator,
  ConvexError,
  v,
  type GenericValidator,
  type Infer,
  type PropertyValidators,
} from "convex/values";

import { changeValidator, mergeKindValidator, pullMergeValidator } from "../component/model";
import { canonicalJson, hashDocument } from "../lib/hash";
import { currentRuntime } from "../contract/wire";
import { decodeCapability, type MergeFieldCapability } from "../schema/document";
import { pointerPart } from "../schema/id";
import { projectWireDoc, type EmbeddedSchemaPlacements } from "../schema/define";
import { HostedField } from "./edits";
import { Capture, memberKey } from "./capture";
import { boundaryValidator, readValidator } from "../component/pages";
import type { Read } from "./reads";
import { componentPath, referencePath } from "./hosted";
import type { Installation } from "./installation";
import { checkedDisclosure, type DisclosureMap } from "../schema/disclosure";
import { REPLICA_TABLE, Revisions } from "../component/revision";

const TRANSPORT_FIELD = "embeddedTransport";
const MAX_CAPTURED_ROWS = 1_024;
type TransactionLimits = { bytesRead: number; databaseQueries: number; documentsRead: number };

const NESTED_TRANSACTION_LIMITS: TransactionLimits = {
  bytesRead: 8 * 1_024 * 1_024,
  databaseQueries: 2_048,
  documentsRead: 2_048,
};

type EmbeddedComponent = ComponentApi<string | undefined>;
export type FunctionManifest = Record<
  string,
  Record<
    string,
    {
      kind: "query" | "mutation" | "action";
      placement: "replicated" | "remote";
      visibility: "public" | "internal";
      merge?: QueryMergeDisclosure;
    }
  >
>;
type QueryTransport = Infer<typeof transportValidator>;
export type Boundary = Infer<typeof boundaryValidator>;
export type Start = Infer<typeof startValidator>;
export type Measured = Infer<typeof measuredValidator>;

type QueryTransportResult = Infer<typeof transportResultValidator>;
export type QueryRow = Infer<typeof trackedRowValidator>;

export type QueryMergeDisclosure = DisclosureMap;

/**
 * A replicated query as its builder's implementation receives it: the typed overload has already
 * checked the handler against the definition's validators, so only its presence matters here.
 */
export type QueryDefinition<Ctx> = {
  args?: PropertyValidators | GenericValidator | void;
  returns?: PropertyValidators | GenericValidator | void;
  merge?: QueryMergeDisclosure;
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
  /** A page's run that only counts rows: their collaborative fields read as empty. */
  bare: v.optional(v.boolean()),
});

/** The hosted cursor a boundary resolved to, and the bound its page's coverage starts past. */
const startValidator = v.object({ cursor: v.union(v.string(), v.null()), near: v.bytes() });

/** The rows a paginated read returned up to a measured boundary, and whether it read past it. */
const measuredValidator = v.object({ rows: v.number(), reached: v.boolean() });

const trackedRowValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  mergeFields: v.array(v.string()),
  /** The kind of each `mergeFields` entry, in order. */
  mergeKinds: v.array(mergeKindValidator),
  /**
   * The merge fields the query disclosed, when narrower than `mergeFields`. A field outside it is
   * replicated as a manifest only: its epoch and kind travel, its history and its live cursor do
   * not, so a keystroke in it never re-executes this query.
   */
  disclosedFields: v.array(v.string()).optional(),
  /**
   * The merge fields the query handed out as capabilities. A device that holds one is about to
   * open it, so the pull carries the field's whole tail since its checkpoint rather than the
   * short window a listed field gets.
   */
  openedFields: v.array(v.string()).optional(),
});

const transportResultValidator = v.union(
  v.object({
    embeddedResult: v.literal("eligible"),
    installation: v.string(),
    result: v.any(),
    rows: v.array(trackedRowValidator),
    reads: v.array(readValidator),
    start: v.optional(startValidator),
    measured: v.optional(measuredValidator),
    /** A bare run left some row's collaborative fields unread. */
    skipped: v.optional(v.boolean()),
  }),
  v.object({
    embeddedResult: v.literal("refused"),
    installation: v.string(),
    message: v.string(),
    reads: v.array(readValidator),
  }),
  v.object({
    embeddedResult: v.literal("ineligible"),
    reason: v.union(v.literal("foreign"), v.literal("cycle")),
  }),
);

export const pageRowsValidator = v.object({
  members: v.array(v.object({ table: v.string(), rowId: v.string() })),
  changes: v.array(changeValidator),
  merge: v.array(pullMergeValidator),
  result: v.any(),
  resultRows: v.array(v.object({ path: v.string(), table: v.string(), rowId: v.string() })),
});

/** Registers one replicated query: the hosted function that also captures what it read. */
export function replicatedQuery<Visibility extends FunctionVisibility, Ctx>(
  base: QueryBuilder<GenericDataModel, Visibility>,
  installation: Installation,
  definition: QueryDefinition<Ctx>,
): RegisteredQuery<Visibility, never, unknown> {
  const { component, mergeFields } = installation;
  // The overload typed the handler's context by the application's data model; the projected
  // context built here is dynamic, so the handler takes it as the generic one.
  const handler = definition.handler as QueryHandler;
  {
    const disclosure = checkedDisclosure(definition.merge, mergeFields);
    const args = asObjectValidator(definition.args ?? {});
    if (args.kind !== "object") {
      throw new EmbeddedDefinitionError("Embedded query arguments must be an object validator.");
    }
    if (Object.hasOwn(args.fields, TRANSPORT_FIELD)) {
      throw new EmbeddedDefinitionError(`Embedded query argument ${TRANSPORT_FIELD} is reserved.`);
    }
    const registered = base({
      args: args.extend({ [TRANSPORT_FIELD]: transportValidator.optional() }),
      ...(definition.returns === undefined
        ? {}
        : {
            returns: v.union(asObjectValidator(definition.returns), transportResultValidator),
          }),
      handler: async (
        ctx: GenericQueryCtx<GenericDataModel>,
        {
          [TRANSPORT_FIELD]: transport,
          ...authoredArgs
        }: Record<string, unknown> & { [TRANSPORT_FIELD]?: QueryTransport },
      ) => {
        // A call without a transport is the application's own: it reads through the same
        // projection and returns its handler's bare result, as does any query it runs.
        let stack: string[] = [];
        if (transport !== undefined) {
          const metadata = await ctx.meta.getFunctionMetadata();
          if (transport.stack.includes(metadata.name)) return ineligible("cycle");
          if (componentIdentity(component) !== transport.installation) return ineligible("foreign");
          stack = [...transport.stack, metadata.name];
        }
        const capture = new Capture(
          ctx,
          installation,
          disclosure,
          undefined,
          transport !== undefined,
        );
        capture.seek = transport?.boundary;
        capture.measure = transport?.measure;
        capture.bare = transport?.bare === true;
        const appCtx = {
          ...ctx,
          db: Object.assign(capture, {
            field: (table: string, id: string, field: string) =>
              HostedField.reader(ctx, installation, table, id, field),
          }),
          runQuery: replicatedRunQuery(
            installation,
            transport === undefined
              ? (reference, args) => runQuery(ctx, reference, args)
              : (reference, args) => disclosedRevisions(ctx, capture, reference, args),
            transport === undefined
              ? undefined
              : async (reference, args) => {
                  const nested = transportResult(
                    await runQuery(
                      ctx,
                      reference,
                      withTransport(args, {
                        installation: transport.installation,
                        stack,
                        ...(transport.page === undefined ? {} : { page: transport.page }),
                      }),
                    ),
                  );
                  if (nested === undefined || nested.embeddedResult === "ineligible") {
                    throw ineligibleQuery(
                      "EMBEDDED_QUERY_INELIGIBLE: nested query is not local-capable.",
                    );
                  }
                  if (nested.installation !== transport.installation) {
                    throw ineligibleQuery(
                      "EMBEDDED_QUERY_INELIGIBLE: nested query has foreign provenance.",
                    );
                  }
                  capture.reads?.add(nested.reads);
                  if (nested.embeddedResult === "refused") throw nestedRefusal(nested.message);
                  capture.add(nested.rows);
                  return nested.result;
                },
          ),
        };
        let result: unknown;
        try {
          result = await handler(appCtx, authoredArgs);
        } catch (error) {
          if (transport?.page !== true) throw error;
          return {
            embeddedResult: "refused" as const,
            installation: transport.installation,
            message: error instanceof Error ? error.message : String(error),
            reads: capture.reads?.list() ?? [],
          };
        }
        if (transport === undefined) return result;
        const rows = openFields(capture.read(), decodeCapability(result, "docField"));
        return {
          embeddedResult: "eligible" as const,
          installation: transport.installation,
          result,
          rows,
          reads: capture.reads?.list() ?? [],
          ...(capture.start === undefined ? {} : { start: capture.start }),
          ...(capture.measured === undefined ? {} : { measured: capture.measured }),
          ...(capture.skipped ? { skipped: true } : {}),
        };
      },
    });
    return Object.assign(registered, {
      __embeddedHandler: definition.handler,
      __embeddedPlacement: "replicated" as const,
      __embeddedMergeDisclosure: disclosure,
    });
  }
}

type Reference<Kind extends "query" | "mutation"> = FunctionReference<Kind, "public" | "internal">;

/**
 * A `runQuery`/`runMutation` replacement routes on the reference's path and projects the result
 * at runtime, which cannot satisfy Convex's per-reference generic signature; the dynamic call
 * takes that signature here and nowhere else.
 */
export function queryCall<DataModel extends GenericDataModel>(
  call: (reference: Reference<"query">, args: Record<string, unknown>) => Promise<unknown>,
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
  limits: TransactionLimits = NESTED_TRANSACTION_LIMITS,
  page = false,
  boundary?: Boundary,
  measure?: Boundary,
  bare = false,
): Promise<{
  result: unknown;
  rows: QueryRow[];
  reads: Read[];
  refused?: string;
  start?: Start;
  measured?: Measured;
  skipped?: boolean;
}> {
  const installation = componentIdentity(component);
  const result = transportResult(
    await runQuery(
      ctx,
      makeFunctionReference<"query">(functionName),
      withTransport(args, {
        installation,
        stack: [],
        ...(page ? { page } : {}),
        ...(boundary === undefined ? {} : { boundary }),
        ...(measure === undefined ? {} : { measure }),
        ...(bare ? { bare } : {}),
      }),
      limits,
    ),
  );
  if (result === undefined) {
    throw ineligibleQuery("EMBEDDED_QUERY_INELIGIBLE: target is not an Embedded query.");
  }
  if (result.embeddedResult === "ineligible") {
    throw ineligibleQuery(`EMBEDDED_QUERY_INELIGIBLE: ${result.reason}.`);
  }
  if (result.installation !== installation) {
    throw ineligibleQuery("EMBEDDED_QUERY_INELIGIBLE: target belongs to another installation.");
  }
  if (result.embeddedResult === "refused") {
    return { result: null, rows: [], reads: result.reads, refused: result.message };
  }
  return {
    result: result.result,
    rows: result.rows,
    reads: result.reads,
    ...(result.start === undefined ? {} : { start: result.start }),
    ...(result.measured === undefined ? {} : { measured: result.measured }),
    ...(result.skipped === true ? { skipped: true } : {}),
  };
}

function withTransport(args: unknown, transport: QueryTransport): Record<string, unknown> {
  if (typeof args !== "object" || args === null || Array.isArray(args)) {
    throw hostedError("EMBEDDED_INVALID_ARGUMENT", "Embedded query arguments must be an object.");
  }
  if (Object.hasOwn(args, TRANSPORT_FIELD)) {
    throw hostedError(
      "EMBEDDED_INVALID_ARGUMENT",
      `Embedded query argument ${TRANSPORT_FIELD} is reserved.`,
    );
  }
  return { ...args, [TRANSPORT_FIELD]: transport };
}

function componentIdentity(component: EmbeddedComponent): string {
  const path = referencePath(component.protocol.pull);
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
  limits: TransactionLimits = NESTED_TRANSACTION_LIMITS,
): Promise<unknown> {
  return await ctx.runQuery(reference, args, { transactionLimits: limits });
}

function ineligibleQuery(message: string): ConvexError<{ code: string; message: string }> {
  return new ConvexError({ code: "EMBEDDED_INELIGIBLE_FUNCTION", message });
}

/** A nested query's refusal rethrown with its own code when it carried one. */
function nestedRefusal(message: string): ConvexError<{ code: string; message: string }> {
  let data: unknown;
  try {
    data = JSON.parse(message);
  } catch {
    data = undefined;
  }
  const fields = record(data);
  if (fields !== undefined && typeof fields.code === "string") {
    const text = typeof fields.message === "string" ? fields.message : message;
    return new ConvexError({ code: fields.code, message: text });
  }
  return hostedError("EMBEDDED_INVALID_ARGUMENT", message);
}

function ineligible(
  reason: Extract<QueryTransportResult, { embeddedResult: "ineligible" }>["reason"],
): QueryTransportResult {
  return { embeddedResult: "ineligible", reason };
}

/** A nested query's result when it came back through the Embedded transport, else `undefined`. */
function transportResult(value: unknown): QueryTransportResult | undefined {
  if (typeof value !== "object" || value === null || !("embeddedResult" in value)) return undefined;
  return value.embeddedResult === "eligible" ||
    value.embeddedResult === "ineligible" ||
    value.embeddedResult === "refused"
    ? (value as QueryTransportResult)
    : undefined;
}

/**
 * Refuses a call from a replicated function to an app function the manifest does not place as a
 * replicated one of `kind`. A name the manifest omits is refused when it arrived as a reference
 * from a handler, and allowed when it is the wire's own target, which the deployment resolves.
 */
export function assertReplicated(
  manifest: FunctionManifest | undefined,
  target: FunctionReference<"query" | "mutation", "public" | "internal"> | string,
  kind: "query" | "mutation",
): void {
  const name = typeof target === "string" ? target : getFunctionName(target);
  const separator = name.indexOf(":");
  const moduleId = separator < 0 ? name : name.slice(0, separator);
  const exportName = separator < 0 ? "default" : name.slice(separator + 1);
  const declared = manifest?.[moduleId]?.[exportName];
  if (declared === undefined) {
    if (typeof target === "string") return;
    throw hostedError(
      "EMBEDDED_UNSUPPORTED",
      `Embedded replicated functions cannot call app function ${name} without trusted placement metadata.`,
    );
  }
  if (declared.kind !== kind || declared.placement !== "replicated") {
    throw hostedError(
      "EMBEDDED_UNSUPPORTED",
      typeof target === "string"
        ? `Embedded ${kind} replication cannot invoke ${declared.placement} ${declared.kind} ${name}.`
        : `Embedded replicated functions cannot call ${declared.placement} ${declared.kind} ${name}.`,
    );
  }
}

/**
 * A replicated function's `runQuery`: a component read projected to the replicated shape, or an
 * app query the manifest places as replicated, run through `call`.
 */
export function replicatedRunQuery<DataModel extends GenericDataModel>(
  { placements, tableNames, manifest }: Installation,
  call: (reference: Reference<"query">, args: Record<string, unknown>) => Promise<unknown>,
  nested: (reference: Reference<"query">, args: Record<string, unknown>) => Promise<unknown> = call,
): GenericQueryCtx<DataModel>["runQuery"] {
  return queryCall(async (reference, args) => {
    const component = componentPath(reference);
    if (component !== undefined) {
      return projectComponentQueryResult(
        placements,
        tableNames,
        component,
        await call(reference, args),
      );
    }
    assertReplicated(manifest, reference, "query");
    return await nested(reference, args);
  });
}

/**
 * A page's run of a component query: a read of a row's revisions discloses each one it answers
 * as a row of the replica's revisions table, held under the row's revision topic, so every replica
 * whose query reads them holds them as it holds the rows it reads.
 */
async function disclosedRevisions(
  ctx: GenericQueryCtx<GenericDataModel>,
  capture: Capture,
  reference: Reference<"query">,
  args: Record<string, unknown>,
): Promise<unknown> {
  const path = componentPath(reference) ?? "";
  const listed = path.endsWith("/rev/list");
  if (!listed && !path.endsWith("/rev/get")) return await runQuery(ctx, reference, args);
  const where = record(listed ? args.where : args);
  const answered = await runQuery(ctx, reference, { ...args, disclose: true });
  capture.reads?.row(REPLICA_TABLE, Revisions.subject(String(where?.table), String(where?.rowId)));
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
          mergeKinds: [],
        },
      ]);
    }
    return rest;
  });
  if (!listed) return held === undefined ? answered : bare[0];
  return { ...held, page: bare };
}

export function projectComponentQueryResult(
  placements: EmbeddedSchemaPlacements,
  tableNames: string[],
  path: string,
  result: unknown,
): unknown {
  if (path.endsWith("/rev/get")) return projectRevision(placements, tableNames, result);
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
      page: result.page.map((revision) => projectRevision(placements, tableNames, revision)),
    };
  }
  return result;
}

export function projectRevision(
  placements: EmbeddedSchemaPlacements,
  tableNames: string[],
  revision: unknown,
): unknown {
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
  return value === undefined
    ? fields
    : { ...fields, value: projectWireDoc(placements, table, value) };
}

/** A query that answers a document field's capability opens that field on the rows it read. */
function openFields(
  rows: QueryRow[],
  opened: MergeFieldCapability<"docField"> | undefined,
): QueryRow[] {
  if (opened === undefined) return rows;
  return rows.map((row) => {
    if (row.table !== opened.table) return row;
    const openedFields = row.mergeFields.filter((field) => field === opened.field);
    if (openedFields.length === 0) return row;
    const { disclosedFields } = row;
    if (disclosedFields === undefined) return { ...row, openedFields };
    const disclosed = [
      ...disclosedFields,
      ...openedFields.filter((field) => !disclosedFields.includes(field)),
    ];
    if (disclosed.length === row.mergeFields.length) {
      const { disclosedFields: _all, ...whole } = row;
      return { ...whole, openedFields };
    }
    return { ...row, disclosedFields: disclosed, openedFields };
  });
}

export async function completeQueryRows(
  ctx: GenericQueryCtx<GenericDataModel>,
  component: EmbeddedComponent,
  runtime: { schemaHash: string; moduleGraphHash: string; contractId: string },
  rows: QueryRow[],
  authored: unknown,
  sent: QueryRow[] = rows,
) {
  const current = currentRuntime(runtime);
  const skeleton = matchResult(authored, rows);
  const base = sent.every((row) => row.mergeFields.length === 0)
    ? await plainRows(sent)
    : await ctx.runQuery(component.protocol.pull, { runtime: current, rows: sent });
  return { ...base, result: skeleton.result, resultRows: skeleton.resultRows };
}

type ResultRow = { path: string; table: string; rowId: string };

function matchResult(
  authored: unknown,
  rows: QueryRow[],
): { result: unknown; resultRows: ResultRow[] } {
  const byId = new Map<string, { table: string; canonical: string }>();
  for (const row of rows) {
    if (!byId.has(row.rowId)) {
      byId.set(row.rowId, { table: row.table, canonical: canonicalJson(row.fields) });
    }
  }
  const resultRows: ResultRow[] = [];
  const encode = (value: unknown, path: string): unknown => {
    if (Array.isArray(value)) return value.map((child, index) => encode(child, `${path}/${index}`));
    const fields = record(value);
    if (fields === undefined || value instanceof ArrayBuffer) return value;
    if (typeof fields._id === "string" && typeof fields._creationTime === "number") {
      const candidate = byId.get(fields._id);
      if (candidate !== undefined && canonicalJson(fields) === candidate.canonical) {
        resultRows.push({ path, table: candidate.table, rowId: fields._id });
        if (resultRows.length > MAX_CAPTURED_ROWS) {
          throw hostedError(
            "EMBEDDED_INVALID_ARGUMENT",
            `Embedded query returned more than ${MAX_CAPTURED_ROWS} documents.`,
          );
        }
        return null;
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

async function plainRows(rows: QueryRow[]) {
  const members = rows
    .map(({ table, rowId }) => ({ table, rowId }))
    .sort((left, right) =>
      memberKey(left.table, left.rowId).localeCompare(memberKey(right.table, right.rowId)),
    );
  return {
    members,
    changes: await Promise.all(
      rows.map(async (row) => ({
        op: "put" as const,
        table: row.table,
        rowId: row.rowId,
        fields: row.fields,
        plainHash: await hashDocument(row.fields, row.mergeFields),
      })),
    ),
    merge: [],
  };
}

/** The captured row whose replicated field set covers this causal or checkpoint read. */
export function replicatedMergeRow(
  rows: QueryRow[],
  args: { table: string; rowId: string; field: string },
): QueryRow | undefined {
  const row = rows.find((member) => member.table === args.table && member.rowId === args.rowId);
  return row?.mergeFields.includes(args.field) ? row : undefined;
}
