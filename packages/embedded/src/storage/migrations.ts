import type { ValidatorJSON } from "convex/values";

import { validateJson } from "../runtime/validate";
import { errorMessage, normalizeStorageError } from "../lib/error";
import type { RuntimeStorage, StoreSchema, StoredDoc, TableDef } from "./types";

interface MigrationBinding {
  migrationBegin(schema: StoreSchema): Promise<string> | string;
  migrationCommit(schema: StoreSchema, generation: bigint | number): Promise<void> | void;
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

interface Candidate {
  activeGeneration: number;
  candidateGeneration: number;
  cleanupGeneration?: number | null;
  retiredGenerations: number[];
  required: boolean;
  resumed: boolean;
  setupComplete: boolean;
  sourceSchema: StoreSchema;
}

export interface StoreSetupCandidate {
  readonly activeGeneration: number;
  readonly generation: number;
  readonly cleanupGeneration?: number;
  readonly required: boolean;
  readonly resumed: boolean;
  readonly setupComplete: boolean;
  readonly sourceSchema: StoreSchema;
  readonly retiredGenerations: readonly number[];
}

export async function prepareStoreSetup(
  binding: MigrationBinding,
  schema: StoreSchema,
): Promise<StoreSetupCandidate> {
  let encoded: string;
  try {
    encoded = await binding.migrationBegin(schema);
  } catch (error) {
    throw normalizeStorageError(error);
  }
  const candidate = JSON.parse(encoded) as Candidate;
  return {
    activeGeneration: candidate.activeGeneration,
    generation: candidate.candidateGeneration,
    cleanupGeneration: candidate.cleanupGeneration ?? undefined,
    required: candidate.required,
    resumed: candidate.resumed,
    setupComplete: candidate.setupComplete,
    sourceSchema: candidate.sourceSchema,
    retiredGenerations: candidate.retiredGenerations,
  };
}

export async function finalizeStoreSetup(
  binding: MigrationBinding,
  schema: StoreSchema,
  generation: number,
): Promise<void> {
  try {
    await binding.migrationCommit(schema, generation);
  } catch (error) {
    throw normalizeStorageError(error);
  }
}

export async function validateStoreSetup(
  store: RuntimeStorage,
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

interface OriginPageJson {
  records: Array<{
    identityKey: string;
    kind: number;
    recordKey: string;
    flags: number;
    payload: string;
  }>;
  cursor?: { identityKey: string; kind: number; recordKey: string } | null;
}

type LocalFieldOrigin = { table: string; id: string; field: string; value: unknown };

export async function applyQueuedMutationPolicy(
  binding: MigrationBinding,
  schema: StoreSchema,
  generation: bigint | number,
): Promise<void> {
  for (;;) {
    const step = await applyQueuedMutationPolicyStep(binding, schema, generation);
    if (step.done) return;
  }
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
  const state = JSON.parse(await binding.migrationQueuePolicyStateRead(generation)) as {
    cursor?: OriginPageJson["cursor"];
    done: boolean;
    state: string;
  };
  if (state.done) return { done: true, records: 0 };
  if (state.state === "collecting") {
    const thresholds = new Map<string, number>();
    const page = JSON.parse(
      await binding.originPageRead(
        generation,
        state.cursor === undefined || state.cursor === null
          ? undefined
          : JSON.stringify(state.cursor),
        256,
      ),
    ) as OriginPageJson;
    for (const record of page.records) {
      if (
        record.kind !== PUSH_ENVELOPE_ORIGIN ||
        (record.flags & ORIGIN_QUARANTINED_OR_DISCARDED) !== 0
      ) {
        continue;
      }
      const envelope = JSON.parse(decodeBase64Text(record.payload)) as Record<string, unknown>;
      const commitSeq = envelope.commitSeq;
      if (typeof commitSeq !== "number" || !Number.isSafeInteger(commitSeq)) {
        throw new Error("Queued mutation has no valid durable commit sequence.");
      }
      if (!isQueuedEnvelopeCompatible(envelope, tables)) {
        const previous = thresholds.get(record.identityKey);
        thresholds.set(
          record.identityKey,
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

function isQueuedEnvelopeCompatible(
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
        validateJson(candidate.value, wireDocumentValidator(table), table.name);
      } catch {
        return false;
      }
    } else if (candidate.content !== "deleted") {
      return false;
    }
  }
  for (const effect of arrayObjects(envelope.crdt)) {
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

function wireDocumentValidator(table: TableDef): ValidatorJSON {
  const document = table.document as ValidatorJSON;
  const relaxed = [
    ...(table.crdtFields ?? []).map(({ field }) => field),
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
  return value.map((entry) =>
    entry !== null && typeof entry === "object" && !Array.isArray(entry)
      ? (entry as Record<string, unknown>)
      : {},
  );
}

async function validateOriginatedLocalFields(
  store: RuntimeStorage,
  schema: StoreSchema,
  binding: MigrationBinding,
  generation: bigint | number,
): Promise<void> {
  const tables = new Map(schema.tables.map((table) => [table.name, table]));
  let cursor: OriginPageJson["cursor"];
  do {
    const page = JSON.parse(
      await binding.originPageRead(
        generation,
        cursor === undefined || cursor === null ? undefined : JSON.stringify(cursor),
        512,
      ),
    ) as OriginPageJson;
    for (const record of page.records) {
      if (
        record.kind !== LOCAL_FIELD_ORIGIN ||
        (record.flags & ORIGIN_QUARANTINED_OR_DISCARDED) !== 0
      ) {
        continue;
      }
      const origin = JSON.parse(decodeBase64Text(record.payload)) as LocalFieldOrigin;
      const table = tables.get(origin.table);
      const field = table?.localFields?.find((candidate) => candidate.field === origin.field);
      const reason = `target contract does not accept ${origin.table}.${origin.field}`;
      if (table?.placement !== "replicated" || field === undefined) {
        await quarantineOrigin(binding, generation, record, reason);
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
          record,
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
  record: OriginPageJson["records"][number],
  reason: string,
): Promise<void> {
  await binding.migrationRecordDispositionWrite(
    generation,
    record.identityKey,
    record.kind,
    decodeBase64(record.recordKey),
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
  const crdt =
    table.placement === "replicated"
      ? table.crdtFields?.find((field) => detailNamesField(detail, `${table.name}.${field.field}`))
      : undefined;
  if (crdt !== undefined) {
    return `${table.name}.${crdt.field} is declared a collaborative ${crdt.kind} field by the target schema, and rows written before that declaration carry no value the candidate can hydrate into it. Declare it optional so those rows stay valid, or declare it as a plain field in this release and promote it to a collaborative field in a later release, once every row carries a value`;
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
