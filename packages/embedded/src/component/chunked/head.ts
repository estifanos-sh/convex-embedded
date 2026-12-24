/** {@link Reseeded} */
import type { Value } from "convex/values";

import { type Edited, Fold } from "../../sequence/chunk/fold";
import { runAuthor } from "../../sequence/chunk/key";
import { Author } from "../../sequence/chunk/author";
import type { Kind } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import { EmbeddedInvariantError } from "../../lib/error";
import { Hex } from "../../lib/digest";
import { LIMITS } from "../../lib/limits";
import { Admit, type Check } from "./admit";
import type { Kept } from "./applied";
import type { Asked } from "./check";
import { Dictionary, type Entry } from "./dictionary";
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
  Flipped,
  Hold,
  Raw,
  Reseeded,
  Settled,
  Resolved,
  Outrun,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";

export type Verdict =
  | { readonly kind: "applied"; readonly logged: Logged }
  | { readonly kind: "replaced"; readonly logged: Logged }
  | { readonly kind: "refused"; readonly code: string };

export class Head {
  #counter: number;
  readonly tie: Tie;

  private constructor(
    readonly field: Field,
    readonly started: boolean,
    readonly own: number,
    readonly writer: string,
    counter: number,
    private readonly snap: Snapshot,
    private readonly value: Value,
    /** {@link Settled} */
    readonly indexed?: Entry & { readonly version: Version },
  ) {
    this.#counter = counter;
    this.tie = writerTie(writer);
  }

  get counter(): number {
    return this.#counter;
  }

  carry(counter: number): void {
    this.#counter = Math.max(this.#counter, counter);
  }

  /** {@link Hold} {@link Born} {@link Indexed} */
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
    const named = await new Dictionary(reads, asked.field, stored?.control ?? null).read(
      asked.writer,
    );
    const own =
      named?.index ??
      (asked.born === true
        ? Math.max(Fold.reserve(kind, value) + 1, await reads.floor())
        : PENDING);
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
      version === undefined || named === undefined || sameVersion(version, FIRST)
        ? undefined
        : { ...named, version },
    );
  }

  /** {@link Versioned} */
  restored(pair: Pair | undefined, entry: Version | undefined): boolean {
    const { version, row } = this.field.control;
    if (pair === undefined || !this.started) return false;
    return (
      sameVersion(pair.row, entry) &&
      !sameVersion(entry, row) &&
      !sameVersion(pair.control, version)
    );
  }

  /** {@link Resolved}, {@link Outrun} */
  moved(pair: Pair | undefined): boolean {
    return (
      pair?.control === undefined &&
      pair?.seed !== undefined &&
      pair.seed !== this.field.control.seed
    );
  }

  /** {@link Reseeded}, {@link Flipped} */
  replaced(pair: Pair | undefined): boolean {
    return unseeded(pair?.control, this.field.control.seeded);
  }

  /** {@link Flipped} */
  ahead(pair: Pair | undefined): boolean {
    return pair?.control !== undefined && pair.control.counter > this.field.control.version.counter;
  }

  async render(): Promise<Value> {
    return await this.field.spliced(this.value);
  }

  /** {@link Raw} */
  async admit(edits: readonly Edited[]): Promise<Check> {
    if (this.field.raw) return { kind: "raw" };
    const own = Author.device(this.own);
    for (const edited of edits)
      for (const op of edited.ops) {
        if (op.kind !== "insert" && op.kind !== "put" && op.kind !== "nest") continue;
        for (const span of op.spans) {
          const author = runAuthor(span.run);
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

  /** {@link Respelled} */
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

  async verdict(
    { counter, record }: { counter: number; record: number },
    ops: readonly Edited[],
    written: (argument: Value) => Value,
  ): Promise<Verdict> {
    const code = Admit.refusal(await this.admit(ops));
    if (code !== undefined) return { kind: "refused", code };
    const expected = await this.render();
    const wrote = written(expected);
    if (equalValues(wrote, expected)) return { kind: "applied", logged: { counter, record, ops } };
    const correction = await this.correct(wrote);
    return { kind: "replaced", logged: { counter, record, ops, correction } };
  }

  get reads(): Snapshot {
    return this.snap;
  }

  /** {@link Hold} {@link Raw} */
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
