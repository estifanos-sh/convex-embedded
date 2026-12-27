/** {@link Reseeded} */
import type { Value } from "convex/values";

import type { Tie } from "../../sequence/chunk/tie";
import type { Kind } from "../../sequence/schema";
import { equalValues } from "../../sequence/values";
import { EmbeddedInvariantError } from "../../lib/error";
import { ItemId } from "../../lib/itemid";
import type { Row } from "../engine";
import { Dictionary, type Entry } from "./dictionary";
import { Field, PENDING } from "./field";
import { type Logged, writerTie } from "./records";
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
  | { readonly kind: "raw" | "crowded" | "unnamed" | "held" }
  | { readonly kind: "foreign" | "untied"; readonly said: string }
  | { readonly kind: "taken"; readonly value: Value };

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
  ): Promise<Head> {
    const stored = await Field.open(reads, asked.field, kind, { value, digest: asked.digest });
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
        : Math.max(ItemId.reserved(kind, value) + 1, asked.floor));
    let adopted = value;
    await field.adopted(value);
    if (field.first !== undefined && field.adopting) {
      await field.lay();
      adopted = await field.render();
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
  async admit(edits: readonly Row[]): Promise<Check> {
    if (this.field.raw) return { kind: "raw" };
    const record = { edits, own: this.own, tie: this.tie, judge: "admit" } as const;
    const { records, value = this.value } = await this.field.write([record], undefined, this.value);
    const refused = records[0]?.refused;
    switch (refused?.kind) {
      case undefined:
        return { kind: "taken", value };
      case "untied":
        return {
          kind: "untied",
          said: `index ${refused.index} spells tie ${Head.#tie(refused.spelled)}, held ${Head.#tie(refused.held)}, own ${Head.#tie(BigInt(this.tie.hi) << 32n)}`,
        };
      case "foreign":
        return { kind: "foreign", said: refused.said };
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

  reason(check: Exclude<Check, { kind: "taken" }>): string {
    switch (check.kind) {
      case "raw":
        return check.kind;
      case "foreign":
      case "untied":
        return this.#invariant(check.said);
      case "crowded":
      case "unnamed":
        return this.#invariant(check.kind);
      case "held":
        return this.#invariant("held key");
    }
  }

  #invariant(reason: string): string {
    const { field } = this;
    const state = `${this.started ? "started" : "unstarted"}${field.adopting ? " adopting" : ""}`;
    return `${reason} (${field.kind.kind}, own ${this.own}, ${field.control.writers} writers, ${state})`;
  }

  static #tie(this: void, tie: bigint): string {
    return (tie >> 32n).toString(16).padStart(8, "0");
  }

  async correct(written: Value): Promise<readonly Row[]> {
    const counter = { next: this.#counter };
    const author = { deployment: true, own: this.own };
    const edits = await this.field.correction(this.value, written, author, this.tie, counter);
    this.#counter = counter.next;
    await this.field.write([{ edits, own: this.own, tie: this.tie, judge: "bytes" }]);
    return edits;
  }

  /** {@link Raw} */
  static refusal(this: void, check: Exclude<Check, { kind: "taken" }>): string {
    return check.kind === "raw" ? "EMBEDDED_REJECTED" : "EMBEDDED_INVARIANT";
  }

  /** {@link Prepared} */
  async verdict(
    { counter, record }: { counter: number; record: number },
    ops: readonly Row[],
    written: (argument: Value) => Value | Promise<Value>,
  ): Promise<Verdict> {
    const check = await this.admit(ops);
    if (check.kind !== "taken")
      return { kind: "refused", code: Head.refusal(check), reason: this.reason(check) };
    const expected = check.value;
    const wrote = await written(expected);
    if (equalValues(wrote, expected)) return { kind: "applied", logged: { counter, record, ops } };
    const correction = await this.correct(wrote);
    return { kind: "replaced", logged: { counter, record, ops, correction } };
  }
}
