import { Minted } from "../lib/minted";
import { Taken } from "../component/sequenced/taken";
import type { Inserts as InsertsLaw } from "../../../../docs/spec/mutations/replay.yaml";

/** The device's inserts as the deployment's run settles them. */
export interface Matched {
  /** Each device insert the run made a row for, by the device's ordinal. */
  readonly taken: readonly { ordinal: number; table: string; id: string; localId?: string }[];
}

/**
 * The run wins on inserts ({@link InsertsLaw}): within each table the device's
 * inserts take the run's rows in order; a device insert left over names a row the deployment never
 * made, which its device drops, and a run row left over is the deployment's own, which reaches
 * every device by sync.
 */
export class Inserts {
  /** The ids a record's `inserts` joins, in order. */
  static minted(this: void, text: string): string[] {
    return text.length === 0 ? [] : text.split(",");
  }

  /** A record's inserts, each the id its device minted and its table, which `decodeSent` checked
   * each id names. */
  static decode(this: void, text: string): { ordinal: number; table: string; localId: string }[] {
    return Inserts.minted(text).map((localId, ordinal) => ({
      ordinal,
      table: localId.slice(0, localId.length - Minted.SUFFIX),
      localId,
    }));
  }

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
    for (const { ordinal, table, localId } of expected) {
      const at = next.get(table) ?? 0;
      const id = made.get(table)?.[at];
      if (id === undefined) continue;
      next.set(table, at + 1);
      taken.push(localId === undefined ? { ordinal, table, id } : { ordinal, table, id, localId });
    }
    return { taken };
  }

  /**
   * The rows a record's device inserts took, by `text`, its answer's {@link Taken}: each row by its
   * table, the hosted id its run made, the id its device minted and its place among the record's
   * inserts. A replay's answer names these rows as written and their lineage by this alone, never
   * row by row.
   */
  static taken(
    this: void,
    minted: string,
    text: string,
  ): { ordinal: number; table: string; id: string; localId: string }[] {
    const ids = Taken.decode(text);
    const taken: { ordinal: number; table: string; id: string; localId: string }[] = [];
    if (ids.length === 0) return taken;
    for (const { ordinal, table, localId } of Inserts.decode(minted)) {
      const id = ids[ordinal];
      if (id !== undefined && id !== null) taken.push({ ordinal, table, id, localId });
    }
    return taken;
  }
}
