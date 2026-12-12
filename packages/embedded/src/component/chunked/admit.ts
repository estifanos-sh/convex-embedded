import type { Behind, Prepared, Raw, Unlanded } from "../../../../../docs/spec/fields/log.yaml";
import type { Commands } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Turn, Verdicts, Versioned } from "../../../../../docs/spec/fields/merge.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";
import type { Respelled } from "../../../../../docs/spec/fields/lineage.yaml";

/** {@link Raw} {@link Depth} */
export type Check =
  | { readonly kind: "raw" | "crowded" | "unnamed" | "held" | "taken" }
  | { readonly kind: "span" | "item" | "untied"; readonly said: string }
  | { readonly kind: "fold"; readonly code: string };

/** {@link Behind} */
export type View = "current" | "stale";

/** {@link Commands} */
export type Prep = "again" | "over" | "fresh";

/** {@link Versioned} {@link Unlanded} */
export type Fielded =
  | { readonly kind: "unheld" | "restored" | "moved" }
  | { readonly kind: "checked"; readonly check: Check; readonly view: View };

/** {@link Respelled} {@link Prepared} */
export type Wrote = "none" | "kept" | "respelled" | "other";

export type Cause =
  | { readonly kind: "commands" | "unheld" | "restored" }
  | { readonly kind: "admit"; readonly check: Check; readonly view: View };

/** {@link Prepared} {@link Respelled} */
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

export interface Stepped {
  readonly state: State;
  readonly effects: readonly Effect[];
}

export const INVARIANT = "EMBEDDED_INVARIANT";
export const REJECTED = "EMBEDDED_REJECTED";
export const INADMISSIBLE = "EMBEDDED_INADMISSIBLE";

/** {@link Prepared}, {@link Commands}, {@link Versioned}, {@link Turn}, {@link Verdicts} */
export class Admit {
  constructor(readonly state: State = { kind: "arrived" }) {}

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

  /** {@link Unlanded} */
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

  /** {@link Verdicts} */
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

  /** {@link Prepared} {@link Commands} */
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

  /** {@link Turn} {@link Respelled} {@link Prepared} */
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
