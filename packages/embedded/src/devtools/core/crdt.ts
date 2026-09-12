import type { RunnerDevtoolsCrdtField } from "../../runtime/runner";

/** A CRDT field reported by the device runtime. */
export type EmbeddedDevtoolsCrdtField = RunnerDevtoolsCrdtField;

/** CRDT diagnostics collected by the devtools source. */
export interface EmbeddedDevtoolsCrdt {
  fields: EmbeddedDevtoolsCrdtField[];
  unavailable: readonly string[];
}

/** @internal */
export const CRDT_UNAVAILABLE: readonly string[] = Object.freeze([
  "detached — server-only state on the component crdtFields row; never replicated to the device",
  "compaction — server-side checkpoint compaction state, reported only by the component",
]);

/** @internal */
export function crdtView(fields: readonly EmbeddedDevtoolsCrdtField[]): EmbeddedDevtoolsCrdt {
  return { fields: [...fields], unavailable: CRDT_UNAVAILABLE };
}

/** The tail column's marker: a truncated page is a lower bound and an unreadable one is not a zero. */
export function crdtTailCell(field: EmbeddedDevtoolsCrdtField): string {
  if (field.effectRead.status === "unavailable") return "unavailable";
  return field.effectRead.status === "truncated" ? `${field.tail}+` : String(field.tail);
}

/** The detail panel's tail depth, naming the failed read instead of swallowing its reason. */
export function crdtTailDepth(field: EmbeddedDevtoolsCrdtField): string {
  if (field.effectRead.status === "unavailable") return `unavailable: ${field.effectRead.error}`;
  return field.effectRead.status === "truncated"
    ? `${field.tail}+ (page cap reached)`
    : String(field.tail);
}
