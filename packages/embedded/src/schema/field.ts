import { EmbeddedInvalidArgumentError } from "../lib/error";
import { record } from "../lib/record";
import type { EmbeddedMergeKind } from "./meta";
import type { DocFieldCapability } from "./document";
import type {
  DocumentByName,
  GenericDataModel,
  GenericDatabaseWriter,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { GenericId } from "convex/values";
import type { CountEditor, DocEditor, Editor, SetEditor, TextEditor } from "../merge/editor";

type PagedInsertValue<Value> = Value extends undefined
  ? undefined
  : Value extends DocFieldCapability
    ? never
    : Value extends ArrayBuffer | readonly unknown[]
      ? Value
      : Value extends object
        ? EmbeddedInsertDocument<Value>
        : Value;

export type EmbeddedInsertDocument<Document> = {
  [
    Field in keyof Document as Exclude<Document[Field], undefined> extends DocFieldCapability
      ? never
      : Field
  ]: PagedInsertValue<Document[Field]>;
};

export interface EmbeddedDatabaseWriter<DataModel extends GenericDataModel> extends Omit<
  GenericDatabaseWriter<DataModel>,
  "insert"
> {
  insert<Table extends TableNamesInDataModel<DataModel>>(
    table: Table,
    value: EmbeddedInsertDocument<WithoutSystemFields<DocumentByName<DataModel, Table>>>,
  ): Promise<GenericId<Table>>;
}

/** The merge intents `ctx.db` accepts inside a mutation, hosted and embedded alike. */
/** The intent a hosted job authors: the same shape a device carries for one field kind. */
export type HostedIntent =
  | { op: "splice"; index: number; delete: number; insert: string }
  | { op: "add"; delta: number }
  | { op: "add" | "delete"; value: unknown };

/** One group a hosted job authored, or already had applied under the same action. */
export interface HostedAuthored {
  readonly id: string;
  readonly applied: boolean;
}

/** The value a dotted field path names in a document. */
type PathValue<Document, Path extends string> = Path extends `${infer Head}.${infer Rest}`
  ? Head extends keyof Document
    ? PathValue<NonNullable<Document[Head]>, Rest>
    : never
  : Path extends keyof Document
    ? NonNullable<Document[Path]>
    : never;

/**
 * The editor of a collaborative field whose value reads as `Value`. Only a document's projection
 * can be `any`; every other kind reads as a string, a number, or an array.
 */
export type EditorOf<Value> = 0 extends 1 & Value
  ? DocEditor
  : Value extends string
    ? TextEditor
    : Value extends number
      ? CountEditor
      : Value extends readonly (infer Member)[]
        ? SetEditor<Member>
        : DocEditor;

/**
 * `ctx.db.field(table, id, field)`: the editor of one collaborative field of a row. Its verbs are
 * the field kind's authoring verbs; every edit a mutation makes to the field commits with the
 * mutation as one group, and a mutation that throws authors nothing.
 */
export type FieldEdit<DataModel extends GenericDataModel> = <
  Table extends TableNamesInDataModel<DataModel>,
  Path extends string,
>(
  table: Table,
  id: GenericId<Table>,
  field: Path,
) => EditorOf<PathValue<DocumentByName<DataModel, Table>, Path>>;

/** The merge writer a replicated mutation's handler is typed against, by its data model. */
export type EmbeddedMergeWriter<DataModel extends GenericDataModel> = Omit<
  MergeIntentWriter,
  "field"
> & { field: FieldEdit<DataModel> & Pick<MergeIntentWriter["field"], "merge" | "author"> };

/** The merge writer as the runtime implements it, whatever the data model. */
export type MergeIntentWriter = {
  field: ((table: string, id: string, field: string) => Editor) & {
    merge(table: string, id: string, field: string, change: { update: ArrayBuffer }): Promise<void>;
    /**
     * Author one group as the field's hosted writer, from server code with no device: a scheduled
     * job, a cron, or a bot. `action` is fixed before the job runs; a retry under it answers the
     * group already applied. A mutation replayed from a device refuses it.
     */
    author(
      table: string,
      id: string,
      field: string,
      change: { action: string; intent: HostedIntent },
    ): Promise<HostedAuthored>;
  };
  text: {
    splice(
      table: string,
      id: string,
      field: string,
      change: { index: number; delete: number; insert: string },
    ): Promise<void>;
  };
  count: {
    add(table: string, id: string, field: string, value: number): Promise<void>;
  };
  set: {
    add(table: string, id: string, field: string, value: unknown): Promise<void>;
    delete(table: string, id: string, field: string, value: unknown): Promise<void>;
  };
};

export function fieldValue(document: unknown, field: string): unknown {
  let cursor: unknown = document;
  for (const segment of field.split(".")) cursor = record(cursor)?.[segment];
  return cursor;
}

function highSurrogate(unit: number): boolean {
  return unit >= 0xd800 && unit <= 0xdbff;
}

function lowSurrogate(unit: number): boolean {
  return unit >= 0xdc00 && unit <= 0xdfff;
}

function splitsSurrogatePair(text: string, offset: number): boolean {
  return (
    offset > 0 &&
    offset < text.length &&
    highSurrogate(text.charCodeAt(offset - 1)) &&
    lowSurrogate(text.charCodeAt(offset))
  );
}

export function hasUnpairedSurrogate(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const unit = text.charCodeAt(i);
    if (highSurrogate(unit)) {
      if (!lowSurrogate(text.charCodeAt(i + 1))) return true;
      i += 1;
    } else if (lowSurrogate(unit)) {
      return true;
    }
  }
  return false;
}

export function assertIntentField(
  table: string,
  field: string,
  kind: EmbeddedMergeKind,
  declared: EmbeddedMergeKind | undefined,
): void {
  if (declared === undefined)
    throw new EmbeddedInvalidArgumentError(`${table}.${field} is not an embedded ${kind} field`);
  if (declared !== kind)
    throw new EmbeddedInvalidArgumentError(
      `${table}.${field} is embedded ${declared}, not ${kind}`,
    );
}

export function assertFiniteDelta(table: string, field: string, delta: number): void {
  if (!Number.isFinite(delta)) {
    throw new EmbeddedInvalidArgumentError(
      `count.add: ${table}.${field} delta must be a finite number`,
    );
  }
}

export function emptyMergeValue(kind: EmbeddedMergeKind): "" | 0 | [] | Record<string, never> {
  switch (kind) {
    case "text":
      return "";
    case "count":
      return 0;
    case "set":
      return [];
    case "doc":
      return {};
  }
}

export function fillMergeValues<T extends Record<string, unknown>>(
  required: ReadonlyMap<string, EmbeddedMergeKind> | undefined,
  values: T,
): T {
  if (required === undefined || required.size === 0) return values;
  let filled: Record<string, unknown> = values;
  for (const [field, kind] of required) {
    if (filled[field] !== undefined) continue;
    if (filled === values) filled = { ...values };
    filled[field] = emptyMergeValue(kind);
  }
  return filled as T;
}

export type CountAddDecision = { consume: false } | { consume: true; next: number };

export function validateCountAdd(
  table: string,
  id: string,
  field: string,
  document: Record<string, unknown> | null,
  delta: number,
): CountAddDecision {
  assertFiniteDelta(table, field, delta);
  if (!document) throw new EmbeddedInvalidArgumentError(`count.add: document not found: ${id}`);
  const currentValue = fieldValue(document, field);
  if (currentValue !== undefined && typeof currentValue !== "number") {
    throw new EmbeddedInvalidArgumentError(`count.add: ${table}.${field} is not a number`);
  }
  if (delta === 0) return { consume: false };
  const next = (currentValue ?? 0) + delta;
  if (!Number.isFinite(next)) {
    throw new EmbeddedInvalidArgumentError(
      `count.add: ${table}.${field} result must be a finite number`,
    );
  }
  return { consume: true, next };
}

export function validateSetField(
  operation: "set.add" | "set.delete",
  table: string,
  id: string,
  field: string,
  document: Record<string, unknown> | null,
): unknown[] {
  if (!document) throw new EmbeddedInvalidArgumentError(`${operation}: document not found: ${id}`);
  const currentValue = fieldValue(document, field);
  if (currentValue !== undefined && !Array.isArray(currentValue)) {
    throw new EmbeddedInvalidArgumentError(`${operation}: ${table}.${field} is not an array`);
  }
  return (currentValue as unknown[] | undefined) ?? [];
}

export function validateTextSplice(
  table: string,
  id: string,
  field: string,
  document: Record<string, unknown> | null,
  change: { delete: number; index: number; insert: string },
): string {
  if (Object.keys(change).some((key) => key !== "index" && key !== "delete" && key !== "insert"))
    throw new EmbeddedInvalidArgumentError(
      "text.splice: a change carries only index, delete and insert",
    );
  if (!document) throw new EmbeddedInvalidArgumentError(`text.splice: document not found: ${id}`);
  const currentValue = fieldValue(document, field);
  if (currentValue !== undefined && typeof currentValue !== "string") {
    throw new EmbeddedInvalidArgumentError(`text.splice: ${table}.${field} is not a string`);
  }
  const source = (currentValue as string | undefined) ?? "";
  const end = change.index + change.delete;
  if (
    change.index < 0 ||
    change.delete < 0 ||
    change.index > source.length ||
    end > source.length
  ) {
    throw new EmbeddedInvalidArgumentError(
      "text.splice: change range is outside the current value",
    );
  }
  if (splitsSurrogatePair(source, change.index) || splitsSurrogatePair(source, end)) {
    throw new EmbeddedInvalidArgumentError(
      "text.splice: change range must start and end on a Unicode scalar boundary",
    );
  }
  if (hasUnpairedSurrogate(change.insert)) {
    throw new EmbeddedInvalidArgumentError(
      "text.splice: insert is not valid Unicode (contains an unpaired surrogate)",
    );
  }
  return source;
}

export function textSpliceIntent(
  source: string,
  change: { delete: number; index: number; insert: string },
): { delete: number; index: number; insert: string } {
  const end = change.index + change.delete;
  return {
    delete: codePointLength(source.slice(change.index, end)),
    index: codePointLength(source.slice(0, change.index)),
    insert: change.insert,
  };
}

function codePointLength(text: string): number {
  let count = 0;
  for (let i = 0; i < text.length; i += 1) {
    if (highSurrogate(text.charCodeAt(i)) && lowSurrogate(text.charCodeAt(i + 1))) i += 1;
    count += 1;
  }
  return count;
}
