/**
 * A push's check of its records on a field (build2.md §2, build5.md §2.5, §4.2, §4.3; wmint2.md
 * C10, C11): `S` is the stale head adopted per `adopt(control version, row value)`, the writer's own
 * unfolded rows and the call's earlier records. The handler runs at `render(S + edit)` in the
 * application; a record whose write is `render(S + ops)` is applied as authored, and any other is
 * replaced: logged as its ops and then a correction minted under `Author { writer: pusher, minter:
 * Deployment }` at the admission row's counter, at kept anchors. The deployment never takes a base
 * from the device (wbase.md §1): `S` is its own.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Fold } from "../../sequence/chunk/fold";
import { Author, Runs } from "../../sequence/chunk/key";
import type { Op } from "../../sequence/chunk/op";
import type { Asked } from "./check";
import { Field, PENDING } from "./field";
import type { Further } from "./further";
import { type Logged, Records } from "./records";
import { type Snap, Snapshot } from "./snapshot";
import { type Pair, type Version, sameVersion } from "./version";

/** How a record of the call stands after its check. */
export type Verdict =
  | { readonly kind: "applied"; readonly logged: Logged }
  | { readonly kind: "replaced"; readonly logged: Logged }
  | { readonly kind: "refused"; readonly code: string }
  /** The correction needs chunks no snapshot at `S`'s control version answered: the push reads
   * `S` again whole and judges the call again. */
  | { readonly kind: "unread" };

/** The field's `S` on the push's side, from the check's documents, which each record of the call
 * moves on. */
export class Head {
  #counter: number;

  private constructor(
    readonly field: Field,
    /** Whether a fold started the field: an unstarted one stands at its first state. */
    private readonly started: boolean,
    readonly own: number,
    readonly writer: string,
    /** The deployment's counter for this writer, from its admission row (build5.md §4.2). */
    counter: number,
    private readonly snap: Snapshot,
    /** The row's value, which the chunks render as the control stands once adopted. */
    private readonly value: string,
    private readonly further: Further | undefined,
  ) {
    this.#counter = counter;
  }

  get counter(): number {
    return this.#counter;
  }

  /** `S` before the call's first record: adopted, then the writer's own unfolded rows. */
  static async open(
    this: void,
    snap: Snap,
    asked: Asked,
    value: string,
    further?: Further,
  ): Promise<Head> {
    const reads = new Snapshot(snap);
    const admission = await reads.admission(asked.writer);
    const counter = admission?.deployed ?? 0;
    const stored = await Field.open(reads, asked.field, false);
    const place = { field: asked.field, table: "", rowId: "", name: "" };
    const field = stored ?? Field.seeded(reads, place, value);
    const named = await reads.name(asked.field, asked.writer);
    const own = named?.index ?? PENDING;
    const adopted = (await field.adopted(value)).length > 0 ? await field.render() : value;
    for (const row of await reads.own(asked.field, asked.writer)) {
      const through = field.control.cursor.through;
      const first = row.ts === field.control.cursor.ts && row.seq === field.control.cursor.seq + 1;
      for (const record of Records.decode(row.records).records) {
        if (first && through !== undefined && record.counter <= through) continue;
        const ops = [...record.ops, ...(record.correction ?? [])];
        await field.need(ops, own);
        field.apply(ops, own, field.judge(ops, own));
      }
    }
    return new Head(
      field,
      stored !== undefined,
      own,
      asked.writer,
      counter,
      reads,
      adopted,
      further,
    );
  }

  /** The restored pair (build5.md §2.5): a call keyed against a row version the control moved
   * from, by a device whose control version is not the control's either. */
  restored(pair: Pair | undefined, entry: Version | undefined): boolean {
    const control = this.field.control.version;
    if (pair === undefined || !this.started) return false;
    return (
      sameVersion(pair.row, entry) &&
      !sameVersion(entry, control) &&
      !sameVersion(pair.control, control)
    );
  }

  /** `render(S)`: the value with the chunks `S` moved rendered again, the rest as the row holds
   * it, so a check renders no chunk it did not read (T1). */
  render(): string {
    return this.field.spliced(this.value);
  }

  /** A record's ops checked and applied to `S`: an insert any author but the pusher's device
   * minted (C11), or at a key `S` holds (build5.md §4.3), refuses it `EMBEDDED_INVARIANT`. */
  async admit(ops: readonly Op[]): Promise<"invariant" | undefined> {
    for (const op of ops)
      if (op.kind === "insert")
        for (const span of op.spans) {
          const author = Runs.author(span.run);
          if (author === undefined || author.order(Author.device("own")) !== 0) return "invariant";
        }
    const field = this.field;
    await field.need(ops, this.own);
    const judged = field.judge(ops, this.own);
    if (judged.held) return "invariant";
    field.apply(ops, this.own, judged);
    return undefined;
  }

  /** The correction that takes `S + ops` to what the handler wrote, minted under the pusher's
   * deployment author from its counter, applied to `S` and spelled as the row logs it: none when
   * the chunks it spans are neither read nor answered at `S`'s control version. */
  async correct(written: string): Promise<Op[] | undefined> {
    const field = this.field;
    const old = Array.from(this.render());
    const now = Array.from(written);
    let prefix = 0;
    while (prefix < old.length && prefix < now.length && old[prefix] === now[prefix]) prefix += 1;
    let suffix = 0;
    while (
      suffix < Math.min(old.length, now.length) - prefix &&
      old[old.length - 1 - suffix] === now[now.length - 1 - suffix]
    )
      suffix += 1;
    const from = Math.max(0, prefix - 1);
    const to = old.length - suffix + 1;
    const unread = await field.gather(field.unread(from, to));
    if (unread.length > 0) {
      const docs = await this.further?.bodies(field.field, unread, field.control.version);
      if (docs === undefined) return undefined;
      for (const doc of docs) field.hold(doc);
    }
    const window = field.window(from, to);
    if (window === undefined)
      throw new EmbeddedInvariantError("chunked: a correction's chunks unanswered");
    const part = now.slice(window.start, now.length - (old.length - window.end)).join("");
    const counter = { next: this.#counter };
    const ops = Fold.diff(
      { kind: "text" },
      Fold.alone(field.router, window.chunks),
      part,
      Author.deployment(this.own),
      counter,
      0,
    ).flatMap((edited) => edited.ops);
    this.#counter = counter.next;
    for (const op of ops) {
      await field.need([op], this.own);
      field.step(op, this.own);
    }
    return Field.spell(ops, this.own);
  }

  /** A record judged: refused, applied, or replaced by its correction. */
  async verdict(
    counter: number,
    ops: readonly Op[],
    written: (argument: string) => string,
  ): Promise<Verdict> {
    if ((await this.admit(ops)) !== undefined)
      return { kind: "refused", code: "EMBEDDED_INVARIANT" };
    const expected = this.render();
    const wrote = written(expected);
    if (wrote === expected) return { kind: "applied", logged: { counter, ops } };
    const correction = await this.correct(wrote);
    if (correction === undefined) return { kind: "unread" };
    return { kind: "replaced", logged: { counter, ops, correction } };
  }

  get reads(): Snapshot {
    return this.snap;
  }
}
