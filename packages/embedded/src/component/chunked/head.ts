/**
 * A push's check of its records on a field (build2.md §2, build5.md §2.5, §4.2, §4.3; wmint2.md
 * C10, C11): `S` is the stale head adopted per `adopt(control version, row value)`, the writer's own
 * unfolded rows and the call's earlier records. The handler runs at `render(S + edit)` in the
 * application; a record whose write is `render(S + ops)` is applied as authored, and any other is
 * replaced: logged as its ops and then a correction minted under `Author { writer: pusher, minter:
 * Deployment }` at the admission row's counter, at kept anchors. The deployment never takes a base
 * from the device (wbase.md §1): `S` is its own.
 */
import { ConvexError, type Value } from "convex/values";

import type { Edited } from "../../sequence/chunk/fold";
import { Author, Runs } from "../../sequence/chunk/key";
import type { Kind } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import { EmbeddedInvariantError } from "../../lib/error";
import { Hex } from "../../lib/digest";
import { LIMITS } from "../../lib/limits";
import { Admit, type Check } from "./admit";
import type { Kept } from "./applied";
import type { Asked } from "./check";
import { Field, PENDING } from "./field";
import type { Further } from "./further";
import { Own } from "./own";
import { type Logged, writerTie } from "./records";
import type { Tie } from "../../sequence/chunk/tie";
import { type Snap, Snapshot } from "./snapshot";
import { type Pair, type Version, sameVersion } from "./version";
import type { Born, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Applied, Raw } from "../../../../../docs/spec/fields/log.yaml";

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
  /** The pusher's tie, derived from its writer: a row spells none for its own places. */
  readonly tie: Tie;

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
    private readonly value: Value,
    private readonly further: Further | undefined,
  ) {
    this.#counter = counter;
    this.tie = writerTie(writer);
  }

  get counter(): number {
    return this.#counter;
  }

  /** A head opened again in one call mints past the keys the call's earlier heads minted, which
   * its admission row does not hold until the call ends. */
  carry(counter: number): void {
    this.#counter = Math.max(this.#counter, counter);
  }

  /** `S` before the call's first record: adopted, then the writer's own unfolded rows; or, given
   * `kept`, a state the call kept of it ({@link Applied}), standing as that left it, rolled back
   * whole when a document it moved is neither read nor answered at `S`'s control version. An
   * unstarted field stands at its first state, its adoption finished under the bound as the fold
   * that starts it finishes it, the state a device seeding it keys against ({@link Born}). */
  static async open(
    this: void,
    snap: Snap,
    asked: Asked,
    kind: Kind,
    value: Value,
    further?: Further,
    kept?: Pick<Kept, "docs" | "bytes">,
  ): Promise<Head> {
    const reads = new Snapshot(snap);
    const admission = await reads.admission(asked.writer);
    const counter = admission?.deployed ?? 0;
    const stored = await Field.open(reads, asked.field, kind);
    const place = { field: asked.field, table: "", rowId: "", name: "" };
    const field = stored ?? Field.seeded(reads, place, kind, value);
    const named = await reads.name(asked.field, asked.writer);
    const own = named?.index ?? PENDING;
    let adopted = value;
    if (kept !== undefined) {
      if (!(await field.stand(kept, further))) throw new ConvexError({ embeddedUnread: true });
    } else {
      if ((await field.adopted(value)).length > 0) {
        if (stored === undefined) await field.finish(field.control.version.counter + 1);
        adopted = await field.render();
      }
      const held = reads.kept ? await reads.applied(asked.field, asked.writer) : null;
      if (reads.kept && held === null)
        throw new EmbeddedInvariantError("chunked: a kept state its check read unheld");
      await new Own(reads).apply(field, asked.writer, own, held ?? undefined);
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

  /** The restored pair (build5.md §2.5): a call keyed against a row version other than the one
   * the control last wrote into the row, by a device whose control version is not the control's
   * either ({@link Versioned}). */
  restored(pair: Pair | undefined, entry: Version | undefined): boolean {
    const { version, row } = this.field.control;
    if (pair === undefined || !this.started) return false;
    return (
      sameVersion(pair.row, entry) &&
      !sameVersion(entry, row) &&
      !sameVersion(pair.control, version)
    );
  }

  /** `render(S)`: the value with the chunks `S` moved rendered again, the rest as the row holds
   * it, so a check renders no chunk it did not read (T1); none when a chunk it needs is neither
   * read nor answered at `S`'s control version. */
  async render(): Promise<Value | undefined> {
    return await this.field.spliced(this.value, this.further);
  }

  /** Whether every chunk `edits` reach is read, past the snapshot's own at `S`'s control version:
   * a correction earlier in the call moves what a later record's ops reach. */
  async reached(edits: readonly Edited[]): Promise<boolean> {
    return await this.field.need(edits, this.own, this.further);
  }

  /** A record's ops checked and applied to `S`, as the {@link Check} that decides it: a char,
   * item or node any author but the pusher's device minted (C11), a place under a writer's index
   * whose tie is not that writer's or whose index the dictionary does not give, a tie another
   * writer's holds ({@link Field.tied}), or at a key `S` holds (build5.md §4.3), each an invariant;
   * one its fold refuses (a tree past its depth), with that refusal's code; and every record on a
   * field whose row holds a value its kind does not take, `raw` ({@link Raw}). */
  async admit(edits: readonly Edited[]): Promise<Check> {
    if (this.field.raw) return { kind: "raw" };
    const own = Author.device(this.own);
    for (const edited of edits)
      for (const op of edited.ops) {
        if (op.kind !== "insert" && op.kind !== "put" && op.kind !== "nest") continue;
        for (const span of op.spans) {
          const author = Runs.author(span.run);
          if (author?.resolved([this.own]).order(own) !== 0)
            return { kind: "span", said: `${op.kind} span by ${Head.#named(author)}` };
        }
        if (op.kind !== "insert")
          for (const item of op.items)
            if (item.id.author.resolved([this.own]).order(own) !== 0)
              return { kind: "item", said: `${op.kind} item by ${Head.#named(item.id.author)}` };
      }
    const field = this.field;
    await field.need(edits, this.own);
    const tied = await field.tied(edits, this.own, this.tie);
    switch (tied.kind) {
      case "untied":
        return {
          kind: "untied",
          said: `index ${tied.index} spells tie ${Head.#tie(tied.spelled)}, held ${Head.#tie(tied.held)}, own ${Head.#tie(this.tie)}`,
        };
      case "crowded":
      case "unnamed":
        return { kind: tied.kind };
      case "tied":
        break;
      default:
        return tied;
    }
    const judged = await field.judge(edits, this.own);
    if (judged.held) return { kind: "held" };
    const refused = await field.apply(edits, this.own, judged);
    return refused === undefined ? { kind: "taken" } : { kind: "fold", code: Head.#code(refused) };
  }

  /** Which of {@link admit}'s cases refused: an invariant's names it, on which kind of field, for
   * which pusher's index. */
  reason(check: Check): string {
    switch (check.kind) {
      case "raw":
      case "fold":
      case "taken":
        return check.kind;
      case "span":
      case "item":
      case "untied":
        return this.#invariant(check.said);
      case "crowded":
      case "unnamed":
        return this.#invariant(check.kind);
      case "held":
        return this.#invariant("held key");
      default:
        return check;
    }
  }

  #invariant(reason: string): string {
    const { field } = this;
    const state = `${this.started ? "started" : "unstarted"}${field.adopting ? " adopting" : ""}`;
    return `${reason} (${field.kind.kind}, own ${this.own}, ${field.control.writers} writers, ${state})`;
  }

  static #tie(this: void, tie: Tie): string {
    return Hex.encode(tie.encode()).slice(0, 8);
  }

  static #named(this: void, author: Author | undefined): string {
    if (author === undefined) return "no author";
    const who = typeof author.who === "number" ? `${author.who}` : `name ${author.who.named}`;
    return `${who}/${author.minter}`;
  }

  static #code(refused: Error): string {
    return "code" in refused && typeof refused.code === "string"
      ? refused.code
      : "EMBEDDED_INVARIANT";
  }

  /** The correction that takes `S + ops` to what the handler wrote, minted under the pusher's
   * deployment author from its counter, applied to `S` and spelled as the row logs it: none when
   * the chunks it spans are neither read nor answered at `S`'s control version. */
  async correct(written: Value): Promise<Edited[] | undefined> {
    const field = this.field;
    const counter = { next: this.#counter };
    const author = Author.deployment(this.own);
    const edits = await field.correction(
      this.value,
      written,
      author,
      this.tie,
      counter,
      this.further,
    );
    if (edits === undefined) return undefined;
    this.#counter = counter.next;
    const refused = await field.apply(edits, this.own, await field.judge(edits, this.own));
    if (refused !== undefined) throw refused;
    return Field.spell(edits, this.own);
  }

  /** A record judged: refused, applied, or replaced by its correction. */
  async verdict(
    counter: number,
    ops: readonly Edited[],
    written: (argument: Value) => Value,
  ): Promise<Verdict> {
    const code = Admit.refusal(await this.admit(ops));
    if (code !== undefined) return { kind: "refused", code };
    const expected = await this.render();
    if (expected === undefined) return { kind: "unread" };
    const wrote = written(expected);
    if (Values.equal(wrote, expected)) return { kind: "applied", logged: { counter, ops } };
    const correction = await this.correct(wrote);
    if (correction === undefined) return { kind: "unread" };
    return { kind: "replaced", logged: { counter, ops, correction } };
  }

  get reads(): Snapshot {
    return this.snap;
  }

  /** What the call's log keeps of the writer's `S` once its records applied ({@link Applied}):
   * none once an outside write's adoption moved it or left its row's value raw ({@link Raw}), or
   * when its documents pass half a document. */
  get kept(): Kept | undefined {
    const field = this.field;
    if (field.adopting || field.raw) return undefined;
    const docs = field.moved;
    let bytes = 0;
    for (const doc of docs) bytes += doc.bytes.byteLength;
    if (bytes > LIMITS.documentBytes / 2) return undefined;
    const { version, seed } = field.control;
    return { version, seed, bytes: field.bytes, docs };
  }
}
