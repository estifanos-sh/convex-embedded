import { hostedError } from "../lib/error";
import type { Refused, Settled } from "./sequenced/answers";
import type {
  Asked,
  Bound,
  Clock,
  Counter,
  Resend,
  Unbound,
  Verdict as VerdictLaw,
} from "../../../../docs/spec/mutations/admission.yaml";
import type { Oversized } from "../../../../docs/spec/mutations/settlement.yaml";
import type {
  Lost,
  Refused as RefusedLaw,
  Settles,
  Untyped,
} from "../../../../docs/spec/sync/push.yaml";
import type {
  Reclaimed,
  Rotate,
  Settled as Rotated,
  Taken,
} from "../../../../docs/spec/sync/reclaim.yaml";
import type { Forgotten } from "../../../../docs/spec/sync/reset.md";
import type { Reconcile } from "../../../../docs/spec/storage/outbox.md";
import type { Hold, Owed } from "../../../../docs/spec/fields/log.yaml";

/** {@link VerdictLaw} */
export type Verdict = "merge" | "head" | "none";

export type Code = "rejected" | "inadmissible" | "reclaimed";

export type Refusal = Exclude<Settled, Verdict>;

/** {@link VerdictLaw}, {@link Taken} */
export type Answer =
  | Settled
  | "reclaimed"
  | "acked"
  | "out-of-order"
  | "clock"
  | "unbound"
  | "taken"
  | "stale"
  | "reseal"
  | "filed";

/** {@link RefusedLaw} */
export interface Failed {
  readonly failed: Refusal;
}

export interface Receipted {
  readonly outcome: Settled;
}

/** {@link Bound}, {@link Rotated}, {@link Counter}, {@link Resend}, {@link Clock}, {@link Taken} */
export type Admit<R extends Receipted = Receipted> =
  | {
      readonly kind:
        | "unbound"
        | "after"
        | "retired"
        | "taken"
        | "past"
        | "behind"
        | "sealed"
        | "next";
    }
  | { readonly kind: "receipted"; readonly receipt: R };

/** {@link VerdictLaw}, {@link Oversized} */
export type Ran =
  | { readonly kind: "wrote"; readonly verdict: Verdict }
  | { readonly kind: "threw" | "oversized" | "limit" };

/** {@link Hold}, {@link Owed} */
export type Event<R extends Receipted = Receipted> =
  | {
      readonly kind:
        | "send"
        | "ask"
        | "past"
        | "lose"
        | "replay"
        | "rotate"
        | "stale"
        | "reseal"
        | "resealed";
    }
  | { readonly kind: "admit"; readonly admit: Admit<R> }
  | { readonly kind: "ran"; readonly ran: Ran }
  | { readonly kind: "deliver"; readonly gap: boolean }
  | { readonly kind: "fail" | "close"; readonly alone: boolean };

/** {@link Untyped}, {@link RefusedLaw}, {@link Asked} */
export type Entry =
  | { readonly kind: "pushed" }
  | { readonly kind: "asked" }
  | { readonly kind: "oversize" }
  | { readonly kind: "prepared" }
  | { readonly kind: "stub" | "unfiled"; readonly refusal: Refusal };

export type Wire =
  | { readonly kind: "sent" | "live" }
  | { readonly kind: "answered"; readonly answer: Answer | Failed };

/** {@link Hold} */
export type State =
  | { readonly kind: "queued" | "forgotten" | "ended" | "prepared" | "unloaded" }
  | { readonly kind: "stub" | "unfiled"; readonly refusal: Refusal }
  | { readonly kind: "wire"; readonly entry: Entry; readonly wire: Wire }
  | { readonly kind: "applied"; readonly verdict: Verdict }
  | { readonly kind: "refused"; readonly code: Code };

/** {@link Lost}, {@link Clock}, {@link Counter} */
export type Admitted<R extends Receipted = Receipted> =
  | { readonly kind: "answer"; readonly answer: Answer }
  | { readonly kind: "receipted"; readonly receipt: R }
  | { readonly kind: "clocked" | "admitted" }
  | { readonly kind: "refuse"; readonly outcome: Refusal };

export type Effect<R extends Receipted = Receipted> =
  | Admitted<R>
  | { readonly kind: "apply"; readonly verdict: Verdict }
  | { readonly kind: "archive"; readonly code: Code }
  | {
      readonly kind:
        | "receipt"
        | "fails"
        | "reclaim"
        | "remint"
        | "reclock"
        | "resend"
        | "unbind"
        | "unask"
        | "forget"
        | "stub"
        | "file"
        | "ask"
        | "oversize"
        | "prepare"
        | "prepares"
        | "reask"
        | "push"
        | "halve"
        | "end"
        | "replay"
        | "rename"
        | "reseal";
    };

export interface Stepped<R extends Receipted = Receipted> {
  readonly state: State;
  readonly effects: readonly Effect<R>[];
}

type Bare = Exclude<Effect["kind"], "answer" | "receipted" | "refuse" | "apply" | "archive">;

const QUEUED: State = { kind: "queued" };
const PUSHED: Entry = { kind: "pushed" };
const ASKED: Entry = { kind: "asked" };

/**
 * docs/spec/sync/remote.yaml, Stepped; {@link Bound}, {@link Counter}, {@link Clock}, {@link Resend}, {@link Asked}, {@link Rotated}, {@link Oversized}, {@link Settles}, {@link Unbound}, {@link Untyped}, {@link Lost}, {@link Forgotten}, {@link Reconcile}, {@link Rotate}, {@link Reclaimed}, {@link Taken}
 */
export class Outcome {
  constructor(readonly state: State) {}

  static admit<R extends Receipted>(this: void, entry: Entry, admit: Admit<R>): Admitted<R> {
    return Outcome.#admitted(entry, admit).effect;
  }

  static told(this: void, admit: Admit<never>): Answer {
    const admitted = Outcome.admit<never>(PUSHED, admit);
    switch (admitted.kind) {
      case "answer":
        return admitted.answer;
      default:
        throw hostedError("EMBEDDED_INVARIANT", "A record that does not run was admitted to run.");
    }
  }

  /** {@link Untyped}, {@link RefusedLaw} */
  static refusal(this: void, entry: Exclude<Entry, { kind: "pushed" | "asked" }>): Refusal {
    const admitted = Outcome.admit(entry, { kind: "next" });
    switch (admitted.kind) {
      case "refuse":
        return admitted.outcome;
      default:
        throw hostedError("EMBEDDED_INVARIANT", "A stub was admitted to run.");
    }
  }

  static thrown(this: void, error: Refused): Ran {
    switch (error.code) {
      case "EMBEDDED_REJECTED":
        return { kind: "threw" };
      case "EMBEDDED_INADMISSIBLE":
        return { kind: "limit" };
      default:
        return Outcome.#never(error.code);
    }
  }

  static ran(this: void, ran: Ran): Settled {
    return ran.kind === "wrote" ? ran.verdict : Outcome.#refusal(ran);
  }

  static #refusal(this: void, ran: Exclude<Ran, { kind: "wrote" }>): Refusal {
    switch (ran.kind) {
      case "threw":
        return "rejected";
      case "oversized":
      case "limit":
        return "limitExceeded";
      default:
        return Outcome.#never(ran.kind);
    }
  }

  static #failing<R extends Receipted>(this: void, entry: Entry, failed: Refusal): Stepped<R> {
    return Outcome.#to(
      { kind: "wire", entry, wire: { kind: "answered", answer: { failed } } },
      "fails",
    );
  }

  /** {@link Rotated}, {@link Asked}, {@link Taken} */
  static cuts(this: void, answer: Answer, entry: Entry): boolean {
    return Outcome.#delivered(entry, answer, false).effects.some(
      ({ kind }) => kind === "reclaim" || kind === "remint" || kind === "unask",
    );
  }

  step<R extends Receipted>(event: Event<R>): Stepped<R> {
    const { state } = this;
    switch (state.kind) {
      case "queued":
        switch (event.kind) {
          case "send":
            return Outcome.#to({ kind: "wire", entry: PUSHED, wire: { kind: "sent" } }, "push");
          case "ask":
            return Outcome.#to({ kind: "wire", entry: ASKED, wire: { kind: "sent" } }, "ask");
          default:
            return this.#rest(event);
        }
      case "stub":
        switch (event.kind) {
          case "send":
          case "ask":
            return Outcome.#to(
              {
                kind: "wire",
                entry: { kind: "stub", refusal: state.refusal },
                wire: { kind: "sent" },
              },
              "stub",
            );
          default:
            return this.#rest(event);
        }
      case "unfiled":
        switch (event.kind) {
          case "send":
          case "ask":
            return Outcome.#to(
              {
                kind: "wire",
                entry: { kind: "unfiled", refusal: state.refusal },
                wire: { kind: "sent" },
              },
              "file",
            );
          default:
            return this.#rest(event);
        }
      case "prepared":
        switch (event.kind) {
          case "send":
          case "ask":
            return Outcome.#to(
              { kind: "wire", entry: { kind: "prepared" }, wire: { kind: "sent" } },
              "prepares",
            );
          default:
            return this.#rest(event);
        }
      case "wire":
        return this.#wire(state.entry, state.wire, event);
      case "forgotten":
        switch (event.kind) {
          case "replay":
            return Outcome.#to(QUEUED, "replay");
          default:
            return this.#same();
        }
      case "ended":
        return this.#rest(event);
      // docs/spec/sync/keys.yaml, Resealed
      case "unloaded":
        return event.kind === "resealed" ? Outcome.#to(QUEUED, "resend") : this.#rest(event);
      case "applied":
      case "refused":
        return this.#same();
      default:
        return Outcome.#never(state);
    }
  }

  #same<R extends Receipted>(): Stepped<R> {
    return { state: this.state, effects: [] };
  }

  #rest<R extends Receipted>(event: Event<R>): Stepped<R> {
    switch (event.kind) {
      case "replay":
        return Outcome.#to(QUEUED, "replay");
      case "rotate":
        return Outcome.#to(QUEUED, "rename");
      default:
        return this.#same();
    }
  }

  #wire<R extends Receipted>(entry: Entry, wire: Wire, event: Event<R>): Stepped<R> {
    switch (event.kind) {
      case "fail":
        return Outcome.#failed(entry, event.alone);
      case "close":
        return Outcome.#closed(entry, event.alone);
      case "replay":
        return Outcome.#to(QUEUED, "replay");
      default:
        return this.#on(entry, wire, event);
    }
  }

  #on<R extends Receipted>(entry: Entry, wire: Wire, event: Event<R>): Stepped<R> {
    switch (wire.kind) {
      case "sent":
        switch (event.kind) {
          case "past":
            return entry.kind === "pushed"
              ? Outcome.#to({ kind: "wire", entry: { kind: "oversize" }, wire }, "oversize")
              : this.#same();
          case "admit": {
            const { state, effect } = Outcome.#admitted(entry, event.admit);
            return { state, effects: [effect] };
          }
          // docs/spec/sync/push.yaml, Refused
          case "ran":
            return (entry.kind === "pushed" || entry.kind === "prepared") &&
              event.ran.kind !== "wrote"
              ? Outcome.#failing(entry, Outcome.#refusal(event.ran))
              : this.#same();
          default:
            return this.#same();
        }
      case "live":
        switch (event.kind) {
          case "ran":
            return event.ran.kind === "wrote"
              ? Outcome.#to(
                  { kind: "wire", entry, wire: { kind: "answered", answer: event.ran.verdict } },
                  "receipt",
                )
              : Outcome.#failing(entry, Outcome.#refusal(event.ran));
          // docs/spec/sync/keys.yaml, Resealed
          case "reseal":
            return {
              state: { kind: "wire", entry, wire: { kind: "answered", answer: "reseal" } },
              effects: [{ kind: "answer", answer: "reseal" }],
            };
          // docs/spec/sync/push.yaml, Resent
          case "stale":
            return entry.kind === "prepared"
              ? Outcome.#failing(entry, "rejected")
              : {
                  state: { kind: "wire", entry, wire: { kind: "answered", answer: "stale" } },
                  effects: [{ kind: "answer", answer: "stale" }],
                };
          default:
            return this.#same();
        }
      case "answered":
        switch (event.kind) {
          case "deliver":
            return Outcome.#delivered(entry, wire.answer, event.gap);
          case "lose":
            return { state: { kind: "wire", entry, wire: { kind: "sent" } }, effects: [] };
          default:
            return this.#same();
        }
      default:
        return Outcome.#never(wire);
    }
  }

  /** {@link Untyped}, {@link RefusedLaw} */
  static #failed<R extends Receipted>(this: void, entry: Entry, alone: boolean): Stepped<R> {
    switch (entry.kind) {
      case "stub":
        return Outcome.#to({ kind: "ended" }, "end");
      case "unfiled":
        return alone
          ? Outcome.#to({ kind: "stub", refusal: entry.refusal }, "stub")
          : Outcome.#to({ kind: "unfiled", refusal: entry.refusal }, "halve");
      default:
        return alone
          ? Outcome.#to({ kind: "stub", refusal: "rejected" }, "stub")
          : Outcome.#to(QUEUED, "halve");
    }
  }

  /** {@link Lost} */
  static #closed<R extends Receipted>(this: void, entry: Entry, alone: boolean): Stepped<R> {
    switch (entry.kind) {
      case "stub":
      case "unfiled":
        return { state: { kind: entry.kind, refusal: entry.refusal }, effects: [] };
      case "prepared":
        return { state: { kind: "prepared" }, effects: [] };
      default:
        return alone ? { state: QUEUED, effects: [] } : Outcome.#to(QUEUED, "halve");
    }
  }

  /** {@link Bound}, {@link Counter}, {@link Clock}, {@link Resend}, {@link Asked}, {@link Rotated}, {@link RefusedLaw} */
  static #admitted<R extends Receipted>(
    this: void,
    entry: Entry,
    admit: Admit<R>,
  ): { readonly state: State; readonly effect: Admitted<R> } {
    switch (admit.kind) {
      case "unbound":
        return Outcome.#told(entry, "unbound");
      case "after":
      case "past":
        return Outcome.#told(entry, "out-of-order");
      case "retired":
        return Outcome.#told(entry, "acked");
      case "taken":
        return Outcome.#told(entry, "taken");
      case "receipted":
        // docs/spec/sync/push.yaml, Refused
        return entry.kind === "pushed" || entry.kind === "prepared"
          ? Outcome.#told(entry, "filed")
          : Outcome.#answered(entry, admit.receipt.outcome, {
              kind: "receipted",
              receipt: admit.receipt,
            });
      default:
        switch (entry.kind) {
          case "asked":
            return Outcome.#told(entry, "out-of-order");
          default:
            return Outcome.#fresh(entry, admit.kind);
        }
    }
  }

  static #fresh<R extends Receipted>(
    this: void,
    entry: Exclude<Entry, { kind: "asked" }>,
    fact: "behind" | "sealed" | "next",
  ): { readonly state: State; readonly effect: Admitted<R> } {
    switch (fact) {
      case "behind":
        return Outcome.#answered(entry, "clock", { kind: "clocked" });
      case "sealed":
        return Outcome.#told(entry, "reclaimed");
      case "next":
        switch (entry.kind) {
          case "pushed":
          case "prepared":
            return {
              state: { kind: "wire", entry, wire: { kind: "live" } },
              effect: { kind: "admitted" },
            };
          case "stub":
          case "unfiled":
            return Outcome.#answered(entry, entry.refusal, {
              kind: "refuse",
              outcome: entry.refusal,
            });
          case "oversize":
            return Outcome.#answered(entry, "limitExceeded", {
              kind: "refuse",
              outcome: "limitExceeded",
            });
          default:
            return Outcome.#never(entry);
        }
      default:
        return Outcome.#never(fact);
    }
  }

  static #told<R extends Receipted>(
    this: void,
    entry: Entry,
    answer: Answer,
  ): { readonly state: State; readonly effect: Admitted<R> } {
    return Outcome.#answered(entry, answer, { kind: "answer", answer });
  }

  static #answered<R extends Receipted>(
    this: void,
    entry: Entry,
    answer: Answer,
    effect: Admitted<R>,
  ): { readonly state: State; readonly effect: Admitted<R> } {
    return { state: { kind: "wire", entry, wire: { kind: "answered", answer } }, effect };
  }

  /** {@link Settles}, {@link Unbound}, {@link Asked}, {@link Forgotten}, {@link Reclaimed}, {@link Taken} */
  static #delivered<R extends Receipted>(
    this: void,
    entry: Entry,
    answer: Answer | Failed,
    gap: boolean,
  ): Stepped<R> {
    // docs/spec/sync/push.yaml, Refused
    if (typeof answer !== "string")
      return Outcome.#to({ kind: "unfiled", refusal: answer.failed }, "file");
    const asked = entry.kind === "asked";
    const again = (kind: "reclock" | "unbind"): Stepped<R> => ({
      state: QUEUED,
      effects: [{ kind: asked ? "unask" : kind }, { kind: "resend" }],
    });
    switch (answer) {
      case "merge":
      case "head":
      case "none":
        return {
          state: { kind: "applied", verdict: answer },
          effects: [{ kind: "apply", verdict: answer }],
        };
      case "reclaimed":
      case "acked":
        return {
          state: { kind: "refused", code: "reclaimed" },
          effects: [{ kind: "archive", code: "reclaimed" }, { kind: "reclaim" }],
        };
      case "rejected":
        return {
          state: { kind: "refused", code: "rejected" },
          effects: [{ kind: "archive", code: "rejected" }],
        };
      case "limitExceeded":
        return {
          state: { kind: "refused", code: "inadmissible" },
          effects: [{ kind: "archive", code: "inadmissible" }],
        };
      case "out-of-order":
        return asked
          ? { state: QUEUED, effects: [{ kind: "unask" }, { kind: "resend" }] }
          : gap
            ? Outcome.#to({ kind: "forgotten" }, "forget")
            : Outcome.#to(QUEUED, "resend");
      case "clock":
        return again("reclock");
      case "unbound":
        return again("unbind");
      case "taken":
        return { state: QUEUED, effects: [{ kind: "remint" }, { kind: "resend" }] };
      case "stale":
        return Outcome.#to({ kind: "prepared" }, "prepare");
      case "filed":
        return { state: QUEUED, effects: [{ kind: "reask" }, { kind: "resend" }] };
      case "reseal":
        return Outcome.#to({ kind: "unloaded" }, "reseal");
      default:
        return Outcome.#never(answer);
    }
  }

  static #to<R extends Receipted>(this: void, state: State, kind: Bare): Stepped<R> {
    return { state, effects: [{ kind }] };
  }

  static #never(this: void, value: never): never {
    return value;
  }
}
