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
import type { Closed, Lost, Settles, Stub, Untyped } from "../../../../docs/spec/sync/push.yaml";
import type {
  Reclaimed,
  Rotate,
  Settled as Rotated,
  Taken,
} from "../../../../docs/spec/sync/reclaim.yaml";
import type { Forgotten } from "../../../../docs/spec/sync/reset.md";
import type { Reconcile } from "../../../../docs/spec/storage/outbox.md";
import type { Front } from "../../../../docs/spec/fields/conflicts.yaml";
import type { Holding, Owed } from "../../../../docs/spec/fields/log.yaml";

/** How an applied record's run wrote its collaborative fields. */
export type Verdict = "merge" | "head" | "none";

/** A refusal's typed code: `EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`, `EMBEDDED_REPLAY_RECLAIMED`. */
export type Code = "rejected" | "inadmissible" | "reclaimed";

/** How the deployment refuses a record, as its receipt keeps it. */
export type Refusal = Exclude<Settled, Verdict>;

/**
 * How the deployment answers a record, as the wire spells it ({@link VerdictLaw}, {@link Taken}).
 */
export type Answer =
  | Settled
  | "reclaimed"
  | "acked"
  | "out-of-order"
  | "clock"
  | "unbound"
  | "taken"
  | "held";

/** What holds a receipted record's outcome: a receipt, or in the model its outcome alone. */
export interface Receipted {
  readonly outcome: Settled;
}

/**
 * What the deployment admits a record on, one case for each its facts decide, in their order
 * ({@link Bound}, {@link Rotated}, {@link Counter}, {@link Resend}, {@link Clock}, {@link Front},
 * {@link Taken}): its push under another identity, a record of its call answered past it, its
 * counter retired, its receipt holding another claim of its seed or another record's seed, its
 * receipt, past the next counter, or at the next counter minting below its replica's clock, with a
 * stale stamp, or as it should.
 */
export type Admit<R extends Receipted = Receipted> =
  | {
      readonly kind:
        | "unbound"
        | "after"
        | "retired"
        | "other"
        | "taken"
        | "past"
        | "behind"
        | "stale"
        | "next";
    }
  | { readonly kind: "receipted"; readonly receipt: R };

/** What the deployment's run of an admitted record did ({@link VerdictLaw}, {@link Oversized}). */
export type Ran =
  | { readonly kind: "wrote"; readonly verdict: Verdict }
  | { readonly kind: "threw" | "oversized" | "limit" };

/** `hold`: the trial of a record's rows' hold did not hold them, refused none of its own, and their
 * backlog is smaller than its last `held` answer's ({@link Holding}); `pass`: its row's owed key is
 * answered ({@link Owed}). */
export type Event<R extends Receipted = Receipted> =
  | {
      readonly kind: "send" | "ask" | "past" | "lose" | "replay" | "rotate" | "hold" | "pass";
    }
  | { readonly kind: "admit"; readonly admit: Admit<R> }
  | { readonly kind: "ran"; readonly ran: Ran }
  | { readonly kind: "deliver"; readonly gap: boolean }
  | { readonly kind: "fail" | "close"; readonly alone: boolean };

/** What a record goes as ({@link Stub}, {@link Untyped}, {@link Asked}). */
export type Entry = "pushed" | "asked" | "stub" | "oversize";

export type Wire =
  | { readonly kind: "sent" | "running" }
  | { readonly kind: "answered"; readonly answer: Answer };

/** `waiting`: held unsent, and every record after it, on its row's owed key ({@link Holding}). */
export type State =
  | { readonly kind: "queued" | "stub" | "forgotten" | "ended" | "waiting" }
  | { readonly kind: "wire"; readonly entry: Entry; readonly wire: Wire }
  | { readonly kind: "applied"; readonly verdict: Verdict }
  | { readonly kind: "refused"; readonly code: Code };

/** What the deployment does with a sent record on its admission: answers it unrun, from its
 * receipt ({@link Lost}) or `clock` with its replica's clock, runs it, or refuses it unrun with
 * `outcome`, spending its counter. */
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
        | "register"
        | "reclaim"
        | "remint"
        | "reclock"
        | "resend"
        | "unbind"
        | "unask"
        | "forget"
        | "stub"
        | "ask"
        | "oversize"
        | "push"
        | "halve"
        | "end"
        | "replay"
        | "rename"
        | "owe";
    };

/** A step: the state it leads to and its effects, in order. */
export interface Stepped<R extends Receipted = Receipted> {
  readonly state: State;
  readonly effects: readonly Effect<R>[];
}

type Bare = Exclude<Effect["kind"], "answer" | "receipted" | "refuse" | "apply" | "archive">;

const QUEUED: State = { kind: "queued" };
const STUB: State = { kind: "stub" };

/**
 * A record's outcome, from the moment it is sent until it is applied, refused typed and kept, or
 * replayed: one state union and one total step, the deployment's port of
 * `lean/Embedded/Outcome.lean` (the device's is `crates/remote/src/driver/outcome.rs`), held to it
 * by `node packages/embedded/bench/run.ts --race trace --domain outcome`. The deployment takes a
 * record's admission and its run ({@link Bound}, {@link Counter}, {@link Clock}, {@link Resend},
 * {@link Asked}, {@link Rotated}, {@link Front}, {@link Oversized}); the device's answer, entries,
 * failures, closes, replays and rotations ({@link Settles}, {@link Unbound}, {@link Untyped},
 * {@link Closed}, {@link Forgotten}, {@link Reconcile}, {@link Rotate}, {@link Reclaimed},
 * {@link Taken}) are the
 * model's, held here so the trace replays the whole machine. A caller performs what a step
 * returns and decides nothing it decided. An event a state does not take changes nothing and does
 * nothing.
 */
export class Outcome {
  constructor(readonly state: State) {}

  /** What the deployment does with a record sent as `entry` on `admit`. */
  static admit<R extends Receipted>(this: void, entry: Entry, admit: Admit<R>): Admitted<R> {
    return Outcome.#admitted(entry, admit).effect;
  }

  /** The answer the deployment gives unrun on `admit`, a fact that runs nothing. */
  static told(this: void, admit: Admit<never>): Answer {
    const admitted = Outcome.admit<never>("pushed", admit);
    switch (admitted.kind) {
      case "answer":
        return admitted.answer;
      default:
        throw hostedError("EMBEDDED_INVARIANT", "A record that does not run was admitted to run.");
    }
  }

  /** {@link Stub}, {@link Untyped}: the outcome a record sent as `entry` is refused unrun with. */
  static refusal(this: void, entry: "stub" | "oversize"): Refusal {
    const admitted = Outcome.admit(entry, { kind: "next" });
    switch (admitted.kind) {
      case "refuse":
        return admitted.outcome;
      default:
        throw hostedError("EMBEDDED_INVARIANT", "A stub was admitted to run.");
    }
  }

  /** What a run refused with `error` did: threw, or crossed a limit. */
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

  /** The outcome a receipt keeps of an admitted record's run. */
  static ran(this: void, ran: Ran): Settled {
    switch (ran.kind) {
      case "wrote":
        return ran.verdict;
      case "threw":
        return "rejected";
      case "oversized":
      case "limit":
        return "limitExceeded";
      default:
        return Outcome.#never(ran);
    }
  }

  /** {@link Rotated}, {@link Asked}, {@link Taken}: whether a call cuts every record after one
   * that went as `entry` and was answered `answer`: the device, delivered it, reclaims its
   * replica, re-mints it and every later one under a fresh writer, or pushes the asked record and
   * every later one whole. */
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
            return Outcome.#to({ kind: "wire", entry: "pushed", wire: { kind: "sent" } }, "push");
          case "ask":
            return Outcome.#to({ kind: "wire", entry: "asked", wire: { kind: "sent" } }, "ask");
          default:
            return this.#rest(event);
        }
      case "stub":
        switch (event.kind) {
          case "send":
          case "ask":
            return Outcome.#to({ kind: "wire", entry: "stub", wire: { kind: "sent" } }, "stub");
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
      case "waiting":
        return event.kind === "pass" ? Outcome.#to(QUEUED, "resend") : this.#rest(event);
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

  /** A resting record: replayed, or renamed by a rotation. */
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
            return entry === "pushed"
              ? Outcome.#to({ kind: "wire", entry: "oversize", wire }, "oversize")
              : this.#same();
          case "admit": {
            const { state, effect } = Outcome.#admitted(entry, event.admit);
            return { state, effects: [effect] };
          }
          default:
            return this.#same();
        }
      case "running":
        switch (event.kind) {
          case "ran":
            return Outcome.#to(
              { kind: "wire", entry, wire: { kind: "answered", answer: Outcome.ran(event.ran) } },
              "receipt",
            );
          case "hold":
            return {
              state: { kind: "wire", entry, wire: { kind: "answered", answer: "held" } },
              effects: [{ kind: "answer", answer: "held" }],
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

  /** {@link Untyped}: a stub's failure ends replication; another's alone owes its stub, and
   * with others halves the calls. */
  static #failed<R extends Receipted>(this: void, entry: Entry, alone: boolean): Stepped<R> {
    switch (entry) {
      case "stub":
        return Outcome.#to({ kind: "ended" }, "end");
      default:
        return alone ? Outcome.#to(STUB, "stub") : Outcome.#to(QUEUED, "halve");
    }
  }

  /** {@link Closed}: a stub stays owed; a call of one record goes again as it was, a call of
   * more halves. */
  static #closed<R extends Receipted>(this: void, entry: Entry, alone: boolean): Stepped<R> {
    switch (entry) {
      case "stub":
        return { state: STUB, effects: [] };
      default:
        return alone ? { state: QUEUED, effects: [] } : Outcome.#to(QUEUED, "halve");
    }
  }

  /** {@link Bound}, {@link Counter}, {@link Clock}, {@link Resend}, {@link Asked},
   * {@link Rotated}, {@link Front}, {@link Stub}: an ask runs nothing and is answered past the
   * counters admitted; a stub is refused unrun, spending its counter. */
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
      case "other":
        return Outcome.#told(entry, "reclaimed");
      case "taken":
        return Outcome.#told(entry, "taken");
      case "receipted":
        return Outcome.#answered(entry, admit.receipt.outcome, {
          kind: "receipted",
          receipt: admit.receipt,
        });
      default:
        switch (entry) {
          case "asked":
            return Outcome.#told(entry, "out-of-order");
          default:
            return Outcome.#fresh(entry, admit.kind);
        }
    }
  }

  /** A record at its replica's next counter, not an ask. */
  static #fresh<R extends Receipted>(
    this: void,
    entry: Exclude<Entry, "asked">,
    fact: "behind" | "stale" | "next",
  ): { readonly state: State; readonly effect: Admitted<R> } {
    switch (fact) {
      case "behind":
        return Outcome.#answered(entry, "clock", { kind: "clocked" });
      case "stale":
        return Outcome.#told(entry, "reclaimed");
      case "next":
        switch (entry) {
          case "pushed":
            return {
              state: { kind: "wire", entry, wire: { kind: "running" } },
              effect: { kind: "admitted" },
            };
          case "stub":
            return Outcome.#answered(entry, "rejected", { kind: "refuse", outcome: "rejected" });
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

  /** {@link Settles}, {@link Unbound}, {@link Asked}, {@link Forgotten}, {@link Reclaimed},
   * {@link Taken}: an asked record registers nothing, an answer that does not admit it pushes it
   * whole from then on, and a record the deployment did not settle goes again with every later
   * one, under a fresh writer where its counter holds another record. */
  static #delivered<R extends Receipted>(
    this: void,
    entry: Entry,
    answer: Answer,
    gap: boolean,
  ): Stepped<R> {
    const asked = entry === "asked";
    const registered = (effect: Effect<R>): Effect<R>[] =>
      asked ? [effect] : [{ kind: "register" }, effect];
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
          effects: registered({ kind: "apply", verdict: answer }),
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
          effects: registered({ kind: "archive", code: "rejected" }),
        };
      case "limitExceeded":
        return {
          state: { kind: "refused", code: "inadmissible" },
          effects: registered({ kind: "archive", code: "inadmissible" }),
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
      case "held":
        return { state: { kind: "waiting" }, effects: [{ kind: "owe" }] };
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
