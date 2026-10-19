import type { UserIdentity } from "convex/server";
import { type Value as ConvexValue } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";
import { ADMISSION_CODES } from "../lib/refusal";
import { Value as RuntimeValue } from "../runtime/value";
import type { StoreSetupCandidate } from "./setup";
import type * as Call from "./call";
import type {
  Bound,
  ColValue,
  DocPage,
  IdMapping,
  MergeFieldDef,
  ReadSpec,
  RemoteMutationSettlement,
  RemoteTick,
  StoreSchema,
  StoredDoc,
} from "./types";
import type { Shapes } from "./shapes";
import { PENDING_COMMIT_TS, pendingColumn } from "./types";

/*
 * What crosses to an artifact as the call table declares it (`./call`), and what comes back. An
 * index value crosses tagged so a bigint and a double stay distinct; a document crosses as its
 * JSON, since its values carry markers only the runtime's codec revives.
 */

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;

function checkedI64(value: bigint): bigint {
  if (value < I64_MIN || value > I64_MAX)
    throw new EmbeddedInvalidArgumentError(`bigint out of i64 range: ${value}`);
  return value;
}

const REJECTED = ["EMBEDDED_REJECTED", "EMBEDDED_REPLAY_RECLAIMED"] as const;

function scalar(value: ColValue, allowPending = false): Call.Scalar {
  if (pendingColumn(value)) {
    return allowPending ? { kind: "commitTs" } : { kind: "int", value: I64_MAX };
  }
  if (value === undefined) return { kind: "undefined" };
  if (value === null) return { kind: "null" };
  if (typeof value === "string") return { kind: "text", value };
  if (typeof value === "boolean") return { kind: "bool", value };
  if (typeof value === "bigint") return { kind: "int", value: checkedI64(value) };
  if (typeof value === "number") return { kind: "real", value };
  throw new EmbeddedInvalidArgumentError(`unsupported index value: ${typeof value}`);
}

function bounds(
  tableName: string,
  indexName: string | undefined,
  value: Bound[] | undefined,
): Call.Bound[] | undefined {
  if (!value) return undefined;
  if (!indexName) throw new EmbeddedInvariantError(`missing index for bounds on ${tableName}`);
  return value.map((bound): Call.Bound => {
    if (bound.kind === "eq") return { kind: "eq", value: scalar(bound.value) };
    const range: Call.Bound = { kind: "range" };
    if (bound.lower !== undefined) range.lower = scalar(bound.lower);
    if (bound.lowerInclusive) range.lowerInclusive = true;
    if (bound.upper !== undefined) range.upper = scalar(bound.upper);
    if (bound.upperInclusive) range.upperInclusive = true;
    return range;
  });
}

/** The Convex user identity a store or deployment holds, `null` for none. */
export function decodeIdentity(value: ConvexValue | undefined): UserIdentity | null {
  if (value === undefined || value === null) return null;
  const fields = RuntimeValue.convexJson(value);
  if (fields === null || typeof fields !== "object" || Array.isArray(fields))
    throw new EmbeddedInvariantError("a stored identity is not an object");
  const { tokenIdentifier, subject, issuer } = fields;
  if (
    typeof tokenIdentifier !== "string" ||
    typeof subject !== "string" ||
    typeof issuer !== "string"
  )
    throw new EmbeddedInvariantError("a stored identity names no token, subject or issuer");
  return { ...fields, tokenIdentifier, subject, issuer };
}

/**
 * The documents a read of `ids` answered, one for each id in its order: the page holds the rows
 * found in that order, so a row stands at its id and an id it skips holds none.
 */
export async function decodeRows(
  rows: Shapes,
  page: Call.Page,
  ids: readonly string[],
): Promise<(StoredDoc | undefined)[]> {
  const { docs } = await rows.decode(page.shape, page.records);
  let at = 0;
  return ids.map((id) => {
    const doc = docs[at];
    if (doc?._id !== id) return undefined;
    at += 1;
    return doc;
  });
}

/**
 * A page as its rows decode: every document frozen, and the page with them, costed so the read
 * cache holds it without walking it again.
 */
export async function decodePage(shapes: Shapes, page: Call.Page): Promise<DocPage> {
  const rows = await shapes.decode(page.shape, page.records);
  const sidecars = { next: page.next?.map((value) => column(value)) ?? null };
  const held = RuntimeValue.freeze({ ...sidecars, docs: [] }).bytes;
  return Object.freeze({
    ...sidecars,
    docs: rows.docs,
    ...(rows.cost === undefined ? {} : { cost: held + rows.cost }),
  });
}

export function encodeSpec(spec: ReadSpec): Call.ReadSpec {
  const encoded: Call.ReadSpec = { table: spec.table, order: spec.order };
  if (spec.index !== undefined) encoded.index = spec.index;
  const specBounds = bounds(spec.table, spec.index, spec.bounds);
  if (specBounds !== undefined) encoded.bounds = specBounds;
  if (spec.pageSize !== undefined) encoded.pageSize = spec.pageSize;
  if (spec.resumeAfterKey !== undefined)
    encoded.resumeAfterKey = spec.resumeAfterKey.map((value) => scalar(value));
  if (spec.merge !== undefined) encoded.merge = [...spec.merge];
  return encoded;
}

function column(value: Call.Scalar): ColValue {
  switch (value.kind) {
    case "null":
      return null;
    case "undefined":
      return undefined;
    case "commitTs":
      return PENDING_COMMIT_TS;
    default:
      return value.value;
  }
}

export function decodeMapping(mapping: Call.IdMapping): IdMapping {
  const { state, convexId, ...rest } = mapping;
  if (state === "local") return { ...rest, mapping: "local" };
  if (state === "mapped" && convexId !== undefined) return { ...rest, mapping: "mapped", convexId };
  if (state === "deleted")
    return { ...rest, mapping: "deleted", ...(convexId === undefined ? {} : { convexId }) };
  throw new EmbeddedInvariantError(`storage id mapping ${state} carries no convex id`);
}

function encodeField(field: MergeFieldDef): Call.MergeFieldDef {
  const optional = field.optional === true ? { optional: true } : {};
  switch (field.kind) {
    case "text":
      return {
        kind: "text",
        field: field.field,
        ...optional,
        ...(field.marks === true ? { shape: { kind: "text", marks: true } } : {}),
      };
    case "count":
      return { kind: field.kind, field: field.field, ...optional };
    case "doc":
      return {
        kind: "doc",
        field: field.field,
        projection: field.projection,
        ...optional,
        ...(field.shape === undefined ? {} : { shape: RuntimeValue.check(field.shape) }),
      };
    case "set":
      return { kind: "set", field: field.field, member: field.member, ...optional };
  }
}

export function encodeSchema(schema: StoreSchema): Call.Schema {
  const encoded: Call.Schema = {
    hash: schema.hash,
    tables: schema.tables.map((table): Call.TableDef => {
      const encodedTable: Call.TableDef = {
        name: table.name,
        placement: table.placement,
        columns: table.columns,
        // Search indexes travel among the indexes, named apart by `searchIndexes`.
        indexes: [...table.indexes, ...(table.searchIndexes ?? [])],
      };
      if (table.searchIndexes !== undefined && table.searchIndexes.length > 0)
        encodedTable.searchIndexes = table.searchIndexes.map(({ name }) => name);
      if (table.mergeFields !== undefined)
        encodedTable.mergeFields = table.mergeFields.map((field) => encodeField(field));
      if (table.document !== undefined) encodedTable.document = table.document;
      return encodedTable;
    }),
  };
  return encoded;
}

export function decodeCandidate(candidate: Call.MigrationCandidate): StoreSetupCandidate {
  return {
    activeGeneration: candidate.activeGeneration,
    generation: candidate.candidateGeneration,
    ...(candidate.cleanupGeneration === undefined
      ? {}
      : { cleanupGeneration: candidate.cleanupGeneration }),
    required: candidate.required,
    resumed: candidate.resumed,
    deletedGenerations: candidate.deletedGenerations,
  };
}

function settlement(value: Call.Settlement): RemoteMutationSettlement {
  const { mutationId, functionName, retainedRevisions, hostedMs, rows, cause } = value;
  const base = { mutationId, functionName, retainedRevisions, hostedMs, rows };
  const caused = cause === undefined ? base : { ...base, cause };
  if (value.outcome === "applied") return { ...base, outcome: "applied" };
  const refusal = ADMISSION_CODES.find((code) => code === value.refusal);
  if (value.code === "EMBEDDED_INADMISSIBLE" && refusal !== undefined)
    return { ...caused, outcome: "rejected", code: value.code, refusal };
  const code = REJECTED.find((known) => known === value.code);
  if (code === undefined)
    throw new EmbeddedInvariantError(`storage settlement has an unknown code ${value.code}`);
  return { ...caused, outcome: "rejected", code };
}

export function decodeTick(tick: Call.Tick): RemoteTick {
  const { events, ...rest } = tick;
  return {
    ...rest,
    events: events.map((event) =>
      event.kind === "settlement"
        ? { kind: "settlement", settlement: settlement(event.settlement) }
        : event,
    ),
  };
}
