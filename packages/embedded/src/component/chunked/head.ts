/**
 * A push's check of its records on a field (build2.md §2, build5.md §2.5, §4.2, §4.3; wmint2.md
 * C10, C11): `S` is the stale head opened on the row's value ({@link Reseeded}), the writer's own
 * unfolded rows and the call's earlier records. The handler runs at `render(S + edit)` in the
 * application; a record whose write is `render(S + ops)` is applied as authored, and any other is
 * replaced: logged as its ops and then a correction minted under `Author { writer: pusher, minter:
 * Deployment }` at the admission row's counter, at kept anchors. The deployment never takes a base
 * from the device (wbase.md §1): `S` is its own.
 */
import type { Value } from "convex/values";

import { type Edited, Fold } from "../../sequence/chunk/fold";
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
import { FIRST, type Pair, type Version, sameVersion, unseeded } from "./version";
import type { Born, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Respelled } from "../../../../../docs/spec/fields/lineage.yaml";
import type {
  Applied,
  Raw,
  Rekeyed,
  Reseeded,
  Unlanded,
} from "../../../../../docs/spec/fields/log.yaml";

/** How a record of the call stands after its check. */
export type Verdict =
  | { readonly kind: "applied"; readonly logged: Logged }
  | { readonly kind: "replaced"; readonly logged: Logged }
  | { readonly kind: "refused"; readonly code: string };

/** The field's `S` on the push's side, from the check's documents, which each record of the call
 * moves on. */
export class Head {
  #counter: number;
  /** The pusher's tie, derived from its writer: a row spells none for its own places. */
  readonly tie: Tie;

  private constructor(
    readonly field: Field,
    /** Whether a fold started the field: an unstarted one stands at its first state. */
    readonly started: boolean,
    readonly own: number,
    readonly writer: string,
    /** The deployment's counter for this writer, from its admission row (build5.md §4.2). */
    counter: number,
    private readonly snap: Snapshot,
    /** The row's value, which the chunks render as the control stands once adopted. */
    private readonly value: Value,
    /** The writer's dictionary index and the version of the control it was read beside, where
     * the dictionary indexes the writer, which a hold takes unread at that version: never
     * {@link FIRST}, which every control a fold starts idle stands at again after a collection, so
     * only a version a fold issued identifies the dictionary it was read in. */
    readonly indexed?: { readonly index: number; readonly version: Version },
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
   * `kept`, a state the call kept of it ({@link Applied}), standing as that left it. Every read
   * past the check's reads `further`'s documents at `S`'s control version, or rolls the call back
   * whole ({@link Snapshot}). An
   * unstarted field stands at its first state, its adoption finished under the bound as the fold
   * that starts it finishes it, the state a device seeding it keys against ({@link Born}). A
   * writer the field's dictionary does not index is judged at `PENDING`; on a field born in the
   * call ({@link Asked.born}), which no dictionary will hold, at one past the index its first
   * state adopts the row's value under, so the bare row's `_id`s name an index its start reserves
   * and every writer after it passes ({@link Born}). */
  static async open(
    this: void,
    snap: Snap,
    asked: Asked,
    kind: Kind,
    value: Value,
    further?: Further,
    kept?: Pick<Kept, "docs" | "bytes">,
  ): Promise<Head> {
    const reads = new Snapshot(snap, further);
    const admission = await reads.admission(asked.writer);
    const counter = admission?.deployed ?? 0;
    const stored = await Field.open(reads, asked.field, kind, {
      kind: "value",
      value,
      digest: asked.digest,
    });
    const version = stored?.control.version;
    const place = { field: asked.field, table: "", rowId: "", name: "" };
    const field =
      stored ?? Field.seeded(reads, Field.first(place, kind, value, asked.digest), kind, value);
    field.digest(value, asked.digest);
    const named = await reads.name(asked.field, asked.writer);
    const own = named?.index ?? (asked.born === true ? Fold.reserve(kind, value) + 1 : PENDING);
    let adopted = value;
    if (kept !== undefined && field.first === undefined) {
      await field.stand(kept);
    } else {
      await field.adopted(value);
      if (field.first !== undefined && field.adopting) {
        await field.lay();
        adopted = await field.render();
      }
      const held = reads.kept ? (await reads.newest(asked.field, asked.writer))?.kept : undefined;
      if (reads.kept && held === undefined)
        throw new EmbeddedInvariantError("chunked: a kept state its check read unheld");
      await new Own(reads).apply(field, asked.writer, own, held);
    }
    return new Head(
      field,
      stored !== undefined,
      own,
      asked.writer,
      counter,
      reads,
      adopted,
      version === undefined || named === null || sameVersion(version, FIRST)
        ? undefined
        : { index: named.index, version },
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

  /** A call keyed against its seed of a value the field's first state is not the seed of, a plain
   * write having replaced it before the field started ({@link Unlanded}). */
  moved(pair: Pair | undefined): boolean {
    return (
      pair?.control === undefined &&
      pair?.seed !== undefined &&
      pair.seed !== this.field.control.seed
    );
  }

  /** {@link Reseeded}, {@link Rekeyed} */
  replaced(pair: Pair | undefined): boolean {
    return unseeded(pair?.control, this.field.control.seeded);
  }

  /** {@link Rekeyed} */
  ahead(pair: Pair | undefined): boolean {
    return pair?.control !== undefined && pair.control.counter > this.field.control.version.counter;
  }

  /** `render(S)`: the value with the chunks `S` moved rendered again, the rest as the row holds
   * it, so a check renders no chunk it did not read (T1). */
  async render(): Promise<Value> {
    return await this.field.spliced(this.value);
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
   * deployment author from its counter, applied to `S` and spelled as the row logs it. */
  async correct(written: Value): Promise<Edited[]> {
    const field = this.field;
    const counter = { next: this.#counter };
    const author = Author.deployment(this.own);
    const edits = await field.correction(this.value, written, author, this.tie, counter);
    this.#counter = counter.next;
    const refused = await field.apply(edits, this.own, await field.judge(edits, this.own));
    if (refused !== undefined) throw refused;
    return Field.spell(edits, this.own);
  }

  /** {@link Respelled}: the correction that takes `S + ops` to `written`, the same value naming
   * rows by their hosted ids, through `beside`, where each list item it respells stands just
   * before the one it replaces: so the item it puts keys before that one's key, and what a later
   * record places after the minted item stays after it. */
  async respell(beside: Value, written: Value): Promise<Edited[]> {
    const put = await this.correct(beside);
    const dropped = await this.correct(written);
    const out = new Map<string, Edited>();
    for (const { address, ops } of [...put, ...dropped]) {
      const at = address.join("\u0000");
      const held = out.get(at);
      out.set(at, held === undefined ? { address, ops } : { address, ops: [...held.ops, ...ops] });
    }
    return [...out.values()];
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
    const wrote = written(expected);
    if (Values.equal(wrote, expected)) return { kind: "applied", logged: { counter, ops } };
    const correction = await this.correct(wrote);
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
