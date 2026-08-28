/**
 * Device-local collaborative-field state for the devtools CRDT tab.
 *
 * The runtime snapshot reports each field's checkpoint and tail as they stand right now. A fold is
 * a transition between two such snapshots — the checkpoint's `throughCursor` advances and the tail
 * collapses — so it is invisible in any single one. This module retains the previous reading per
 * field and names that transition.
 *
 * @packageDocumentation
 */
import type { RunnerDevtoolsCrdtField } from "../../runtime/runner";

/** One collaborative field's device-local state. @public */
export type EmbeddedDevtoolsCrdtField = RunnerDevtoolsCrdtField;

/** One observed checkpoint fold. @public */
export interface EmbeddedDevtoolsCrdtFold {
  at: number;
  epoch: number;
  field: string;
  /** The checkpoint cursor before the fold; absent when the field had no checkpoint. */
  fromCursor?: string;
  rowId: string;
  table: string;
  /** Tail depth immediately before the fold — the effects the fold absorbed. */
  tailBefore: number;
  toCursor?: string;
}

/** CRDT state rendered by the CRDT tab. @public */
export interface EmbeddedDevtoolsCrdt {
  fields: EmbeddedDevtoolsCrdtField[];
  /** Observed checkpoint folds, newest first. */
  folds: EmbeddedDevtoolsCrdtFold[];
  /**
   * Why `detached` is absent from every field. `detached` lives only on the deployment's component
   * `crdtFields` row and is never replicated to the device, so devtools reports it as unknown
   * rather than issuing a round trip the app did not ask for.
   */
  unavailable: readonly string[];
}

const RETAINED_FOLDS = 50;

/** The fields devtools cannot answer from device-local state alone. @internal */
export const CRDT_UNAVAILABLE: readonly string[] = Object.freeze([
  "detached — server-only state on the component crdtFields row; never replicated to the device",
  "compaction — server-side checkpoint compaction state, reported only by the component",
]);

function fieldKey(field: EmbeddedDevtoolsCrdtField): string {
  return `${field.table}|${field.rowId}|${field.field}`;
}

/** Retains the previous per-field reading so a fold between snapshots becomes observable. @internal */
export class CrdtLog {
  private readonly previous = new Map<string, EmbeddedDevtoolsCrdtField>();
  private readonly folds: EmbeddedDevtoolsCrdtFold[] = [];

  /** Fold the new reading in and return the state to render. */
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
