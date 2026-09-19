import { record } from "../lib/record";
import type { ValidatorJSON } from "convex/values";

import { validateJson } from "../runtime/validate";
import { errorMessage, storageError } from "../lib/error";
import type { DocSurface, StoreSchema, StoredDoc, TableDef } from "./types";

type SetupReader = { readonly doc: Pick<DocSurface, "page" | "read"> };

interface MigrationBinding {
  migrationPrepare(schema: StoreSchema): Promise<string> | string;
  migrationCutover(schema: StoreSchema, generation: bigint | number): Promise<void> | void;
  originPageRead(
    generation: bigint | number,
    cursorJson: string | undefined,
    pageSize: number,
  ): Promise<string> | string;
  migrationRecordDispositionWrite(
    generation: bigint | number,
    identityKey: string,
    kind: bigint | number,
    recordKey: Uint8Array,
    migrationId: string,
    reason: string,
    discard: boolean,
  ): Promise<void> | void;
  migrationQueuePolicyWrite?(
    generation: bigint | number,
    policyJson: string,
  ): Promise<boolean> | boolean;
  migrationQueuePolicyStateRead?(generation: bigint | number): Promise<string> | string;
}

const generation = (value: unknown, what: string): number => {
  if (typeof value !== "number" || !Number.isSafeInteger(value))
    throw new Error(`storage candidate ${what} is not a generation`);
  return value;
};
const flag = (value: unknown, what: string): boolean => {
  if (typeof value !== "boolean") throw new Error(`storage candidate ${what} is not a flag`);
  return value;
};

/** The candidate the binding prepared; its source schema is the schema the binding wrote. */
function candidate(value: unknown): StoreSetupCandidate {
  const prepared = record(value);
  if (prepared === undefined) throw new Error("storage candidate is not an object");
  const { cleanupGeneration, deletedGenerations, sourceSchema } = prepared;
  if (!Array.isArray(deletedGenerations) || record(sourceSchema) === undefined)
    throw new Error("storage candidate lacks its generations or source schema");
  return {
    activeGeneration: generation(prepared.activeGeneration, "active generation"),
    generation: generation(prepared.candidateGeneration, "generation"),
    cleanupGeneration:
      cleanupGeneration === null || cleanupGeneration === undefined
        ? undefined
        : generation(cleanupGeneration, "cleanup generation"),
    required: flag(prepared.required, "required"),
    resumed: flag(prepared.resumed, "resumed"),
    setupComplete: flag(prepared.setupComplete, "setup complete"),
    // The schema is the binding's own StoreSchema JSON; it is not re-validated field by field.
    sourceSchema: sourceSchema as StoreSchema,
    deletedGenerations: deletedGenerations.map((entry) => generation(entry, "deleted generation")),
  };
}

export interface StoreSetupCandidate {
  readonly activeGeneration: number;
  readonly generation: number;
  readonly cleanupGeneration?: number;
  readonly required: boolean;
  readonly resumed: boolean;
  readonly setupComplete: boolean;
  readonly sourceSchema: StoreSchema;
  readonly deletedGenerations: readonly number[];
}

export async function prepareStoreSetup(
  binding: MigrationBinding,
  schema: StoreSchema,
): Promise<StoreSetupCandidate> {
  let encoded: string;
  try {
    encoded = await binding.migrationPrepare(schema);
  } catch (error) {
    throw storageError(error);
  }
  return candidate(JSON.parse(encoded));
}

export async function finalizeStoreSetup(
  binding: MigrationBinding,
  schema: StoreSchema,
  generation: number,
): Promise<void> {
  try {
    await binding.migrationCutover(schema, generation);
  } catch (error) {
    throw storageError(error);
  }
}

export async function validateStoreSetup(
  store: SetupReader,
  schema: StoreSchema,
  binding?: MigrationBinding,
  generation?: bigint | number,
): Promise<void> {
  for (const table of schema.tables) {
    let cursor: string | undefined;
    do {
      const page = await store.doc.page.read({
        cursor,
        order: "asc",
        pageSize: 512,
        table: table.name,
      });
      for (const doc of page.docs) {
        validateTargetDoc(table, doc, page.deviceFields?.[doc._id], generation);
      }
      cursor = page.cursor ?? undefined;
    } while (cursor !== undefined);
  }
  if (binding !== undefined && generation !== undefined) {
    await validateOriginatedLocalFields(store, schema, binding, generation);
  }
}

const LOCAL_FIELD_ORIGIN = 3;
const PUSH_ENVELOPE_ORIGIN = 5;
const ORIGIN_QUARANTINED_OR_DISCARDED = 3;

interface OriginRecordJson {
  identityKey: string;
  kind: number;
  recordKey: string;
  flags: number;
  payload: string;
}
interface OriginPageJson {
  records: OriginRecordJson[];
  cursor?: { identityKey: string; kind: number; recordKey: string } | null;
}

const string = (value: unknown, what: string): string => {
  if (typeof value !== "string") throw new Error(`storage origin ${what} is not text`);
  return value;
};
const integer = (value: unknown, what: string): number => {
  if (typeof value !== "number" || !Number.isSafeInteger(value))
    throw new Error(`storage origin ${what} is not an integer`);
  return value;
};

/** One origin page as the binding pages it. */
function originPage(json: string): OriginPageJson {
  const page = record(JSON.parse(json));
  if (page === undefined || !Array.isArray(page.records))
    throw new Error("storage origin page is not a page");
  const cursor = record(page.cursor);
  return {
    records: page.records.map((entry) => {
      const found = record(entry);
      if (found === undefined) throw new Error("storage origin record is not an object");
      return {
        identityKey: string(found.identityKey, "identity key"),
        kind: integer(found.kind, "kind"),
        recordKey: string(found.recordKey, "record key"),
        flags: integer(found.flags, "flags"),
        payload: string(found.payload, "payload"),
      };
    }),
    cursor:
      cursor === undefined
        ? null
        : {
            identityKey: string(cursor.identityKey, "cursor identity key"),
            kind: integer(cursor.kind, "cursor kind"),
            recordKey: string(cursor.recordKey, "cursor record key"),
          },
  };
}

/** A queued local field write as its origin record carries it. */
function localFieldOrigin(payload: string): {
  table: string;
  id: string;
  field: string;
  value: unknown;
} {
  const origin = record(JSON.parse(decodeBase64Text(payload)));
  if (origin === undefined) throw new Error("storage local field origin is not an object");
  return {
    table: string(origin.table, "table"),
    id: string(origin.id, "id"),
    field: string(origin.field, "field"),
    value: origin.value,
  };
}

export async function applyQueuedMutationPolicyStep(
  binding: MigrationBinding,
  schema: StoreSchema,
  generation: bigint | number,
): Promise<{ done: boolean; records: number }> {
  const tables = new Map(schema.tables.map((table) => [table.name, table]));
  if (
    binding.migrationQueuePolicyWrite === undefined ||
    binding.migrationQueuePolicyStateRead === undefined
  ) {
    throw new Error("This storage binding does not support queued-mutation candidate policy.");
  }
  const state = record(JSON.parse(await binding.migrationQueuePolicyStateRead(generation)));
  if (state === undefined) throw new Error("storage queue policy state is not an object");
  if (state.done === true) return { done: true, records: 0 };
  if (state.state === "collecting") {
    const thresholds = new Map<string, number>();
    const cursor = record(state.cursor);
    const page = originPage(
      await binding.originPageRead(
        generation,
        cursor === undefined ? undefined : JSON.stringify(cursor),
        256,
      ),
    );
    for (const entry of page.records) {
      if (
        entry.kind !== PUSH_ENVELOPE_ORIGIN ||
        (entry.flags & ORIGIN_QUARANTINED_OR_DISCARDED) !== 0
      ) {
        continue;
      }
      const envelope = record(JSON.parse(decodeBase64Text(entry.payload))) ?? {};
      const commitSeq = envelope.commitSeq;
      if (typeof commitSeq !== "number" || !Number.isSafeInteger(commitSeq)) {
        throw new Error("Queued mutation has no valid durable commit sequence.");
      }
      if (!compatible(envelope, tables)) {
        const previous = thresholds.get(entry.identityKey);
        thresholds.set(
          entry.identityKey,
          previous === undefined ? commitSeq : Math.min(previous, commitSeq),
        );
      }
    }
    const done = await binding.migrationQueuePolicyWrite(
      generation,
      JSON.stringify({
        collectComplete: page.cursor === undefined || page.cursor === null,
        cursor: page.cursor,
        thresholds: [...thresholds].map(([identityKey, commitSeq]) => ({
          commitSeq,
          identityKey,
        })),
      }),
    );
    return { done, records: page.records.length };
  }
  const done = await binding.migrationQueuePolicyWrite(
    generation,
    JSON.stringify({ collectComplete: true, cursor: null, thresholds: [] }),
  );
  return { done, records: 0 };
}

function compatible(
  envelope: Record<string, unknown>,
  tables: ReadonlyMap<string, TableDef>,
): boolean {
  const targetTable = (value: unknown): TableDef | undefined =>
    typeof value === "string" ? tables.get(value) : undefined;
  const replicated = (value: unknown): TableDef | undefined => {
    const table = targetTable(value);
    return table?.placement === "replicated" ? table : undefined;
  };

  for (const candidate of arrayObjects(envelope.afterImages)) {
    const table = replicated(candidate.table);
    if (table === undefined) return false;
    if (candidate.content === "value") {
      if (!("value" in candidate)) return false;
      if (table.document === undefined) continue;
      try {
        validateJson(candidate.value, wireDocumentValidator(table, table.document), table.name);
      } catch {
        return false;
      }
    } else if (candidate.content !== "deleted") {
      return false;
    }
  }
  for (const effect of arrayObjects(envelope.merge)) {
    if (replicated(effect.table) === undefined) return false;
  }
  for (const checkpoint of arrayObjects(envelope.revisionCheckpoints)) {
    if (replicated(checkpoint.table) === undefined) return false;
  }
  for (const insert of arrayObjects(envelope.inserts)) {
    if (replicated(insert.table) === undefined) return false;
  }
  for (const read of arrayObjects(envelope.reads)) {
    if (replicated(read.table) === undefined) return false;
  }
  return true;
}

function wireDocumentValidator(table: TableDef, document: ValidatorJSON): ValidatorJSON {
  const relaxed = [
    ...(table.mergeFields ?? []).map(({ field }) => field),
    ...(table.localFields ?? []).map(({ field }) => field),
  ];
  if (relaxed.length === 0 || document.type !== "object") return document;
  let projected: ValidatorJSON = document;
  for (const field of relaxed) projected = optionalValidatorPath(projected, field.split("."));
  return projected;
}

function optionalValidatorPath(
  validator: ValidatorJSON,
  [head, ...tail]: readonly string[],
): ValidatorJSON {
  if (head === undefined || validator.type !== "object" || validator.value[head] === undefined) {
    return validator;
  }
  const fields = { ...validator.value };
  const child = fields[head]!;
  fields[head] =
    tail.length === 0
      ? { ...child, optional: true }
      : { ...child, fieldType: optionalValidatorPath(child.fieldType, tail) };
  return { ...validator, value: fields };
}

function arrayObjects(value: unknown): Array<Record<string, unknown>> {
  if (value === undefined) return [];
  if (!Array.isArray(value)) return [{}];
  return value.map((entry) => record(entry) ?? {});
}

async function validateOriginatedLocalFields(
  store: SetupReader,
  schema: StoreSchema,
  binding: MigrationBinding,
  generation: bigint | number,
): Promise<void> {
  const tables = new Map(schema.tables.map((table) => [table.name, table]));
  let cursor: OriginPageJson["cursor"];
  do {
    const page = originPage(
      await binding.originPageRead(
        generation,
        cursor === undefined || cursor === null ? undefined : JSON.stringify(cursor),
        512,
      ),
    );
    for (const entry of page.records) {
      if (
        entry.kind !== LOCAL_FIELD_ORIGIN ||
        (entry.flags & ORIGIN_QUARANTINED_OR_DISCARDED) !== 0
      ) {
        continue;
      }
      const origin = localFieldOrigin(entry.payload);
      const table = tables.get(origin.table);
      const field = table?.localFields?.find((candidate) => candidate.field === origin.field);
      const reason = `target contract does not accept ${origin.table}.${origin.field}`;
      if (table?.placement !== "replicated" || field === undefined) {
        await quarantineOrigin(binding, generation, entry, reason);
        continue;
      }

      const doc = await store.doc.read(origin.table, origin.id);
      if (doc !== undefined || field.validator === undefined) {
        continue;
      }
      try {
        validateJson(origin.value, field.validator, `${origin.table}.${origin.field}`);
      } catch (error) {
        await quarantineOrigin(
          binding,
          generation,
          entry,
          `${reason} without a base document: ${errorMessage(error)}`,
        );
      }
    }
    cursor = page.cursor;
  } while (cursor !== undefined && cursor !== null);
}

async function quarantineOrigin(
  binding: MigrationBinding,
  generation: bigint | number,
  origin: OriginRecordJson,
  reason: string,
): Promise<void> {
  await binding.migrationRecordDispositionWrite(
    generation,
    origin.identityKey,
    origin.kind,
    decodeBase64(origin.recordKey),
    "__embedded_target_contract__",
    reason,
    false,
  );
}

function decodeBase64Text(value: string): string {
  return new TextDecoder().decode(decodeBase64(value));
}

function decodeBase64(value: string): Uint8Array {
  const binary = atob(value);
  return Uint8Array.from(binary, (character) => character.charCodeAt(0));
}

function validateTargetDoc(
  table: TableDef,
  doc: StoredDoc,
  localFields: Record<string, unknown> | undefined,
  generation?: bigint | number,
): void {
  if (table.document !== undefined) {
    const data: Record<string, unknown> = { ...doc };
    delete data._creationTime;
    delete data._id;
    try {
      validateJson(data, table.document, table.name);
    } catch (error) {
      throw targetDocError(table, doc._id, generation, errorMessage(error), error);
    }
  }
  if (localFields === undefined) return;
  const declared = new Map((table.localFields ?? []).map((field) => [field.field, field]));
  for (const [field, value] of Object.entries(localFields)) {
    const local = declared.get(field);
    if (local === undefined) {
      throw targetDocError(
        table,
        doc._id,
        generation,
        `${table.name}.${field} is not a declared local field`,
      );
    }
    if (local.validator === undefined) continue;
    try {
      validateJson(value, local.validator, `${table.name}.${field}`);
    } catch (error) {
      throw targetDocError(table, doc._id, generation, errorMessage(error), error);
    }
  }
}

function targetDocError(
  table: TableDef,
  id: string,
  generation: bigint | number | undefined,
  detail: string,
  cause?: unknown,
): Error {
  const scope =
    generation === undefined ? "The target schema" : `Candidate migration generation ${generation}`;
  return new Error(
    `${scope} rejected ${table.name} row ${JSON.stringify(id)}: ${detail}. ${targetDocRemedy(table, detail)}; the active generation was preserved.`,
    cause === undefined ? undefined : { cause },
  );
}

function targetDocRemedy(table: TableDef, detail: string): string {
  const merge =
    table.placement === "replicated"
      ? table.mergeFields?.find((field) => detailNamesField(detail, `${table.name}.${field.field}`))
      : undefined;
  if (merge !== undefined) {
    return `${table.name}.${merge.field} is declared a collaborative ${merge.kind} field by the target schema, and rows written before that declaration carry no value the candidate can hydrate into it. Declare it optional so those rows stay valid, or declare it as a plain field in this release and promote it to a collaborative field in a later release, once every row carries a value`;
  }
  if (table.placement === "replicated") {
    return `Fix the mutation or migration that writes ${table.name} so every hydrated row satisfies the target schema`;
  }
  return `Fix the setup action that writes ${table.name} so every hydrated row satisfies the target schema`;
}

function detailNamesField(detail: string, path: string): boolean {
  if (!detail.startsWith(path)) return false;
  const next = detail.charAt(path.length);
  return next === "" || next === " " || next === ".";
}
