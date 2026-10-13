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
