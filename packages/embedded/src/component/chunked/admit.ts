import type { Behind, Prepared, Raw, Unlanded } from "../../../../../docs/spec/fields/log.yaml";
import type { Commands } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Turn, Verdicts, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";
import type { Respelled } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Head } from "./head";

/**
 * A record's ops on one held field checked on `S`, in the order {@link Head.admit} decides: the
 * row holds a value its kind does not take ({@link Raw}); a span or an item another author minted;
 * a place whose tie is not its writer's; a placed key's chunk holding another writer under the
 * pusher's tie; an index no writer holds; an insert, put or node at a key `S` holds; the fold's
 * own refusal ({@link Depth}); or taken. `said` names what the case found, for its reason.
 */
export type Check =
  | { readonly kind: "raw" | "crowded" | "unnamed" | "held" | "taken" }
  | { readonly kind: "span" | "item" | "untied"; readonly said: string }
  | { readonly kind: "fold"; readonly code: string };

/** Whether the call trusted its view read on a stale snapshot ({@link Behind}). */
export type View = "current" | "stale";

/** How preparing finds a record before any field: every held field stands at what it was
 * prepared ahead, its commands pass the bound ({@link Commands}), or it is prepared fresh. */
export type Prep = "again" | "over" | "fresh";

/** How preparing finds one held field: its kind is not held, its pair is restored
 * ({@link Versioned}), its pair's seed is not the field's first state ({@link Unlanded}), or its
 * ops checked. */
export type Fielded =
  | { readonly kind: "unheld" | "restored" | "moved" }
  | { readonly kind: "checked"; readonly check: Check; readonly view: View };

/** What the record's run left of one held field: nothing apart from `render(S + ops)`, what it
 * read kept where that is not `render(S + ops)`, `render(S + ops)` naming by its hosted id a row
 * the ops name by the id its device minted ({@link Respelled}), or another value
 * ({@link Prepared}). */
export type Wrote = "none" | "kept" | "respelled" | "other";

/** Which check a refusal names, as its receipt's reason does. */
export type Cause =
  | { readonly kind: "commands" | "unheld" | "restored" }
  | { readonly kind: "admit"; readonly check: Check; readonly view: View };

/** A held field judged: applied as authored, its ops retracted where its handler kept what it read
 * ({@link Prepared}), replaced by a correction, or refused with a code where its ops admitted again
 * at its judge are refused ({@link Respelled}). */
export type Verdict = "applied" | "retracted" | "replaced" | { readonly refused: string };

export type Event =
  | { readonly kind: "prepare"; readonly prep: Prep }
  | { readonly kind: "field"; readonly fielded: Fielded }
  | { readonly kind: "wrote"; readonly wrote: Wrote }
  | { readonly kind: "again"; readonly code: string }
  | { readonly kind: "ready" | "ran" | "corrected" | "unrun" | "answer" | "reject" | "drop" };

export type State =
  | { readonly kind: "arrived" | "preparation" | "prepared" | "ahead" }
  | { readonly kind: "executed" | "correction" | "judged"; readonly verdicts: readonly Verdict[] }
  | { readonly kind: "refused" | "rejected"; readonly code: string; readonly cause: Cause };

export type Effect =
  | { readonly kind: "behind" | "pend" | "ready" | "reuse" | "unkeyed" }
  | { readonly kind: "refuse" | "reject"; readonly code: string; readonly cause: Cause }
  | { readonly kind: "log"; readonly verdict: Verdict }
  | { readonly kind: "correct" }
  | { readonly kind: "answer"; readonly verdicts: readonly Verdict[] };

/** A step: the state it leads to and its effects, in order. */
export interface Stepped {
  readonly state: State;
  readonly effects: readonly Effect[];
}

export const INVARIANT = "EMBEDDED_INVARIANT";
export const REJECTED = "EMBEDDED_REJECTED";
export const INADMISSIBLE = "EMBEDDED_INADMISSIBLE";

/**
 * A held record's admission on the deployment, from the moment its call reaches it until it is
 * answered or refused typed: one state union and one total step, the
 * port of `lean/Embedded/Admit.lean`, whose theorems prove it. A record is prepared one held
 * field at a time ({@link Prepared}, {@link Commands}, {@link Versioned}), judged
 * one held field at a time once it ran ({@link Turn}), and answered with its verdicts up to the
 * last not applied ({@link Verdicts}); a refusal of a record prepared ahead of its run is dropped,
 * to be prepared again in its turn. `component/chunked/push.ts` performs what a step returns and decides
 * nothing it decided. An event a state does not take changes nothing and does nothing.
 */
export class Admit {
  constructor(readonly state: State = { kind: "arrived" }) {}

  /** The code `check` refuses with, none when it takes the record. */
  static refusal(this: void, check: Check): string | undefined {
    switch (check.kind) {
      case "raw":
        return REJECTED;
      case "span":
      case "item":
      case "untied":
      case "crowded":
      case "unnamed":
      case "held":
        return INVARIANT;
      case "fold":
        return check.code;
      case "taken":
        return undefined;
      default:
        return Admit.#never(check);
    }
  }

  /** What the run left of a field whose ops were dropped ({@link Unlanded}): `render(S + ops)` is
   * `render(S)`, so a handler that wrote nothing apart from it kept what it read, and one that
   * wrote anything else is corrected. */
  static unkeyed(this: void, wrote: Wrote): Wrote {
    switch (wrote) {
      case "none":
        return "kept";
      case "respelled":
        return "other";
      default:
        return wrote;
    }
  }

  /** {@link Verdicts}: `verdicts` up to the last that is not applied. */
  static trim(this: void, verdicts: readonly Verdict[]): readonly Verdict[] {
    let end = verdicts.length;
    while (end > 0 && verdicts[end - 1] === "applied") end -= 1;
    return verdicts.slice(0, end);
  }

  step(event: Event): Stepped {
    const { state } = this;
    switch (state.kind) {
      case "arrived":
        switch (event.kind) {
          case "prepare":
            return Admit.#prepared(event.prep, false);
          default:
            return this.#same();
        }
      case "ahead":
        switch (event.kind) {
          case "prepare":
            return Admit.#prepared(event.prep, true);
          default:
            return this.#same();
        }
      case "preparation":
        switch (event.kind) {
          case "field":
            return Admit.#fielded(event.fielded);
          case "ready":
            return Admit.#to({ kind: "prepared" }, { kind: "ready" });
          default:
            return this.#same();
        }
      case "prepared":
        switch (event.kind) {
          case "ran":
            return Admit.#to({ kind: "executed", verdicts: [] });
          case "unrun":
            return Admit.#to({ kind: "ahead" });
          default:
            return this.#same();
        }
      case "executed":
        switch (event.kind) {
          case "wrote":
            return Admit.#wrote(state.verdicts, event.wrote);
          case "again":
            return Admit.#to(
              { kind: "executed", verdicts: [...state.verdicts, { refused: event.code }] },
              { kind: "log", verdict: { refused: event.code } },
            );
          case "answer":
            return Admit.#to(
              { kind: "judged", verdicts: state.verdicts },
              { kind: "answer", verdicts: Admit.trim(state.verdicts) },
            );
          default:
            return this.#same();
        }
      case "correction":
        switch (event.kind) {
          case "corrected":
            return Admit.#corrected(state.verdicts);
          default:
            return this.#same();
        }
      case "refused":
        switch (event.kind) {
          case "reject":
            return Admit.#to(
              { kind: "rejected", code: state.code, cause: state.cause },
              { kind: "reject", code: state.code, cause: state.cause },
            );
          case "drop":
            return Admit.#to({ kind: "arrived" });
          default:
            return this.#same();
        }
      case "judged":
      case "rejected":
        return this.#same();
      default:
        return Admit.#never(state);
    }
  }

  #same(): Stepped {
    return { state: this.state, effects: [] };
  }

  /** {@link Prepared}, {@link Commands}: only a record prepared ahead is prepared again from what
   * it was prepared. */
  static #prepared(this: void, prep: Prep, ahead: boolean): Stepped {
    switch (prep) {
      case "again":
        return ahead
          ? Admit.#to({ kind: "prepared" }, { kind: "reuse" })
          : { state: { kind: "arrived" }, effects: [] };
      case "over": {
        const refused = { code: INADMISSIBLE, cause: { kind: "commands" } } as const;
        return Admit.#to(
          { kind: "refused", ...refused },
          { kind: "behind" },
          { kind: "refuse", ...refused },
        );
      }
      case "fresh":
        return Admit.#to({ kind: "preparation" }, { kind: "behind" });
      default:
        return Admit.#never(prep);
    }
  }

  static #fielded(this: void, fielded: Fielded): Stepped {
    switch (fielded.kind) {
      case "unheld":
        return Admit.#refusing(INVARIANT, { kind: "unheld" });
      case "restored":
        return Admit.#refusing(REJECTED, { kind: "restored" });
      case "moved":
        return Admit.#to({ kind: "preparation" }, { kind: "unkeyed" });
      case "checked": {
        const code = Admit.refusal(fielded.check);
        return code === undefined
          ? Admit.#to({ kind: "preparation" }, { kind: "pend" })
          : Admit.#refusing(code, { kind: "admit", check: fielded.check, view: fielded.view });
      }
      default:
        return Admit.#never(fielded);
    }
  }

  static #refusing(this: void, code: string, cause: Cause): Stepped {
    return Admit.#to({ kind: "refused", code, cause }, { kind: "refuse", code, cause });
  }

  /** {@link Turn}: a field left as `render(S + ops)` applies, as does one naming the rows the call
   * found by their hosted ids, its correction logged after it ({@link Respelled}); one its handler
   * kept is retracted ({@link Prepared}), and any other value is corrected. */
  static #wrote(this: void, verdicts: readonly Verdict[], wrote: Wrote): Stepped {
    switch (wrote) {
      case "none":
        return Admit.#to(
          { kind: "executed", verdicts: [...verdicts, "applied"] },
          { kind: "log", verdict: "applied" },
        );
      case "kept":
        return Admit.#to(
          { kind: "executed", verdicts: [...verdicts, "retracted"] },
          { kind: "log", verdict: "retracted" },
        );
      case "respelled":
        return Admit.#to(
          { kind: "executed", verdicts: [...verdicts, "applied"] },
          { kind: "correct" },
          { kind: "log", verdict: "applied" },
        );
      case "other":
        return Admit.#to({ kind: "correction", verdicts }, { kind: "correct" });
      default:
        return Admit.#never(wrote);
    }
  }

  static #corrected(this: void, verdicts: readonly Verdict[]): Stepped {
    return Admit.#to(
      { kind: "executed", verdicts: [...verdicts, "replaced"] },
      { kind: "log", verdict: "replaced" },
    );
  }

  static #to(this: void, state: State, ...effects: Effect[]): Stepped {
    return { state, effects };
  }

  static #never(this: void, value: never): never {
    return value;
  }
}
