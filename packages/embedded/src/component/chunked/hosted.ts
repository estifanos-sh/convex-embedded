/**
 * A hosted (c) run's write of a chunked field (build3.md §6, build5.md §4.2, §8): `S` is the head
 * adopted per `adopt(control version, row value)` and the hosted writer's own unfolded rows, read
 * on a stale snapshot, which the run's handler read rendered ({@link Hosting.view}); the write is
 * `diff(render(S) → written)` under the field's hosted writer,
 * logged as one row past the `hosted:{field}` counter, and flagged hosted so the table pass finds
 * it, naming the control version it stood on where `S` adopted an outside write and logging the
 * adoption `S` derived past the window's log ({@link Adopted}).
 * A flip of a hosted record writes a log line, never a marker: no device holds it.
 */
import type { Value } from "convex/values";

import type { Adopted, Behind } from "../../../../../docs/spec/fields/log.yaml";
import { Author } from "../../sequence/chunk/key";
import type { Kind } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import type { Doc, Id } from "../server";
import { EmbeddedInvariantError } from "../../lib/error";
import { Adoptions } from "./adoptions";
import { Authors } from "./authors";
import { Field, PENDING } from "./field";
import { Records } from "./records";
import { Recorded } from "./recorded";
import { type Snap, Snapshot } from "./snapshot";
import { type Reads, type Store, stored } from "./store";
import { type Version, sameVersion, digest } from "./version";

export interface Hosted {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly kind: Kind;
  /** The row's value before the run's write. */
  readonly value: Value;
  /** The row's `embedded` entry for the field, read with `value`. */
  readonly entry?: Version;
  readonly written: Value;
  /** The hosted counter on the snapshot the handler read the field on, when it read it: `S` holds
   * only the own rows logged below it, the ones the handler read. */
  readonly seen?: number;
}

/** What a hosted run's handler reads of a field: the hosted counter on its snapshot, and the
 * render of `S` where the hosted writer has unfolded rows there, else none, the row's value
 * standing for it. */
export interface Viewed {
  readonly counter: number;
  readonly value?: Value;
}

export class Hosting {
  constructor(private readonly store: Store) {}

  /** `S`'s documents on a stale snapshot: the counter and every document {@link Hosting.write}'s
   * `S` reads for `value`, read by the one function it reads them with. A {@link Snapshot} answers
   * no read its recording did not make. */
  static async read(
    this: void,
    reads: Reads,
    field: string,
    kind: Kind,
    value: Value,
  ): Promise<Snap> {
    const recorded = new Recorded(reads);
    await recorded.hosted(field);
    await Hosting.#stand(recorded, field, kind, value);
    return recorded.snap;
  }

  /** {@link Viewed}, read on a stale snapshot: the hosted run's reads of the field answer its own
   * earlier runs' unfolded rows, as a device's view answers its own records. */
  static async view(
    this: void,
    reads: Reads,
    field: string,
    kind: Kind,
    value: Value,
  ): Promise<Viewed> {
    const counter = (await reads.hosted(field))?.counter ?? 0;
    if ((await reads.own(field, new Authors(field).hosted.hex)).length === 0) return { counter };
    const stood = await Hosting.#stand(reads, field, kind, value);
    return stood === undefined ? { counter } : { counter, value: await stood.field.render() };
  }

  /** `S` adopted per `value` with the hosted writer's own rows below `seen` applied, every
   * document read: none when the field is unstarted. */
  static async #stand(
    this: void,
    reads: Reads,
    field: string,
    kind: Kind,
    value: Value,
    seen = Number.POSITIVE_INFINITY,
  ): Promise<{ readonly field: Field; readonly own: number; readonly rows: number } | undefined> {
    const opened = await Field.open(reads, field, kind);
    if (opened === undefined) return undefined;
    const writer = new Authors(field).hosted.hex;
    const own = (await reads.name(field, writer))?.index ?? PENDING;
    await opened.adopted(value);
    let rows = 0;
    for (const row of await reads.own(field, writer)) {
      if (row.seq >= seen) continue;
      rows += 1;
      for (const record of Records.decode(row.records, row.writer).records) {
        const ops = Records.folded(record);
        await opened.need(ops, own);
        await opened.apply(ops, own, await opened.judge(ops, own));
      }
    }
    await opened.all();
    return { field: opened, own, rows };
  }

  /** The run's row; `unchanged` where it writes what `S` renders; or none, the row then written
   * plainly, its field unstarted. `snap` stands for `S` by {@link Behind}, and where the adoption
   * it derived meets another the window logged since, or none, the run reads `S` in its
   * transaction ({@link Adopted}). */
  async write(hosted: Hosted, snap?: Snap): Promise<Id<"chunkRows"> | "unchanged" | null> {
    const counter = await this.store.hosted(hosted.field);
    const stale = snap === undefined ? undefined : new Snapshot(snap);
    const trusted = stale !== undefined && (await Hosting.#trusts(stale, hosted, counter));
    for (const reads of trusted ? [stale, this.store] : [this.store]) {
      const stood = await Hosting.#stand(
        reads,
        hosted.field,
        hosted.kind,
        hosted.value,
        hosted.seen,
      );
      if (stood === undefined) return null;
      if (stood.rows === 0 && Values.equal(hosted.value, hosted.written)) return "unchanged";
      const { field, own } = stood;
      const hoster = new Authors(hosted.field).hosted;
      const writer = hoster.hex;
      const next = { next: counter?.counter ?? 0 };
      const ops = Field.spell(
        field.diff(hosted.written, Author.device(own), hoster.tie, next),
        own,
      );
      if (ops.length === 0) return "unchanged";
      if (!(await this.#log(field, hosted.rowId))) continue;
      const at = counter?.counter ?? 0;
      const moved = Math.max(next.next, at + 1);
      if (counter === null)
        await this.store.insert("chunkHosted", { field: hosted.field, counter: moved });
      else await this.store.patch("chunkHosted", counter._id, { counter: moved });
      return await this.store.insert("chunkRows", {
        field: hosted.field,
        rowId: hosted.rowId,
        ts: this.store.commit,
        seq: at,
        writer,
        records: stored(new Records([{ counter: at, ops }]).encode(writer)),
        hosted: hosted.table,
        ...(field.adopting
          ? {
              stood: field.control.version.counter,
              ...(field.chain.length > 1 ? { level: field.chain.length } : {}),
            }
          : {}),
      });
    }
    throw new EmbeddedInvariantError(
      "chunked: a hosted run's adoption unlogged in its transaction",
    );
  }

  /** {@link Adopted}: the adoption `field` derived past the window's log, logged; whether `field`'s
   * keys are the window's. */
  async #log(field: Field, rowId: string): Promise<boolean> {
    const fresh = field.fresh;
    if (fresh === undefined) return true;
    return await new Adoptions(this.store).log(
      { field: field.field, rowId },
      field.control.version.counter,
      field.chain.length - 1,
      { index: fresh.index, writer: fresh.writer.hex, digest: fresh.digest, value: fresh.value },
    );
  }

  static async #trusts(
    stale: Snapshot,
    hosted: Hosted,
    counter: Doc<"chunkHosted"> | null,
  ): Promise<boolean> {
    if (((await stale.hosted(hosted.field))?.counter ?? 0) !== (counter?.counter ?? 0))
      return false;
    const control = await stale.head(hosted.field);
    if (control === null) return hosted.entry === undefined;
    return digest(hosted.value) === control.digest || sameVersion(hosted.entry, control.row);
  }
}
