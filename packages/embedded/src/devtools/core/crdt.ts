import type { RunnerDevtoolsCrdtField } from "../../runtime/runner";

export type EmbeddedDevtoolsCrdtField = RunnerDevtoolsCrdtField;

export interface EmbeddedDevtoolsCrdtFold {
  at: number;
  epoch: number;
  field: string;
  fromCursor?: string;
  rowId: string;
  table: string;
  tailBefore: number;
  toCursor?: string;
}

export interface EmbeddedDevtoolsCrdt {
  fields: EmbeddedDevtoolsCrdtField[];
  folds: EmbeddedDevtoolsCrdtFold[];
  unavailable: readonly string[];
}

const RETAINED_FOLDS = 50;

export const CRDT_UNAVAILABLE: readonly string[] = Object.freeze([
  "detached — server-only state on the component crdtFields row; never replicated to the device",
  "compaction — server-side checkpoint compaction state, reported only by the component",
]);

function fieldKey(field: EmbeddedDevtoolsCrdtField): string {
  return `${field.table}|${field.rowId}|${field.field}`;
}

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
        tailBefore: prior.tail,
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
