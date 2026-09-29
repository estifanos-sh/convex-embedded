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
import type {
  CountEditor,
  DocEditor,
  DocReader,
  Editor,
  SetEditor,
  TextEditor,
  TextReader,
} from "../merge/editor";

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

/** What a query reads of a collaborative field whose value reads as `Value`. */
export type ReaderOf<Value> = 0 extends 1 & Value
  ? DocReader
  : Value extends string
    ? TextReader
    : Value extends number | readonly unknown[]
      ? Record<never, never>
      : DocReader;

/** `ctx.db.field(table, id, field)` in a query: what it reads of one collaborative field. */
export type FieldRead<DataModel extends GenericDataModel> = <
  Table extends TableNamesInDataModel<DataModel>,
  Path extends string,
>(
  table: Table,
  id: GenericId<Table>,
  field: Path,
) => ReaderOf<PathValue<DocumentByName<DataModel, Table>, Path>>;

/** The merge writer a replicated mutation's handler is typed against, by its data model. */
export type EmbeddedMergeWriter<DataModel extends GenericDataModel> = {
  field: FieldEdit<DataModel>;
};

/** The merge writer as the runtime implements it, whatever the data model. */
export type MergeIntentWriter = {
  field: (table: string, id: string, field: string) => Editor;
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
