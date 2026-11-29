/**
 * A push's stale check of its records on a field (build2.md §2, build5.md §2.5): the documents
 * `S` is built from, read on the check query's snapshot and carried to the push, which builds `S`
 * from them ({@link Head}).
 */
import type { Applied, Behind } from "../../../../../docs/spec/fields/log.yaml";
import type { Kind } from "../../sequence/schema";
import { Addressed } from "./addressed";
import { Field, PENDING } from "./field";
import type { Head } from "./head";
import { Own } from "./own";
import { Records, writerTie } from "./records";
import { Recorded } from "./recorded";
import type { Snap } from "./snapshot";
import type { Reads } from "./store";
import { FIRST } from "./version";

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
  /** Whether a record of the call keyed against a control its chunk answer read, a started
   * field's: a snapshot holding no control predates that start ({@link Behind}). */
  readonly started?: boolean;
}

/** {@link Asked}'s documents, read on the check's stale snapshot. */
export class Check {
  constructor(private readonly reads: Reads) {}

  /** The documents `S` reads: the control and head, the chunks and maps the own rows and the
   * call's ops reach, each record applied as the push applies it so the next one's reads are
   * `S`'s (every chunk when the row is not the chunks'), the root's keyed chunks that hold its
   * nested containers' keys, the writer's dictionary entry and the entry of each writer index the
   * call's ops name, its own unfolded rows or the state its last call kept of them
   * ({@link Applied}), its markers and admission. An answer whose snapshot predates the state the
   * device keyed against, a chunk or a dictionary entry its ops name, is `behind`
   * ({@link Behind}). */
  async read(asked: Asked): Promise<Snap> {
    const recorded = new Recorded(this.reads);
    await recorded.markers(asked.writer);
    await recorded.admission(asked.writer);
    const field = await Field.open(recorded, asked.field, asked.kind);
    if (field === undefined) {
      const first = { version: FIRST, seed: asked.digest };
      recorded.kept =
        (await new Own(recorded).kept(asked.field, asked.writer, first)) !== undefined;
      if (!recorded.kept) await recorded.own(asked.field, asked.writer);
      return asked.started === true ? { ...recorded.snap, behind: true } : recorded.snap;
    }
    const named = await recorded.name(asked.field, asked.writer);
    const own = named?.index ?? PENDING;
    const tie = writerTie(asked.writer);
    if (asked.whole === true || asked.digest !== field.control.digest) {
      await field.all();
      for (const row of await recorded.own(asked.field, asked.writer))
        for (const record of Records.decode(row.records, row.writer).records)
          await field.need([...record.ops, ...(record.correction ?? [])], own);
      for (const bytes of asked.ops) {
        const ops = Addressed.decode(new Uint8Array(bytes), tie);
        if (!(await field.knows(ops, own))) return { ...recorded.snap, behind: true };
        if ((await field.tied(ops, own, tie)).kind === "unnamed")
          return { ...recorded.snap, behind: true };
      }
      return recorded.snap;
    }
    const owned = new Own(recorded);
    const kept = await owned.kept(asked.field, asked.writer, field.control);
    recorded.kept = kept !== undefined;
    await owned.apply(field, asked.writer, own, kept);
    for (const bytes of asked.ops) {
      const ops = Addressed.decode(new Uint8Array(bytes), tie);
      if (!(await field.knows(ops, own))) return { ...recorded.snap, behind: true };
      await field.need(ops, own);
      if ((await field.tied(ops, own, tie)).kind === "unnamed")
        return { ...recorded.snap, behind: true };
      const judged = await field.judge(ops, own);
      if (!judged.held) await field.apply(ops, own, judged);
    }
    await field.present();
    return recorded.snap;
  }
}
