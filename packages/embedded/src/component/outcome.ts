import { hostedError } from "../lib/error";
import type { Settled } from "./sequenced/answers";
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
import type { Closed, Settles, Stub, Untyped } from "../../../../docs/spec/sync/push.yaml";
import type {
  Reclaimed,
  Rotate,
  Settled as Rotated,
} from "../../../../docs/spec/sync/reclaim.yaml";
import type { Forgotten } from "../../../../docs/spec/sync/reset.md";
import type { Reconcile } from "../../../../docs/spec/storage/outbox.md";
import type { Front } from "../../../../docs/spec/fields/conflicts.yaml";

/** How an applied record's run wrote its collaborative fields. */
export type Verdict = "merge" | "head" | "none";

/** A refusal's typed code: `EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`, `EMBEDDED_REPLAY_RECLAIMED`. */
export type Code = "rejected" | "inadmissible" | "reclaimed";

/** How the deployment answers a record, as the wire spells it ({@link VerdictLaw}). */
export type Answer = Settled | "reclaimed" | "acked" | "out-of-order" | "clock" | "unbound";

/** Where a record's counter stands against its replica's admission row. */
export type Position =
  | { readonly kind: "retired" }
  | { readonly kind: "other" }
  | { readonly kind: "receipted"; readonly receipt: Settled }
  | { readonly kind: "next" }
  | { readonly kind: "past" };

/** What the deployment admits a record on. */
export interface Admit {
  readonly bound: boolean;
  readonly after: boolean;
  readonly position: Position;
  readonly behind: boolean;
  readonly stale: boolean;
}

/** What the deployment's run of an admitted record did. */
export type Ran =
  | { readonly kind: "wrote"; readonly verdict: Verdict }
  | { readonly kind: "threw"; readonly fits: boolean }
  | { readonly kind: "limit" };

export type Event =
  | { readonly kind: "send"; readonly over: boolean }
  | { readonly kind: "admit"; readonly admit: Admit }
  | { readonly kind: "ran"; readonly ran: Ran }
  | { readonly kind: "deliver"; readonly gap: boolean; readonly asked: boolean }
  | { readonly kind: "lose" }
  | { readonly kind: "fail"; readonly alone: boolean }
  | { readonly kind: "close"; readonly alone: boolean }
  | { readonly kind: "replay" }
  | { readonly kind: "rotate" };

/** What a record goes as ({@link Stub}, {@link Untyped}). */
export type Entry = "pushed" | "stub" | "oversize";

export type Wire =
  | { readonly kind: "sent" }
  | { readonly kind: "running" }
  | { readonly kind: "answered"; readonly answer: Answer };

export type State =
  | { readonly kind: "queued" }
  | { readonly kind: "stub" }
  | { readonly kind: "wire"; readonly entry: Entry; readonly wire: Wire }
  | { readonly kind: "applied"; readonly verdict: Verdict }
  | { readonly kind: "refused"; readonly code: Code }
  | { readonly kind: "forgotten" }
  | { readonly kind: "ended" };

export type Effect =
  | { readonly kind: "apply"; readonly verdict: Verdict }
  | { readonly kind: "archive"; readonly code: Code }
  | {
      readonly kind:
        | "admitted"
        | "receipt"
        | "register"
        | "reclaim"
        | "reclock"
        | "resend"
        | "unbind"
        | "unask"
        | "forget"
        | "stub"
        | "oversize"
        | "push"
        | "halve"
        | "end"
        | "replay"
        | "rename";
    };

/** A step: the state it leads to and its effects, in order. */
export interface Stepped {
  readonly state: State;
  readonly effects: readonly Effect[];
}

const QUEUED: State = { kind: "queued" };

/**
 * A record's outcome, from the moment it is sent until it is applied, refused typed and kept, or
 * replayed: one state union and one total step, the deployment's port of
 * `lean/Embedded/Outcome.lean` (the device's is `crates/remote/src/driver/outcome.rs`), held to it
 * by `node packages/embedded/bench/run.ts --race trace --domain outcome`. The deployment takes a
 * record's admission and its run ({@link Bound}, {@link Counter}, {@link Clock}, {@link Resend},
 * {@link Asked}, {@link Rotated}, {@link Front}, {@link Oversized}); the device's answer, entries,
 * failures, closes, replays and rotations ({@link Settles}, {@link Unbound}, {@link Untyped},
 * {@link Closed}, {@link Forgotten}, {@link Reconcile}, {@link Rotate}, {@link Reclaimed}) are the
 * model's, held here so the trace replays the whole machine. An event a state does not take
 * changes nothing and does nothing.
 */
export class Outcome {
  /** {@link Bound}: a push under another identity than its replica's, whatever else holds. */
  static readonly UNBOUND: Admit = {
    bound: false,
    after: false,
    position: { kind: "next" },
    behind: false,
    stale: false,
  };

  /** {@link Rotated}: a record of a call that answered one before it reclaimed. */
  static readonly AFTER: Admit = { ...Outcome.UNBOUND, bound: true, after: true };

  constructor(readonly state: State) {}

  /** The answer a record that does not run is given on `admit`. */
  static told(this: void, admit: Admit): Answer {
    const answer = Outcome.admit(admit);
    if (answer === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A record that does not run was admitted to run.");
    return answer;
  }

  /** The answer the deployment gives a sent record admitted on `admit`; none when it runs. */
  static admit(this: void, admit: Admit): Answer | undefined {
    const { state } = new Outcome({ kind: "wire", entry: "pushed", wire: { kind: "sent" } }).step({
      kind: "admit",
      admit,
    });
    return state.kind === "wire" && state.wire.kind === "answered" ? state.wire.answer : undefined;
  }

  /** {@link Rotated}, {@link Asked}: whether a call answers every record after one answered
   * `answer` out of order ({@link AFTER}): the device, delivered it, reclaims its replica, or
   * pushes the asked record and every later one whole. */
  static cuts(this: void, answer: Answer, asked: boolean): boolean {
    const { effects } = new Outcome({
      kind: "wire",
      entry: "pushed",
      wire: { kind: "answered", answer },
    }).step({ kind: "deliver", gap: false, asked });
    return effects.some(({ kind }) => kind === "reclaim" || kind === "unask");
  }

  /** The outcome a receipt keeps of an admitted record's run: the answer its step gives. */
  static ran(this: void, ran: Ran): Settled {
    return Outcome.#run(ran);
  }

  step(event: Event): Stepped {
    const { state } = this;
    switch (state.kind) {
      case "queued":
        switch (event.kind) {
          case "send":
            return event.over
              ? Outcome.#to({ kind: "wire", entry: "oversize", wire: { kind: "sent" } }, "oversize")
              : Outcome.#to({ kind: "wire", entry: "pushed", wire: { kind: "sent" } }, "push");
          case "replay":
            return Outcome.#to(QUEUED, "replay");
          case "rotate":
            return Outcome.#to(QUEUED, "rename");
          default:
            return this.#same;
        }
      case "stub":
        switch (event.kind) {
          case "send":
            return Outcome.#to({ kind: "wire", entry: "stub", wire: { kind: "sent" } }, "stub");
          case "replay":
            return Outcome.#to(QUEUED, "replay");
          case "rotate":
            return Outcome.#to(QUEUED, "rename");
          default:
            return this.#same;
        }
      case "wire":
        return this.#wire(state.entry, state.wire, event);
      case "forgotten":
        return event.kind === "replay" ? Outcome.#to(QUEUED, "replay") : this.#same;
      case "ended":
        switch (event.kind) {
          case "replay":
            return Outcome.#to(QUEUED, "replay");
          case "rotate":
            return Outcome.#to(QUEUED, "rename");
          default:
            return this.#same;
        }
      case "applied":
      case "refused":
        return this.#same;
      default:
        return Outcome.#never(state);
    }
  }

  get #same(): Stepped {
    return { state: this.state, effects: [] };
  }

  #wire(entry: Entry, wire: Wire, event: Event): Stepped {
    switch (event.kind) {
      case "admit":
        return wire.kind === "sent" ? Outcome.#admitted(entry, event.admit) : this.#same;
      case "ran":
        return wire.kind === "running"
          ? Outcome.#to(
              { kind: "wire", entry, wire: { kind: "answered", answer: Outcome.#run(event.ran) } },
              "receipt",
            )
          : this.#same;
      case "deliver":
        return wire.kind === "answered"
          ? Outcome.#delivered(wire.answer, event.gap, event.asked)
          : this.#same;
      case "lose":
        return wire.kind === "answered"
          ? { state: { kind: "wire", entry, wire: { kind: "sent" } }, effects: [] }
          : this.#same;
      case "fail":
        if (entry === "stub") return Outcome.#to({ kind: "ended" }, "end");
        return event.alone ? Outcome.#to({ kind: "stub" }, "stub") : Outcome.#to(QUEUED, "halve");
      case "close":
        if (entry === "stub") return { state: { kind: "stub" }, effects: [] };
        return event.alone ? { state: QUEUED, effects: [] } : Outcome.#to(QUEUED, "halve");
      case "replay":
        return Outcome.#to(QUEUED, "replay");
      case "send":
      case "rotate":
        return this.#same;
      default:
        return Outcome.#never(event);
    }
  }

  /** {@link Bound}, {@link Counter}, {@link Clock}, {@link Resend}, {@link Rotated}, {@link Front},
   * {@link Stub}: a stub is refused unrun, spending its counter. */
  static #admitted(this: void, entry: Entry, admit: Admit): Stepped {
    const answered = (answer: Answer, ...effects: Effect[]): Stepped => ({
      state: { kind: "wire", entry, wire: { kind: "answered", answer } },
      effects,
    });
    if (!admit.bound) return answered("unbound");
    if (admit.after) return answered("out-of-order");
    const { position } = admit;
    switch (position.kind) {
      case "retired":
        return answered("acked");
      case "other":
        return answered("reclaimed");
      case "receipted":
        return answered(position.receipt);
      case "past":
        return answered("out-of-order");
      case "next":
        if (admit.behind) return answered("clock");
        if (admit.stale) return answered("reclaimed");
        switch (entry) {
          case "pushed":
            return Outcome.#to({ kind: "wire", entry, wire: { kind: "running" } }, "admitted");
          case "stub":
            return answered("rejected", { kind: "receipt" });
          case "oversize":
            return answered("limitExceeded", { kind: "receipt" });
          default:
            return Outcome.#never(entry);
        }
      default:
        return Outcome.#never(position);
    }
  }

  /** {@link VerdictLaw}, {@link Oversized} */
  static #run(this: void, ran: Ran): Settled {
    switch (ran.kind) {
      case "wrote":
        return ran.verdict;
      case "threw":
        return ran.fits ? "rejected" : "limitExceeded";
      case "limit":
        return "limitExceeded";
      default:
        return Outcome.#never(ran);
    }
  }

  /** {@link Settles}, {@link Unbound}, {@link Asked}, {@link Forgotten}, {@link Reclaimed} */
  static #delivered(this: void, answer: Answer, gap: boolean, asked: boolean): Stepped {
    const registered = (effect: Effect): Effect[] =>
      asked ? [effect] : [{ kind: "register" }, effect];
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
      case "limitExceeded": {
        const code = answer === "rejected" ? "rejected" : "inadmissible";
        return { state: { kind: "refused", code }, effects: registered({ kind: "archive", code }) };
      }
      case "out-of-order":
        if (asked) return Outcome.#to(QUEUED, "unask");
        return gap ? Outcome.#to({ kind: "forgotten" }, "forget") : Outcome.#to(QUEUED, "resend");
      case "clock":
        return Outcome.#to(QUEUED, asked ? "unask" : "reclock");
      case "unbound":
        return Outcome.#to(QUEUED, asked ? "unask" : "unbind");
      default:
        return Outcome.#never(answer);
    }
  }

  static #to(
    this: void,
    state: State,
    kind: Exclude<Effect["kind"], "apply" | "archive">,
  ): Stepped {
    return { state, effects: [{ kind }] };
  }

  static #never(this: void, value: never): never {
    return value;
  }
}
