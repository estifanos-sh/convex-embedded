/**
 * A hosted (c) run's write of a chunked field (build3.md §6, build5.md §4.2, §8): `S` is the head
 * adopted per `adopt(control version, row value)` and the hosted writer's own unfolded rows, read
 * on a stale snapshot, which the run's handler read rendered ({@link Hosting.view}); the write is
 * `diff(render(S) → written)` under the field's hosted writer, one row past the
 * `hosted:{field}` counter, folded in the run's transaction or, where that fold does not take it,
 * logged and flagged hosted so the table pass finds it, naming the control version it stood on
 * where `S` adopted an outside write and logging the adoption `S` derived past the window's log
 * ({@link Adopted}).
 * A flip of a hosted record writes a log line, never a marker: no device holds it.
 */
import type { Value } from "convex/values";

import type {
  Adopted,
  Behind,
  Cursor,
  Hosted as HostedLaw,
} from "../../../../../docs/spec/fields/log.yaml";
import { Author } from "../../sequence/chunk/key";
import type { Kind } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import type { Doc, Id } from "../server";
import { EmbeddedInvariantError } from "../../lib/error";
import { Adoptions } from "./adoptions";
import { Authors } from "./authors";
import { Field, PENDING } from "./field";
import type { Owned } from "./fold";
import { Records } from "./records";
import { Recorded } from "./recorded";
import { type Snap, Snapshot } from "./snapshot";
import { type Reads, type Store, stored } from "./store";
import { type Version, sameVersion, digest } from "./version";

/** {@link Cursor}: a hosted row's key below every record's, as `sequenced/writing.ts` keys one. */
const HOSTED = Number.MIN_SAFE_INTEGER;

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

/** A hosted run's row, compiled and not yet logged: on a field not started, on its first state,
 * its seed that state's; on a started one, naming the control version its view stood on where
 * that view adopted ({@link Adopted}). */
export interface Unlogged {
  /** Its key in its transaction ({@link Cursor}): below every record's, rising with the hosted
   * counter, as a field-log hosted row keys, or in a push the counter of the record whose run
   * wrote it plus one, so it keys among the call's rows. */
  readonly seq: number;
  readonly row: Owned;
  readonly stood?: number;
  readonly level?: number;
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

  /** Whether the hosted writer holds a row of `field` no fold folded: the row's value then lags
   * the hosted runs' writes. That range read fences a row logged past it, and the read of the
   * field's control beside it a fold of the field past it (docs/spec/fields/hosted.yaml, Unnamed). */
  static async unfolded(this: void, reads: Reads, field: string): Promise<boolean> {
    await reads.head(field);
    return (await reads.status(field, new Authors(field).hosted.hex)) !== null;
  }

  /** {@link Viewed}, read on a stale snapshot: the hosted run's reads of the field answer its own
   * earlier runs' unfolded rows, as a device's view answers its own records; a field not started
   * that holds items answers its first state, so the run's write names each item's `_id` as a
   * device's does ({@link HostedLaw}). */
  static async view(
    this: void,
    reads: Reads,
    field: string,
    kind: Kind,
    value: Value,
  ): Promise<Viewed> {
    const counter = (await reads.hosted(field))?.counter ?? 0;
    if (
      (await reads.own(field, new Authors(field).hosted.hex)).length === 0 &&
      (kind.kind === "text" || (await reads.head(field)) !== null)
    )
      return { counter };
    const stood = await Hosting.#stand(reads, field, kind, value);
    return stood.rows === 0 && stood.started
      ? { counter }
      : { counter, value: await stood.field.render() };
  }

  /** `S` adopted per `value` with the hosted writer's own rows below `seen` applied, every
   * document read; a field not started stands at the first state of `value`, as a push's check
   * opens it, its own rows those logged on that seed, which the fold that starts it folds
   * ({@link HostedLaw}). */
  static async #stand(
    this: void,
    reads: Reads,
    field: string,
    kind: Kind,
    value: Value,
    seen = Number.POSITIVE_INFINITY,
  ): Promise<{
    readonly field: Field;
    readonly started: boolean;
    readonly own: number;
    readonly rows: number;
  }> {
    const stored = await Field.open(reads, field, kind);
    const place = { field, table: "", rowId: "", name: "" };
    const seed = digest(value);
    const opened =
      stored ?? Field.seeded(reads, Field.first(place, kind, value, seed), kind, value);
    const writer = new Authors(field).hosted.hex;
    const own = (await reads.name(field, writer))?.index ?? PENDING;
    if ((await opened.adopted(value)).length > 0 && stored === undefined)
      await opened.finish(opened.control.version.counter + 1);
    let rows = 0;
    for (const row of await reads.own(field, writer)) {
      const decoded = Records.decode(row.records, row.writer);
      if (decoded.last >= seen || (stored === undefined && row.seed !== seed)) continue;
      rows += 1;
      for (const record of decoded.records) {
        const ops = Records.folded(record);
        await opened.need(ops, own);
        await opened.apply(ops, own, await opened.judge(ops, own));
      }
    }
    await opened.all();
    return { field: opened, started: stored !== undefined, own, rows };
  }

  /** The run's row, answered unlogged for the fold of its field to fold in the run's
   * transaction ({@link HostedLaw}); `unchanged` where it writes what `S` renders. On a field not
   * started it is compiled on the first state of what the row held before the handler wrote, that
   * value's digest its seed, as a device's record on it is. `snap` stands for `S` by
   * {@link Behind}, and where the adoption it derived meets another the window logged since, or
   * none, the run reads `S` in its transaction ({@link Adopted}). */
  async write(hosted: Hosted, snap?: Snap): Promise<"unchanged" | Unlogged> {
    const counter = await this.store.hosted(hosted.field);
    const stale = snap === undefined ? undefined : new Snapshot(snap);
    const trusted = stale !== undefined && (await this.#trusts(stale, hosted, counter));
    for (const reads of trusted ? [stale, this.store] : [this.store]) {
      const stood = await Hosting.#stand(
        reads,
        hosted.field,
        hosted.kind,
        hosted.value,
        hosted.seen,
      );
      if (stood.rows === 0 && Values.equal(hosted.value, hosted.written)) return "unchanged";
      const { field, own, started } = stood;
      const hoster = new Authors(hosted.field).hosted;
      const writer = hoster.hex;
      const next = { next: counter?.counter ?? 0 };
      const ops = Field.spell(
        field.diff(hosted.written, Author.device(own), hoster.tie, next),
        own,
      );
      if (ops.length === 0) return "unchanged";
      if (started && !(await this.#log(field, hosted.rowId))) continue;
      const at = counter?.counter ?? 0;
      const moved = Math.max(next.next, at + 1);
      if (counter === null)
        await this.store.insert("chunkHosted", { field: hosted.field, counter: moved });
      else await this.store.patch("chunkHosted", counter._id, { counter: moved });
      const records = stored(new Records([{ counter: at, ops }]).encode(writer));
      if (!started) return { seq: HOSTED + at, row: { writer, records, seed: field.control.seed } };
      return {
        seq: HOSTED + at,
        row: { writer, records },
        ...(field.adopting
          ? {
              stood: field.control.version.counter,
              ...(field.chain.length > 1 ? { level: field.chain.length } : {}),
            }
          : {}),
      };
    }
    throw new EmbeddedInvariantError(
      "chunked: a hosted run's adoption unlogged in its transaction",
    );
  }

  /** `unlogged`'s row logged, where no fold in the run's transaction folded it: the settle the run
   * wakes folds it, starting a field not started from the row's value ({@link HostedLaw}). */
  async log(hosted: Hosted, unlogged: Unlogged): Promise<Id<"chunkRows">> {
    const { seq, row, stood, level } = unlogged;
    return await this.store.insert("chunkRows", {
      field: hosted.field,
      rowId: hosted.rowId,
      name: hosted.name,
      ts: this.store.commit,
      seq,
      ...row,
      hosted: hosted.table,
      ...(stood === undefined ? {} : { stood }),
      ...(level === undefined ? {} : { level }),
    });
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

  /** Whether `stale` stands for `S`: a field it holds not started is one the transaction holds not
   * started, which a push's hold may have started since ({@link HostedLaw}). */
  async #trusts(
    stale: Snapshot,
    hosted: Hosted,
    counter: Doc<"chunkHosted"> | null,
  ): Promise<boolean> {
    if (((await stale.hosted(hosted.field))?.counter ?? 0) !== (counter?.counter ?? 0))
      return false;
    const control = await stale.head(hosted.field);
    if (control === null)
      return hosted.entry === undefined && (await this.store.head(hosted.field)) === null;
    return digest(hosted.value) === control.digest || sameVersion(hosted.entry, control.row);
  }
}
