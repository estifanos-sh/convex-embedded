/** {@link Reseeded} */
import type { Value } from "convex/values";

import { type Edited, Fold } from "../../sequence/chunk/fold";
import { runAuthor } from "../../sequence/chunk/key";
import { Author } from "../../sequence/chunk/author";
import type { Kind } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Kept } from "./applied";
import { Dictionary, type Entry } from "./dictionary";
import { Field, PENDING } from "./field";
import { type Logged, writerTie } from "./records";
import type { Tie } from "../../sequence/chunk/tie";
import type { Reads } from "./store";
import { FIRST, type Pair, type Version, sameVersion, unseeded } from "./version";
import type { Born, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Flipped,
  Hold,
  Prepared,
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
  | { readonly kind: "refused"; readonly code: string; readonly reason: string };

/** {@link Raw} */
export type Check =
  | { readonly kind: "raw" | "crowded" | "unnamed" | "held" | "taken" }
  | { readonly kind: "span" | "item" | "untied"; readonly said: string };

/** {@link Hold} */
interface Opened {
  readonly field: string;
  readonly writer: string;
  readonly digest: string;
  readonly deployed: number;
  /** {@link Born}; docs/spec/sync/reset.md, Ids */
  readonly floor?: number;
}

export class Head {
  #counter: number;
  readonly tie: Tie;

  private constructor(
    readonly field: Field,
    readonly started: boolean,
    readonly own: number,
    readonly writer: string,
    counter: number,
    private readonly value: Value,
    /** {@link Settled} */
    readonly indexed?: Entry & { readonly version: Version },
    /** docs/spec/fields/merge.yaml, Turn */
    readonly corrected?: number,
  ) {
    this.#counter = counter;
    this.tie = writerTie(writer);
  }

  get counter(): number {
    return this.#counter;
  }

  /** {@link Hold} {@link Born} {@link Indexed} */
  static async open(
    this: void,
    reads: Reads,
    asked: Opened,
    kind: Kind,
    value: Value,
    kept?: Kept,
  ): Promise<Head> {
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
      (asked.floor === undefined
        ? PENDING
        : Math.max(new Fold(kind).reserve(value) + 1, asked.floor));
    let adopted = value;
    if (kept !== undefined && field.first === undefined) {
      await field.stand(kept);
    } else {
      await field.adopted(value);
      if (field.first !== undefined && field.adopting) {
        await field.lay();
        adopted = await field.render();
      }
    }
    return new Head(
      field,
      stored !== undefined,
      own,
      asked.writer,
      asked.deployed,
      adopted,
      version === undefined || named === undefined || sameVersion(version, FIRST)
        ? undefined
        : { ...named, version },
      named?.corrected,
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

  /** {@link Reseeded} */
  get reseeded(): boolean {
    return this.field.control.seeded !== undefined;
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
    const [ran] = await this.field.write([
      { edits, own: this.own, judge: { kind: "admit", tie: this.tie } },
    ]);
    const refused = ran?.refused;
    switch (refused?.kind) {
      case undefined:
        return { kind: "taken" };
      case "untied":
        return {
          kind: "untied",
          said: `index ${refused.index} spells tie ${Head.#tie(refused.spelled)}, held ${Head.#tie(refused.held)}, own ${Head.#tie(this.tie)}`,
        };
      case "crowded":
      case "unnamed":
        return { kind: refused.kind };
      case "held":
      case "over":
        return { kind: "held" };
      case "collided":
        throw new EmbeddedInvariantError("chunked: an admitted record collided");
    }
  }

  reason(check: Check): string {
    switch (check.kind) {
      case "raw":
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

  async correct(written: Value): Promise<Edited[]> {
    const field = this.field;
    const counter = { next: this.#counter };
    const author = Author.deployment(this.own);
    const edits = await field.correction(this.value, written, author, this.tie, counter);
    this.#counter = counter.next;
    await field.write([{ edits, own: this.own, judge: "bytes" }]);
    return Field.spell(edits, this.own);
  }

  /** {@link Raw} */
  refusal(check: Check): string | undefined {
    switch (check.kind) {
      case "raw":
        return "EMBEDDED_REJECTED";
      case "span":
      case "item":
      case "untied":
      case "crowded":
      case "unnamed":
      case "held":
        return "EMBEDDED_INVARIANT";
      case "taken":
        return undefined;
    }
  }

  /** {@link Prepared} */
  async verdict(
    { counter, record }: { counter: number; record: number },
    ops: readonly Edited[],
    written: (argument: Value) => Value | Promise<Value>,
  ): Promise<Verdict> {
    const check = await this.admit(ops);
    const code = this.refusal(check);
    if (code !== undefined) return { kind: "refused", code, reason: this.reason(check) };
    const expected = await this.render();
    const wrote = await written(expected);
    if (equalValues(wrote, expected)) return { kind: "applied", logged: { counter, record, ops } };
    const correction = await this.correct(wrote);
    return { kind: "replaced", logged: { counter, record, ops, correction } };
  }
}
