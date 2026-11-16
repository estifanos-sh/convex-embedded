/**
 * A push's check of its records on a field (build2.md §2, build5.md §2.5, §4.2, §4.3; wmint2.md
 * C10, C11): `S` is the stale head adopted per `adopt(control version, row value)`, the writer's own
 * unfolded rows and the call's earlier records. The handler runs at `render(S + edit)` in the
 * application; a record whose write is `render(S + ops)` is applied as authored, and any other is
 * replaced: logged as its ops and then a correction minted under `Author { writer: pusher, minter:
 * Deployment }` at the admission row's counter, at kept anchors. The deployment never takes a base
 * from the device (wbase.md §1): `S` is its own.
 */
import type { Exit } from "../../../../../docs/spec/fields/log.yaml";
import { EmbeddedInvariantError } from "../../lib/error";
import { Fold } from "../../sequence/chunk/fold";
import { Author, Runs } from "../../sequence/chunk/key";
import { type Op, Row } from "../../sequence/chunk/op";
import { Field, PENDING } from "./field";
import { type Logged, Records } from "./records";
import { Recorded, type Snap, Snapshot } from "./snapshot";
import type { Reads } from "./store";
import { type Pair, type Version, Versions } from "./version";

export interface Asked {
  readonly field: string;
  readonly writer: string;
  /** The digest of the row's value, as the application row holds it. */
  readonly digest: string;
  /** The call's records' ops on the field, each a chunk row. */
  readonly ops: readonly ArrayBuffer[];
}

/** How a record of the call stands after its check. */
export type Verdict =
  | { readonly kind: "applied"; readonly logged: Logged }
  | { readonly kind: "replaced"; readonly logged: Logged }
  | { readonly kind: "refused"; readonly code: string };

/** {@link Asked}'s documents, read on the check's stale snapshot. */
export class Check {
  /** The documents `S` reads: the control and head, the chunks and maps the own rows and the
   * call's ops reach (every chunk when the row is not the chunks'), the writer's dictionary entry
   * and its own unfolded rows, its markers and admission. A stale snapshot may predate the state
   * the device keyed against, as a settle's may predate its own job ({@link Exit}): the answer is
   * then `behind`, and the push reads `S` again in its transaction. */
  static async read(this: void, reads: Reads, asked: Asked): Promise<Snap> {
    const recorded = new Recorded(reads);
    await recorded.markers(asked.writer);
    await recorded.admission(asked.writer);
    const field = await Field.open(recorded, asked.field, true);
    if (field === undefined) return recorded.snap;
    const named = await recorded.name(asked.field, asked.writer);
    const own = named?.index ?? PENDING;
    if (asked.digest !== field.control.digest) await field.all();
    for (const row of await recorded.own(asked.field, asked.writer))
      for (const record of Records.decode(row.records).records)
        await field.need([...record.ops, ...(record.correction ?? [])], own);
    for (const bytes of asked.ops) {
      const ops = Row.decode(new Uint8Array(bytes)).ops;
      if (!(await field.knows(ops, own))) return { ...recorded.snap, behind: true };
      await field.need(ops, own);
    }
    return recorded.snap;
  }
}

/** The field's `S` on the push's side, from the check's documents, which each record of the call
 * moves on. */
export class Head {
  #counter: number;

  private constructor(
    readonly field: Field | undefined,
    readonly own: number,
    readonly writer: string,
    /** The deployment's counter for this writer, from its admission row (build5.md §4.2). */
    counter: number,
    private readonly snap: Snapshot,
    /** The row's value, which the chunks render as the control stands once adopted. */
    private readonly value: string,
  ) {
    this.#counter = counter;
  }

  get counter(): number {
    return this.#counter;
  }

  /** `S` before the call's first record: adopted, then the writer's own unfolded rows. */
  static async open(this: void, snap: Snap, asked: Asked, value: string): Promise<Head> {
    const reads = new Snapshot(snap);
    const admission = await reads.admission(asked.writer);
    const counter = admission?.deployed ?? 0;
    const field = await Field.open(reads, asked.field, false);
    if (field === undefined)
      return new Head(undefined, PENDING, asked.writer, counter, reads, value);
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
    return new Head(field, own, asked.writer, counter, reads, adopted);
  }

  /** The restored pair (build5.md §2.5): a call keyed against a row version the control moved
   * from, by a device whose control version is not the control's either. */
  restored(pair: Pair | undefined, entry: Version | undefined): boolean {
    const control = this.field?.control.version;
    if (pair === undefined || control === undefined) return false;
    return (
      Versions.equal(pair.row, entry) &&
      !Versions.equal(entry, control) &&
      !Versions.equal(pair.control, control)
    );
  }

  /** `render(S)`: the value with the chunks `S` moved rendered again, the rest as the row holds
   * it, so a check renders no chunk it did not read (T1). */
  render(): string {
    return this.field === undefined ? this.value : this.field.spliced(this.value);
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
    if (field === undefined) return undefined;
    await field.need(ops, this.own);
    const judged = field.judge(ops, this.own);
    if (judged.held) return "invariant";
    field.apply(ops, this.own, judged);
    return undefined;
  }

  /** The correction that takes `S + ops` to what the handler wrote, minted under the pusher's
   * deployment author from its counter, applied to `S` and spelled as the row logs it. */
  async correct(written: string): Promise<Op[]> {
    const field = this.field;
    if (field === undefined)
      throw new EmbeddedInvariantError("chunked: a correction on an unstarted field");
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
    const window = field.window(Math.max(0, prefix - 1), old.length - suffix + 1);
    if (window === undefined)
      throw new EmbeddedInvariantError("chunked: a correction past the chunks the check read");
    const part = now.slice(window.start, now.length - (old.length - window.end)).join("");
    const counter = { next: this.#counter };
    const ops = Fold.diff(
      "text",
      window.view,
      part,
      Author.deployment(this.own),
      counter,
      field.router,
    );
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
    return { kind: "replaced", logged: { counter, ops, correction } };
  }

  get reads(): Snapshot {
    return this.snap;
  }
}
