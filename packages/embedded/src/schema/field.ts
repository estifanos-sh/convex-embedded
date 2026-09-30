import { record } from "../lib/record";
import type { EmbeddedMergeKind } from "./meta";
import type {
  DocumentByName,
  GenericDataModel,
  GenericDatabaseWriter,
  TableNamesInDataModel,
  WithoutSystemFields,
} from "convex/server";
import type { GenericId } from "convex/values";

/** What an insert takes: the row's fields, collaborative ones as their plain values. */
export type EmbeddedInsertDocument<Document> = Document;

export interface EmbeddedDatabaseWriter<DataModel extends GenericDataModel> extends Omit<
  GenericDatabaseWriter<DataModel>,
  "insert"
> {
  insert<Table extends TableNamesInDataModel<DataModel>>(
    table: Table,
    value: EmbeddedInsertDocument<WithoutSystemFields<DocumentByName<DataModel, Table>>>,
  ): Promise<GenericId<Table>>;
}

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

export function emptyMergeValue(
  kind: EmbeddedMergeKind,
  marks?: boolean,
): "" | 0 | [] | Record<string, never> | { text: ""; marks: [] } {
  switch (kind) {
    case "text":
      return marks === true ? { text: "", marks: [] } : "";
    case "count":
      return 0;
    case "set":
      return [];
    case "doc":
      return {};
  }
}

export function fillMergeValues<T extends Record<string, unknown>>(
  required:
    | ReadonlyMap<string, EmbeddedMergeKind | { kind: EmbeddedMergeKind; marks?: true }>
    | undefined,
  values: T,
): T {
  if (required === undefined || required.size === 0) return values;
  let filled: Record<string, unknown> = values;
  for (const [field, declared] of required) {
    if (filled[field] !== undefined) continue;
    if (filled === values) filled = { ...values };
    filled[field] =
      typeof declared === "string"
        ? emptyMergeValue(declared)
        : emptyMergeValue(declared.kind, declared.marks === true);
  }
  return filled as T;
}
