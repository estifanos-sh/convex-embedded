import { Minted } from "../lib/minted";
import { Taken } from "../component/sequenced/taken";
import type { Inserts as InsertsLaw } from "../../../../docs/spec/mutations/replay.yaml";

export interface Matched {
  readonly taken: readonly { ordinal: number; table: string; id: string; localId?: string }[];
}

/** {@link InsertsLaw} */
export class Inserts {
  constructor(readonly text: string) {}

  get minted(): string[] {
    return this.text.length === 0 ? [] : this.text.split(",");
  }

  entries(): { ordinal: number; table: string; localId: string }[] {
    return this.minted.map((localId, ordinal) => ({
      ordinal,
      table: localId.slice(0, localId.length - Minted.SUFFIX),
      localId,
    }));
  }

  static decode(this: void, text: string): { ordinal: number; table: string; localId: string }[] {
    return new Inserts(text).entries();
  }

  // docs/spec/mutations/replay.yaml, Extra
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

  /** {@link InsertsLaw} */
  taken(effects: string): { ordinal: number; table: string; id: string; localId: string }[] {
    const ids = Taken.decode(effects);
    const taken: { ordinal: number; table: string; id: string; localId: string }[] = [];
    if (ids.length === 0) return taken;
    for (const { ordinal, table, localId } of this.entries()) {
      const id = ids[ordinal];
      if (id !== undefined && id !== null) taken.push({ ordinal, table, id, localId });
    }
    return taken;
  }
}
