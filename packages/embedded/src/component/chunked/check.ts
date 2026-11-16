/**
 * A push's stale check of its records on a field (build2.md §2, build5.md §2.5): the documents
 * `S` is built from, read on the check query's snapshot and carried to the push, which builds `S`
 * from them ({@link Head}).
 */
import type { Behind } from "../../../../../docs/spec/fields/log.yaml";
import type { Kind } from "../../sequence/schema";
import { Addressed } from "./addressed";
import { Field, PENDING } from "./field";
import type { Head } from "./head";
import { Records } from "./records";
import { Recorded } from "./recorded";
import type { Snap } from "./snapshot";
import type { Reads } from "./store";

export interface Asked {
  readonly field: string;
  readonly kind: Kind;
  readonly writer: string;
  /** The digest of the row's value, as the application row holds it. */
  readonly digest: string;
  /** The call's records' ops on the field, each by container ({@link Addressed}). */
  readonly ops: readonly ArrayBuffer[];
  /** Every chunk, for a push whose correction needed chunks a first check did not read. */
  readonly whole?: boolean;
}

/** {@link Asked}'s documents, read on the check's stale snapshot. */
export class Check {
  constructor(private readonly reads: Reads) {}

  /** The documents `S` reads: the control and head, the chunks and maps the own rows and the
   * call's ops reach (every chunk when the row is not the chunks'), the writer's dictionary entry
   * and its own unfolded rows, its markers and admission. An answer whose snapshot predates the
   * state the device keyed against is `behind` ({@link Behind}). */
  async read(asked: Asked): Promise<Snap> {
    const recorded = new Recorded(this.reads);
    await recorded.markers(asked.writer);
    await recorded.admission(asked.writer);
    const field = await Field.open(recorded, asked.field, asked.kind);
    if (field === undefined) {
      await recorded.own(asked.field, asked.writer);
      return recorded.snap;
    }
    const named = await recorded.name(asked.field, asked.writer);
    const own = named?.index ?? PENDING;
    if (asked.whole === true || asked.digest !== field.control.digest) await field.all();
    for (const row of await recorded.own(asked.field, asked.writer))
      for (const record of Records.decode(row.records).records)
        await field.need([...record.ops, ...(record.correction ?? [])], own);
    for (const bytes of asked.ops) {
      const ops = Addressed.decode(new Uint8Array(bytes));
      if (!(await field.knows(ops, own))) return { ...recorded.snap, behind: true };
      await field.need(ops, own);
    }
    return recorded.snap;
  }
}
