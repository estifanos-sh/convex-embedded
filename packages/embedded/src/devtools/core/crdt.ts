import type { RunnerDevtoolsCrdtField } from "../../runtime/runner";

/** A CRDT field reported by the device runtime. */
export type EmbeddedDevtoolsCrdtField = RunnerDevtoolsCrdtField;

/** One observed CRDT checkpoint fold. */
export interface EmbeddedDevtoolsCrdtFold {
  at: number;
  epoch: number;
  field: string;
  fromCursor?: string;
  rowId: string;
  table: string;
  tailBefore?: number;
  toCursor?: string;
}

/** CRDT diagnostics collected by the devtools source. */
export interface EmbeddedDevtoolsCrdt {
  fields: EmbeddedDevtoolsCrdtField[];
  folds: EmbeddedDevtoolsCrdtFold[];
  unavailable: readonly string[];
}

const RETAINED_FOLDS = 50;

/** @internal */
export const CRDT_UNAVAILABLE: readonly string[] = Object.freeze([
  "detached — server-only state on the component crdtFields row; never replicated to the device",
  "compaction — server-side checkpoint compaction state, reported only by the component",
]);

function fieldKey(field: EmbeddedDevtoolsCrdtField): string {
  return `${field.table}|${field.rowId}|${field.field}`;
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

/** @internal */
export class CrdtLog {
  private readonly previous = new Map<string, EmbeddedDevtoolsCrdtField>();
  private readonly folds: EmbeddedDevtoolsCrdtFold[] = [];

  record(fields: readonly EmbeddedDevtoolsCrdtField[], at: number): EmbeddedDevtoolsCrdt {
    for (const field of fields) {
      const key = fieldKey(field);
      const prior = this.previous.get(key);
      this.previous.set(key, field);
      if (!prior || prior.epoch !== field.epoch) continue;
      const from = prior.checkpoint?.throughCursor;
      const to = field.checkpoint?.throughCursor;
      if (to === undefined || to === from) continue;
      if (from !== undefined && to <= from) continue;
      this.folds.unshift({
        at,
        epoch: field.epoch,
        field: field.field,
        rowId: field.rowId,
        table: field.table,
        ...(prior.effectRead.status === "unavailable" ? {} : { tailBefore: prior.tail }),
        ...(from === undefined ? {} : { fromCursor: from }),
        toCursor: to,
      });
    }
    this.folds.length = Math.min(this.folds.length, RETAINED_FOLDS);
    return { fields: [...fields], folds: [...this.folds], unavailable: CRDT_UNAVAILABLE };
  }

  clear(): void {
    this.previous.clear();
    this.folds.length = 0;
  }
}
