import { record } from "../lib/record";
import type { EmbeddedMergeKind } from "./meta";

export function fieldValue(document: unknown, field: string): unknown {
  let cursor: unknown = document;
  for (const segment of field.split(".")) cursor = record(cursor)?.[segment];
  return cursor;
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
