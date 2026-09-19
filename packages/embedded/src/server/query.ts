import type { ComponentApi } from "../component/_generated/component";
import type {
  ArgsArrayForOptionalValidator,
  ArgsArrayToObject,
  DefaultArgsForOptionalValidator,
  ReturnValueForOptionalValidator,
  FunctionReference,
  FunctionVisibility,
  GenericDataModel,
  GenericDocument,
  GenericQueryCtx,
  QueryBuilder,
  RegisteredQuery,
  SchemaDefinition,
} from "convex/server";
import { getFunctionName, makeFunctionReference } from "convex/server";
import {
  asObjectValidator,
  ConvexError,
  v,
  type GenericValidator,
  type PropertyValidators,
  type Validator,
  type VObject,
  type GenericId,
} from "convex/values";

import { pullChangeValidator, pullMergeValidator, resultRowValidator } from "../component/model";
import { canonicalJson, hashDocument } from "../lib/hash";
import {
  EMBEDDED_PROTOCOL_MISMATCH,
  CURRENT_WIRE_CONTRACT_ID,
  isWireContractId,
} from "../contract/wire";
import { pointerPart } from "../schema/id";
import {
  embeddedSourceTables,
  projectWireDoc,
  assertReplicatedTable,
  type EmbeddedSchemaPlacements,
} from "../schema/define";
import { withEmptyMergeValues } from "../schema/field";
import { capability } from "../schema/document";
import type { WireContractId } from "../contract/wire";
import {
  ProjectedQuery,
  ProjectedTable,
  tableOf,
  type HostedReader,
  type Projection,
} from "./hosted";
import { embeddedFieldMeta, type EmbeddedMergeKind } from "../schema/meta";
import {
  disclosedFields,
  guardDisclosure,
  hidesMergeFields,
  normalizeDisclosure,
  type DisclosureMap,
} from "../schema/disclosure";

const TRANSPORT_FIELD = "embeddedTransport";
const MAX_CAPTURED_ROWS = 1_024;
const NESTED_TRANSACTION_LIMITS = {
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
export type QueryRow = {
  table: string;
  rowId: string;
  fields: unknown;
  mergeFields: string[];
  /**
   * The merge fields the query disclosed, when narrower than `mergeFields`. A field outside it is
   * replicated as a manifest only: its epoch and kind travel, its history and its live cursor do
   * not, so a keystroke in it never re-executes this query.
   */
  disclosedFields?: string[];
};

type QueryTransport =
  | {
      kind: "direct";
      stack: string[];
      topLevel: false;
    }
  | {
      kind: "capture";
      installation: string;
      stack: string[];
      topLevel: boolean;
    }
  | {
      kind: "live";
      component: string;
      runtime: { schemaHash: string; moduleGraphHash: string; contractId: string };
      stack: string[];
      topLevel: boolean;
    };

type QueryTransportResult =
  | {
      embeddedResult: "eligible";
      installation: string;
      result: unknown;
      rows: QueryRow[];
    }
  | {
      embeddedResult: "ineligible";
      reason: "foreign" | "hosted" | "internal" | "cycle";
    };

export type QueryMergeDisclosure = DisclosureMap;

export type EmbeddedQueryBuilder<
  DataModel extends GenericDataModel,
  Visibility extends "public" | "internal",
> = <
  ArgsValidator extends PropertyValidators | void | Validator<any, any, any>,
  ReturnsValidator extends PropertyValidators | GenericValidator | void,
  ReturnValue extends ReturnValueForOptionalValidator<ReturnsValidator> = any,
  OneOrZeroArgs extends ArgsArrayForOptionalValidator<ArgsValidator> =
    DefaultArgsForOptionalValidator<ArgsValidator>,
>(func: {
  args?: ArgsValidator;
  returns?: ReturnsValidator;
  merge?: QueryMergeDisclosure;
  handler: (ctx: GenericQueryCtx<DataModel>, ...args: OneOrZeroArgs) => ReturnValue;
}) => RegisteredQuery<Visibility, ArgsArrayToObject<OneOrZeroArgs>, ReturnValue>;

type QueryDefinition = {
  args?: PropertyValidators | GenericValidator;
  returns?: PropertyValidators | GenericValidator;
  merge?: QueryMergeDisclosure;
  handler: (ctx: GenericQueryCtx<GenericDataModel>, args: Record<string, unknown>) => unknown;
};

const runtimeValidator = v.object({
  schemaHash: v.string(),
  moduleGraphHash: v.string(),
  contractId: v.string(),
});

const transportValidator = v.union(
  v.object({
    kind: v.literal("direct"),
    stack: v.array(v.string()),
    topLevel: v.literal(false),
  }),
  v.object({
    kind: v.literal("capture"),
    installation: v.string(),
    stack: v.array(v.string()),
    topLevel: v.boolean(),
  }),
  v.object({
    kind: v.literal("live"),
    component: v.string(),
    runtime: runtimeValidator,
    stack: v.array(v.string()),
    topLevel: v.boolean(),
  }),
);

const trackedRowValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.any(),
  mergeFields: v.array(v.string()),
  disclosedFields: v.optional(v.array(v.string())),
});

const transportResultValidator = v.union(
  v.object({
    embeddedResult: v.literal("eligible"),
    installation: v.string(),
    result: v.any(),
    rows: v.array(trackedRowValidator),
  }),
  v.object({
    embeddedResult: v.literal("ineligible"),
    reason: v.union(
      v.literal("foreign"),
      v.literal("hosted"),
      v.literal("internal"),
      v.literal("cycle"),
    ),
  }),
);

const liveResultValidator = v.object({
  members: v.array(v.object({ table: v.string(), rowId: v.string() })),
  changes: v.array(pullChangeValidator),
  merge: v.array(pullMergeValidator),
  result: v.any(),
  resultRows: v.array(resultRowValidator),
});

export function buildQueryBuilder<
  DataModel extends GenericDataModel,
  Visibility extends FunctionVisibility,
>(
  base: QueryBuilder<GenericDataModel, Visibility>,
  component: EmbeddedComponent,
  tableNames: string[],
  mergeFields: ReadonlyMap<string, ReadonlyMap<string, unknown>>,
  requiredMergeFields: ReadonlyMap<string, ReadonlyMap<string, EmbeddedMergeKind>>,
  placements: EmbeddedSchemaPlacements,
  manifest?: FunctionManifest,
): EmbeddedQueryBuilder<DataModel, Visibility> {
  // The public builder types each definition by its validators; the wrapper only reads them.
  const build = (definition: QueryDefinition) => {
    const disclosure = normalizeDisclosure(definition.merge, mergeFields);
    const args = asObjectValidator(definition.args ?? {}) as VObject<
      Record<string, unknown>,
      Record<string, GenericValidator>
    >;
    if (Object.hasOwn(args.fields, TRANSPORT_FIELD)) {
      throw new Error(`Embedded query argument ${TRANSPORT_FIELD} is reserved.`);
    }
    const registered = base({
      args: args.extend({ [TRANSPORT_FIELD]: v.optional(transportValidator) }),
      ...(definition.returns === undefined
        ? {}
        : {
            returns: v.union(
              validator(definition.returns),
              transportResultValidator,
              liveResultValidator,
            ),
          }),
      handler: async (
        ctx: GenericQueryCtx<GenericDataModel>,
        received: Record<string, unknown>,
      ) => {
        const transport = received[TRANSPORT_FIELD] as QueryTransport | undefined;
        if (transport === undefined) {
          const capture = new QueryCapture(
            ctx.db,
            tableNames,
            mergeFields,
            requiredMergeFields,
            placements,
            disclosure,
            materializer(ctx, component),
          );
          const appCtx = {
            ...ctx,
            db: capture.reader(),
            runQuery: async (
              reference: FunctionReference<"query", "public" | "internal">,
              args: unknown,
            ) => {
              if (isEmbeddedComponentReference(reference)) {
                return projectComponentQueryResult(
                  placements,
                  tableNames,
                  reference,
                  await runQuery(ctx, reference, args as Record<string, unknown>),
                );
              }
              assertReplicatedReference(manifest, reference, "query");
              const nested = await runQuery(
                ctx,
                reference,
                withTransport(args, { kind: "direct", stack: [], topLevel: false }),
              );
              if (!isTransportResult(nested) || nested.embeddedResult === "ineligible") {
                throw new Error(
                  "EMBEDDED_QUERY_INELIGIBLE: replicated queries may only call replicated queries.",
                );
              }
              return nested.result;
            },
          } as GenericQueryCtx<GenericDataModel>;
          return await definition.handler(appCtx, received);
        }

        const metadata = await ctx.meta.getFunctionMetadata();
        if (transport.topLevel && metadata.visibility !== "public") {
          return ineligible("internal");
        }
        if (transport.stack.includes(metadata.name)) return ineligible("cycle");

        const componentId = transport.kind === "direct" ? "" : componentIdentity(component);
        if (transport.kind === "capture") {
          if (componentId !== transport.installation) return ineligible("foreign");
        } else if (
          transport.kind === "live" &&
          !transport.topLevel &&
          componentId !== transport.component
        ) {
          return ineligible("foreign");
        }

        const authoredArgs = { ...received };
        delete authoredArgs[TRANSPORT_FIELD];
        const capture = new QueryCapture(
          ctx.db,
          tableNames,
          mergeFields,
          requiredMergeFields,
          placements,
          disclosure,
          materializer(ctx, component),
        );
        const stack = [...transport.stack, metadata.name];
        const appCtx = {
          ...ctx,
          db: capture.reader(),
          runQuery: async (
            reference: FunctionReference<"query", "public" | "internal">,
            args: unknown,
          ) => {
            if (isEmbeddedComponentReference(reference)) {
              return projectComponentQueryResult(
                placements,
                tableNames,
                reference,
                await runQuery(ctx, reference, args as Record<string, unknown>),
              );
            }
            assertReplicatedReference(manifest, reference, "query");
            const nestedTransport: QueryTransport =
              transport.kind === "direct"
                ? { kind: "direct", stack, topLevel: false }
                : transport.kind === "capture"
                  ? {
                      kind: "capture",
                      installation: transport.installation,
                      stack,
                      topLevel: false,
                    }
                  : {
                      kind: "live",
                      component: componentId,
                      runtime: transport.runtime,
                      stack,
                      topLevel: false,
                    };
            const nested = await runQuery(ctx, reference, withTransport(args, nestedTransport));
            if (!isTransportResult(nested) || nested.embeddedResult === "ineligible") {
              throw new Error("EMBEDDED_QUERY_INELIGIBLE: nested query is not local-capable.");
            }
            const expectedInstallation =
              transport.kind === "capture"
                ? transport.installation
                : transport.kind === "live"
                  ? componentId
                  : "";
            if (nested.installation !== expectedInstallation) {
              throw new Error("EMBEDDED_QUERY_INELIGIBLE: nested query has foreign provenance.");
            }
            capture.add(nested.rows);
            return nested.result;
          },
        } as GenericQueryCtx<GenericDataModel>;
        const result = await definition.handler(appCtx, authoredArgs);
        const rows = discloseCapabilities(capture.read(), result);
        if (transport.kind === "live" && transport.topLevel) {
          return await completeQueryRows(ctx, component, transport.runtime, rows, result);
        }
        return {
          embeddedResult: "eligible" as const,
          installation:
            transport.kind === "capture"
              ? transport.installation
              : transport.kind === "live"
                ? componentId
                : "",
          result,
          rows,
        };
      },
    });
    return Object.assign(registered, {
      __embeddedHandler: definition.handler,
      __embeddedPlacement: "replicated" as const,
      __embeddedMergeDisclosure: disclosure,
    });
  };
  return build as unknown as EmbeddedQueryBuilder<DataModel, Visibility>;
}

export async function invokeQueryCapture(
  ctx: GenericQueryCtx<GenericDataModel>,
  component: EmbeddedComponent,
  functionName: string,
  args: unknown,
): Promise<{ result: unknown; rows: QueryRow[] }> {
  const installation = componentIdentity(component);
  const result = await runQuery(
    ctx,
    makeFunctionReference<"query">(functionName),
    withTransport(args, { kind: "capture", installation, stack: [], topLevel: true }),
  );
  if (!isTransportResult(result)) {
    throw new Error("EMBEDDED_QUERY_INELIGIBLE: target is not an Embedded query.");
  }
  if (result.embeddedResult === "ineligible") {
    throw new Error(`EMBEDDED_QUERY_INELIGIBLE: ${result.reason}.`);
  }
  if (result.installation !== installation) {
    throw new Error("EMBEDDED_QUERY_INELIGIBLE: target belongs to another installation.");
  }
  return { result: result.result, rows: result.rows };
}

function withTransport(args: unknown, transport: QueryTransport): Record<string, unknown> {
  if (typeof args !== "object" || args === null || Array.isArray(args)) {
    throw new Error("Embedded query arguments must be an object.");
  }
  if (Object.hasOwn(args, TRANSPORT_FIELD)) {
    throw new Error(`Embedded query argument ${TRANSPORT_FIELD} is reserved.`);
  }
  return { ...(args as Record<string, unknown>), [TRANSPORT_FIELD]: transport };
}

function validator(value: PropertyValidators | GenericValidator): GenericValidator {
  return (value as { isConvexValidator?: unknown }).isConvexValidator === true
    ? (value as GenericValidator)
    : v.object(value as PropertyValidators);
}

const TO_REFERENCE_PATH = Symbol.for("toReferencePath");

function componentIdentity(component: EmbeddedComponent): string {
  const reference = component.protocol.pull as unknown as Record<PropertyKey, unknown>;
  const path = reference[TO_REFERENCE_PATH];
  if (typeof path !== "string") {
    throw new Error("Embedded component pull reference has no component path.");
  }
  return path;
}

async function runQuery(
  ctx: GenericQueryCtx<GenericDataModel>,
  reference: FunctionReference<"query", "public" | "internal">,
  args: Record<string, unknown>,
): Promise<unknown> {
  const call = ctx.runQuery as unknown as (
    query: FunctionReference<"query", "public" | "internal">,
    args: Record<string, unknown>,
    options: { transactionLimits: Record<string, number> },
  ) => Promise<unknown>;
  return await call(reference, args, { transactionLimits: NESTED_TRANSACTION_LIMITS });
}

function ineligible(
  reason: Extract<QueryTransportResult, { embeddedResult: "ineligible" }>["reason"],
): QueryTransportResult {
  return { embeddedResult: "ineligible", reason };
}

function isTransportResult(value: unknown): value is QueryTransportResult {
  if (typeof value !== "object" || value === null) return false;
  const kind = (value as { embeddedResult?: unknown }).embeddedResult;
  return kind === "eligible" || kind === "ineligible";
}

export function assertReplicatedReference(
  manifest: FunctionManifest | undefined,
  reference: FunctionReference<"query" | "mutation", "public" | "internal">,
  kind: "query" | "mutation",
): void {
  const name = getFunctionName(reference);
  const declared = manifestPlacement(manifest, name);
  if (!declared) {
    throw new Error(
      `Embedded replicated functions cannot call app function ${name} without trusted placement metadata.`,
    );
  }
  if (declared.kind !== kind || declared.placement !== "replicated") {
    throw new Error(
      `Embedded replicated functions cannot call ${declared.placement} ${declared.kind} ${name}.`,
    );
  }
}

export function assertReplicatedTarget(
  manifest: FunctionManifest | undefined,
  functionName: string,
  kind: "query" | "mutation",
): void {
  const declared = manifestPlacement(manifest, functionName);
  if (declared !== undefined && (declared.kind !== kind || declared.placement !== "replicated")) {
    throw new Error(
      `Embedded ${kind} replication cannot invoke ${declared.placement} ${declared.kind} ${functionName}.`,
    );
  }
}

function manifestPlacement(
  manifest: FunctionManifest | undefined,
  name: string,
): FunctionManifest[string][string] | undefined {
  const separator = name.indexOf(":");
  const moduleId = separator < 0 ? name : name.slice(0, separator);
  const exportName = separator < 0 ? "default" : name.slice(separator + 1);
  return manifest?.[moduleId]?.[exportName];
}

export function isEmbeddedComponentReference(reference: unknown): boolean {
  if (typeof reference !== "object" || reference === null) return false;
  const path = (reference as Record<PropertyKey, unknown>)[TO_REFERENCE_PATH];
  return typeof path === "string" && path.startsWith("_reference/childComponent/embedded/");
}

export function projectComponentQueryResult(
  placements: EmbeddedSchemaPlacements,
  tableNames: string[],
  reference: unknown,
  result: unknown,
): unknown {
  const path = referencePath(reference);
  if (path?.endsWith("/rev/get")) return projectRevision(placements, tableNames, result);
  if (path?.endsWith("/rev/list")) {
    if (
      typeof result !== "object" ||
      result === null ||
      !("page" in result) ||
      !Array.isArray(result.page)
    ) {
      throw new Error("Embedded revision list returned a malformed result.");
    }
    return {
      ...(result as Record<string, unknown>),
      page: (result as { page: unknown[] }).page.map((revision) =>
        projectRevision(placements, tableNames, revision),
      ),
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
  if (typeof revision !== "object" || Array.isArray(revision)) {
    throw new Error("Embedded revision returned a malformed result.");
  }
  const record = revision as Record<string, unknown>;
  const table = String(record.table);
  if (!tableNames.includes(table)) {
    throw new Error(
      `Replicated functions cannot access revisions for non-replicated table ${table}.`,
    );
  }
  return record.deleted === true || typeof record.value !== "object" || record.value === null
    ? record
    : {
        ...record,
        value: projectWireDoc(placements, table, record.value as Record<string, unknown>),
      };
}

function referencePath(reference: unknown): string | undefined {
  if (typeof reference !== "object" || reference === null) return undefined;
  const path = (reference as Record<PropertyKey, unknown>)[TO_REFERENCE_PATH];
  return typeof path === "string" ? path : undefined;
}

class QueryCapture implements Projection {
  private readonly rows = new Map<string, QueryRow>();

  constructor(
    private readonly db: HostedReader,
    readonly tableNames: string[],
    private readonly mergeFields: ReadonlyMap<string, ReadonlyMap<string, unknown>>,
    private readonly requiredMergeFields: ReadonlyMap<
      string,
      ReadonlyMap<string, EmbeddedMergeKind>
    >,
    readonly placements: EmbeddedSchemaPlacements,
    private readonly disclosure: QueryMergeDisclosure | undefined,
    private readonly hydrate: (
      rows: Array<{ table: string; rowId: string; fields: string[] }>,
    ) => Promise<Array<{ table: string; rowId: string; values: GenericDocument }>>,
  ) {}

  reader(): HostedReader {
    return new ProjectedReader(this, this.db, [
      ...this.tableNames,
      ...this.placements.remoteTables,
    ]);
  }

  query(table: string): ProjectedQuery {
    assertReplicatedTable(this.tableNames, table);
    return new ProjectedQuery(this, table, this.db.query(table));
  }

  async project(table: string, row: GenericDocument | null): Promise<GenericDocument | null> {
    if (row === null) return null;
    return (await this.projectRows(table, [row]))[0] ?? null;
  }

  add(rows: QueryRow[]): void {
    for (const row of rows) this.rows.set(memberKey(row.table, row.rowId), row);
    this.assertBound();
  }

  read(): QueryRow[] {
    return [...this.rows.values()];
  }

  async projectRows(table: string, values: GenericDocument[]): Promise<GenericDocument[]> {
    const rows = values.map((value) => projectWireDoc(this.placements, table, value));
    const declared = [...(this.mergeFields.get(table)?.keys() ?? [])];
    const fields = disclosedFields(this.disclosure, table, declared);
    const addresses = rows.flatMap((row) =>
      typeof row._id === "string" ? [{ table, rowId: row._id, fields }] : [],
    );
    const overlays =
      fields.length === 0 || addresses.length === 0 ? [] : await this.hydrate(addresses);
    const byId = new Map(overlays.map((overlay) => [overlay.rowId, overlay.values]));
    return rows.map((row) => {
      const record = row;
      if (typeof record._id !== "string" || typeof record._creationTime !== "number") return row;
      const materialized = {
        ...record,
        ...withEmptyMergeValues(this.selectedRequiredFields(table), byId.get(record._id) ?? {}),
      };
      const visible = guardDisclosure(table, materialized, declared, fields);
      this.rows.set(memberKey(table, record._id), {
        table,
        rowId: record._id,
        fields: visible,
        // Replication scope: a client that subscribes to this table replicates every declared merge
        // field, so a second client holds the body manifest without any query asking for it. The
        // disclosed `fields` above govern what this query returns and materialises, and which
        // fields' history the pull carries.
        mergeFields: declared,
        ...(hidesMergeFields(declared, fields) ? { disclosedFields: fields } : {}),
      });
      this.assertBound();
      return visible;
    });
  }

  private selectedRequiredFields(table: string): ReadonlyMap<string, EmbeddedMergeKind> {
    const required = this.requiredMergeFields.get(table);
    if (required === undefined || this.disclosure === undefined) return required ?? new Map();
    const selected = new Set(this.disclosure[table] ?? []);
    return new Map([...required].filter(([field]) => selected.has(field)));
  }

  private assertBound(): void {
    if (this.rows.size > MAX_CAPTURED_ROWS) {
      throw new Error(`Embedded query read more than ${MAX_CAPTURED_ROWS} documents.`);
    }
  }
}

/** The `ctx.db` a replicated query sees: every read projected and recorded for replication. */
class ProjectedReader implements HostedReader {
  constructor(
    private readonly capture: QueryCapture,
    private readonly real: HostedReader,
    private readonly tables: readonly string[],
  ) {}

  get system(): HostedReader["system"] {
    return this.real.system;
  }

  normalizeId<T extends string>(table: T, id: string): GenericId<T> | null {
    return this.real.normalizeId(table, id);
  }

  async get(tableOrId: string, maybeId?: GenericId<string>): Promise<GenericDocument | null> {
    if (maybeId !== undefined) {
      assertReplicatedTable(this.capture.tableNames, tableOrId);
      return this.capture.project(tableOrId, await this.real.get(tableOrId, maybeId));
    }
    const id = tableOrId as GenericId<string>;
    const table = tableOf(this.real, this.tables, id);
    const row = await this.real.get(id);
    if (table === undefined) {
      if (row !== null) {
        throw new Error("Replicated functions cannot read an unresolved document ID.");
      }
      return null;
    }
    assertReplicatedTable(this.capture.tableNames, table);
    return this.capture.project(table, row);
  }

  query(table: string): ProjectedQuery {
    return this.capture.query(table);
  }

  table(table: string): ProjectedTable {
    assertReplicatedTable(this.capture.tableNames, table);
    return new ProjectedTable(this.capture, this.real, table);
  }
}

function materializer(ctx: GenericQueryCtx<GenericDataModel>, component: EmbeddedComponent) {
  return async (rows: Array<{ table: string; rowId: string; fields: string[] }>) =>
    await ctx.runQuery(component.protocol.materialize, { rows });
}

/**
 * A query that returns a capability for a field is the subscription that replicates it: the
 * field it hands out is disclosed on its row even when the handler did not materialize it, so an
 * open handle receives the field's history without reading it on every execution.
 */
function discloseCapabilities(rows: QueryRow[], result: unknown): QueryRow[] {
  const granted = new Map<string, Set<string>>();
  const visit = (value: unknown, depth: number) => {
    if (depth > MAX_CAPABILITY_DEPTH || typeof value !== "object" || value === null) return;
    if (value instanceof ArrayBuffer) return;
    const handed = capability(value);
    if (handed !== undefined) {
      const key = memberKey(handed.table, handed.rowId);
      granted.set(key, (granted.get(key) ?? new Set()).add(handed.field));
      return;
    }
    for (const child of Array.isArray(value) ? value : Object.values(value)) {
      visit(child, depth + 1);
    }
  };
  visit(result, 0);
  if (granted.size === 0) return rows;
  return rows.map((row) => {
    const fields = granted.get(memberKey(row.table, row.rowId));
    if (fields === undefined || row.disclosedFields === undefined) return row;
    const disclosed = [
      ...row.disclosedFields,
      ...row.mergeFields.filter(
        (field) => fields.has(field) && !row.disclosedFields!.includes(field),
      ),
    ];
    if (disclosed.length === row.mergeFields.length) {
      const { disclosedFields: _all, ...whole } = row;
      return whole;
    }
    return { ...row, disclosedFields: disclosed };
  });
}

const MAX_CAPABILITY_DEPTH = 16;

export async function completeQueryRows(
  ctx: GenericQueryCtx<GenericDataModel>,
  component: EmbeddedComponent,
  runtime: { schemaHash: string; moduleGraphHash: string; contractId: string },
  rows: QueryRow[],
  authored: unknown,
) {
  const current = currentRuntime(runtime);
  const skeleton = matchResult(authored, rows);
  const base = rows.every((row) => row.mergeFields.length === 0)
    ? await plainLiveResult(rows)
    : await ctx.runQuery(component.protocol.pull, { runtime: current, rows });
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
    if (typeof value !== "object" || value === null || value instanceof ArrayBuffer) return value;
    const record = value as Record<string, unknown>;
    if (typeof record._id === "string" && typeof record._creationTime === "number") {
      const candidate = byId.get(record._id);
      if (candidate !== undefined && canonicalJson(record) === candidate.canonical) {
        resultRows.push({ path, table: candidate.table, rowId: record._id });
        if (resultRows.length > MAX_CAPTURED_ROWS) {
          throw new Error(`Embedded query returned more than ${MAX_CAPTURED_ROWS} documents.`);
        }
        return null;
      }
    }
    return Object.fromEntries(
      Object.entries(record).map(([key, child]) => [
        key,
        encode(child, `${path}/${pointerPart(key)}`),
      ]),
    );
  };
  return { result: encode(authored, ""), resultRows };
}

async function plainLiveResult(rows: QueryRow[]) {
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

function currentRuntime<T extends { contractId: string }>(
  runtime: T,
): T & { contractId: WireContractId } {
  if (isWireContractId(runtime.contractId)) return { ...runtime, contractId: runtime.contractId };
  throw new ConvexError({
    code: EMBEDDED_PROTOCOL_MISMATCH,
    expected: [CURRENT_WIRE_CONTRACT_ID],
    received: runtime.contractId,
  });
}

function memberKey(table: string, rowId: string): string {
  return `${table}\u0000${rowId}`;
}

/** The captured row whose replicated field set covers this causal or checkpoint read. */
export function replicatedMergeRow(
  rows: QueryRow[],
  args: { table: string; rowId: string; field: string },
): QueryRow | undefined {
  const row = rows.find((member) => member.table === args.table && member.rowId === args.rowId);
  return row?.mergeFields.includes(args.field) ? row : undefined;
}

export function schemaMergeFields(
  schema: SchemaDefinition<any, boolean>,
  requiredOnly = false,
): Map<string, Map<string, EmbeddedMergeKind>> {
  const result = new Map<string, Map<string, EmbeddedMergeKind>>();
  const tables = embeddedSourceTables(schema) as Record<string, { validator?: unknown }>;
  for (const [table, definition] of Object.entries(tables)) {
    const fields = new Map<string, EmbeddedMergeKind>();
    collectMergeFields(definition.validator, "", fields, requiredOnly);
    if (fields.size > 0) result.set(table, fields);
  }
  return result;
}

function collectMergeFields(
  validator: unknown,
  prefix: string,
  fields: Map<string, EmbeddedMergeKind>,
  requiredOnly: boolean,
): void {
  const meta = embeddedFieldMeta(validator);
  if (meta?.placement === "replicated" && prefix !== "") {
    const optional = (validator as { isOptional?: unknown }).isOptional === "optional";
    if (!requiredOnly || !optional) fields.set(prefix, meta.merge.kind);
    return;
  }
  const object = validator as { kind?: unknown; fields?: Record<string, unknown> };
  if (object?.kind !== "object") return;
  for (const [field, child] of Object.entries(object.fields ?? {})) {
    collectMergeFields(child, prefix === "" ? field : `${prefix}.${field}`, fields, requiredOnly);
  }
}
