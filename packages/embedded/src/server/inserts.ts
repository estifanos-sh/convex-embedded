import type { Inserts as InsertsLaw } from "../../../../docs/spec/mutations/replay.yaml";

/** The device's inserts as the deployment's run settles them. */
export interface Matched {
  /** Each device insert the run made a row for, by the device's ordinal. */
  readonly taken: readonly { ordinal: number; table: string; id: string; localId?: string }[];
  /** Each row the run made for a device insert that minted an id, to that id: its lineage. */
  readonly lineages: ReadonlyMap<string, string>;
}

/**
 * The run wins on inserts ({@link InsertsLaw}): within each table the device's
 * inserts take the run's rows in order; a device insert left over names a row the deployment never
 * made, which its device drops, and a run row left over is the deployment's own, which reaches
 * every device by sync.
 */
export class Inserts {
  static match(
    this: void,
    expected: readonly { ordinal: number; table: string; localId?: string | undefined }[],
    actual: readonly { table: string; id: string }[],
  ): Matched {
    const made = new Map<string, string[]>();
    for (const { table, id } of actual) {
      const rows = made.get(table);
      if (rows === undefined) made.set(table, [id]);
      else rows.push(id);
    }
    const next = new Map<string, number>();
    const taken: { ordinal: number; table: string; id: string; localId?: string }[] = [];
    const lineages = new Map<string, string>();
    for (const { ordinal, table, localId } of expected) {
      const at = next.get(table) ?? 0;
      const id = made.get(table)?.[at];
      if (id === undefined) continue;
      next.set(table, at + 1);
      taken.push({ ordinal, table, id, ...(localId === undefined ? {} : { localId }) });
      if (localId !== undefined) lineages.set(`${table}\u0000${id}`, localId);
    }
    return { taken, lineages };
  }
}
