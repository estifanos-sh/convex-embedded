import type { RunnerDevtoolsMergeField } from "../../runtime/runner";

/** A merge field reported by the device runtime. */
export type EmbeddedDevtoolsMergeField = RunnerDevtoolsMergeField;

/** merge diagnostics collected by the devtools source. */
export interface EmbeddedDevtoolsMerge {
  fields: EmbeddedDevtoolsMergeField[];
  unavailable: readonly string[];
}

/** @internal */
export const MERGE_UNAVAILABLE: readonly string[] = Object.freeze([
  "detached — server-only state on the component mergeFields row; never replicated to the device",
  "compaction — server-side checkpoint compaction state, reported only by the component",
]);

/** @internal */
export function mergeView(fields: readonly EmbeddedDevtoolsMergeField[]): EmbeddedDevtoolsMerge {
  return { fields: [...fields], unavailable: MERGE_UNAVAILABLE };
}

/** The tail column's marker: a truncated page is a lower bound and an unreadable one is not a zero. */
export function mergeTailCell(field: EmbeddedDevtoolsMergeField): string {
  if (field.effectRead.status === "unavailable") return "unavailable";
  return field.effectRead.status === "truncated" ? `${field.tail}+` : String(field.tail);
}

/** The detail panel's tail depth, naming the failed read instead of swallowing its reason. */
export function mergeTailDepth(field: EmbeddedDevtoolsMergeField): string {
  if (field.effectRead.status === "unavailable") return `unavailable: ${field.effectRead.error}`;
  return field.effectRead.status === "truncated"
    ? `${field.tail}+ (page cap reached)`
    : String(field.tail);
}
