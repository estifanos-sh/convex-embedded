/**
 * A push's stale check of its records on a field (build2.md §2, build5.md §2.5): the documents
 * `S` is built from, read on the check query's snapshot and carried to the push, which builds `S`
 * from them ({@link Head}).
 */
import type {
  Applied,
  Behind,
  Born,
  Named,
  Reseeded,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Kind } from "../../sequence/schema";
import { Addressed } from "./addressed";
import { Container } from "./container";
import { Field, PENDING } from "./field";
import type { Head } from "./head";
import { Own } from "./own";
import { Records, writerTie } from "./records";
import { Recorded } from "./recorded";
import { type Snap, Snapshot } from "./snapshot";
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
  /** Unstarted on the stale snapshot the call trusts, whose writer's rows and kept state stand:
   * only its control is read again ({@link Behind}). */
  readonly unstarted?: boolean;
  /** A field of a row a record of the call inserts ({@link Born}), held bare. */
  readonly born?: boolean;
}

/** {@link Asked}'s documents, read on the check's stale snapshot. */
export class Check {
  constructor(private readonly reads: Reads) {}

  /** The writer's documents a call's check reads once however many fields it reads: its markers
   * and admission. */
  async writer(writer: string): Promise<Snap> {
    const recorded = new Recorded(this.reads);
    await recorded.markers(writer);
    await recorded.admission(writer);
    return recorded.snap;
  }

  /** {@link Check.field}'s documents beside the writer's ({@link Check.writer}), as one snap. */
  async read(asked: Asked): Promise<Snap> {
    const writer = await this.writer(asked.writer);
    return Snapshot.join(await this.field(asked), writer);
  }

  /** The documents `S` reads: the control and head, the chunks and maps the own rows and the
   * call's ops reach, each record applied as the push applies it so the next one's reads are
   * `S`'s (every chunk for a call that asks them whole), the root's keyed chunks that hold its nested containers' keys, the writer's
   * dictionary entry and the entry of each writer index the call's ops name, its own unfolded rows
   * or the state its last call kept of them ({@link Applied}); the writer's markers and admission
   * are {@link Check.writer}'s. An answer whose snapshot predates the state the
   * device keyed against, a chunk or a dictionary entry its ops name, is `behind`, and so is every
   * answer on a field unstarted there: nothing on it names the value its records were seeded on
   * ({@link Behind}). One whose row its control does not render reads no chunk, for the push opens
   * the first state of that row ({@link Reseeded}). */
  async field(asked: Asked): Promise<Snap> {
    const recorded = new Recorded(this.reads);
    try {
      return await this.#field(asked, recorded);
    } catch (error) {
      if (!Container.unnamedError(error)) throw error;
      await recorded.own(asked.field, asked.writer);
      return recorded.snap;
    }
  }

  /** {@link Named} */
  async #field(asked: Asked, recorded: Recorded): Promise<Snap> {
    const field = await Field.open(recorded, asked.field, asked.kind, {
      kind: "digest",
      digest: asked.digest,
    });
    if (field === undefined) {
      if (asked.unstarted === true) return { ...recorded.snap, behind: true };
      const first = { version: FIRST, seed: asked.digest };
      recorded.kept =
        (await new Own(recorded).kept(asked.field, asked.writer, first)) !== undefined;
      if (!recorded.kept) await recorded.own(asked.field, asked.writer);
      return { ...recorded.snap, behind: true };
    }
    const named = await recorded.name(asked.field, asked.writer);
    if (asked.digest !== field.control.digest) {
      await recorded.own(asked.field, asked.writer);
      return recorded.snap;
    }
    const own = named?.index ?? PENDING;
    const tie = writerTie(asked.writer);
    if (asked.whole === true) {
      await field.all();
      for (const row of await recorded.own(asked.field, asked.writer))
        for (const record of Records.decode(row.records, row.writer).records)
          await field.need(Records.folded(record), own);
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
