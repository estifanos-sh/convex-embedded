import type { TransactionMetrics } from "convex/server";
import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import { Limit } from "../lib/limit";
import { Crossed } from "./crossed";
import type { Nested } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Nested} */
export const sampleValidator = () =>
  v.object({ used: v.array(v.number()), remaining: v.array(v.number()) });
export type Sample = Infer<ReturnType<typeof sampleValidator>>;

/** {@link Nested} */
export const tapeValidator = () => v.array(v.number());
export const tapeCrossing = new Crossed(tapeValidator);
export type Tape = number[];

/** {@link Nested} */
type State =
  | {
      readonly kind: "recorded";
      readonly tape: Tape;
      last: readonly number[];
      still: boolean;
      past?: number;
    }
  | {
      readonly kind: "replayed";
      readonly tape: Tape;
      last: readonly number[];
      at: number;
      left: number;
    };

/** {@link Nested} */
export class Readings {
  #state: State;

  constructor(seen: Sample | undefined, replayed?: Tape) {
    const last =
      seen === undefined
        ? Array.from({ length: Limit.METRICS.length * 2 }, () => 0)
        : [...seen.used, ...seen.remaining];
    this.#state =
      replayed === undefined
        ? { kind: "recorded", tape: [], last, still: false }
        : { kind: "replayed", tape: replayed, last, at: 0, left: 0 };
  }

  /** {@link Nested} */
  get tape(): Tape {
    return this.#state.tape;
  }

  /** {@link Nested} */
  get recorded(): Tape | undefined {
    const state = this.#state;
    return state.kind === "recorded" && state.tape.length > 0 ? state.tape : undefined;
  }

  /** {@link Nested} */
  get replayed(): Tape | undefined {
    const state = this.#state;
    return state.kind === "replayed" ? state.tape : undefined;
  }

  /** {@link Nested} */
  get past(): number | undefined {
    return this.#state.kind === "recorded" ? this.#state.past : undefined;
  }

  /** {@link Nested} */
  passed(bytes: number): void {
    const state = this.#state;
    if (state.kind === "recorded") state.past = Math.max(state.past ?? 0, bytes);
  }

  /** {@link Nested} */
  async read(read: () => Promise<TransactionMetrics>): Promise<TransactionMetrics> {
    const metrics = await read();
    const state = this.#state;
    const width = Limit.METRICS.length;
    if (state.kind === "recorded") {
      const counts = [
        ...Limit.METRICS.map((metric) => metrics[metric].used),
        ...Limit.METRICS.map((metric) => metrics[metric].remaining),
      ];
      const deltas: number[] = [];
      let mask = 0;
      for (let at = 0; at < width * 2; at += 1) {
        const moved = at < width ? 0 : (counts[at - width] ?? 0) - (state.last[at - width] ?? 0);
        const delta = (counts[at] ?? 0) - (state.last[at] ?? 0) + moved;
        if (delta === 0) continue;
        mask += 2 ** at;
        deltas.push(delta);
      }
      const end = state.tape.length - 1;
      if (mask !== 0) state.tape.push(mask, ...deltas);
      else if (!state.still) state.tape.push(0);
      else
        state.tape[end] = (state.tape[end] === 0 ? Readings.#RUN + 1 : (state.tape[end] ?? 0)) + 1;
      state.still = mask === 0;
      state.last = counts;
      return metrics;
    }
    if (state.left > 0) {
      state.left -= 1;
      return Readings.#answered(metrics, state.last);
    }
    const head = state.tape[state.at];
    if (head === undefined || head < 0)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "a nested query's run again read metrics its first run did not.",
      );
    state.at += 1;
    if (head > Readings.#RUN) {
      state.left = head - Readings.#RUN - 1;
      return Readings.#answered(metrics, state.last);
    }
    const counts: number[] = [];
    for (let bit = 0; bit < width * 2; bit += 1) {
      let delta = 0;
      if (Math.floor(head / 2 ** bit) % 2 === 1) {
        delta = state.tape[state.at] ?? 0;
        state.at += 1;
      }
      const moved = bit < width ? 0 : (counts[bit - width] ?? 0) - (state.last[bit - width] ?? 0);
      counts.push((state.last[bit] ?? 0) + delta - moved);
    }
    state.last = counts;
    return Readings.#answered(metrics, counts);
  }

  /** {@link Nested} */
  static readonly #RUN = 2 ** (Limit.METRICS.length * 2);

  static #answered(
    this: void,
    metrics: TransactionMetrics,
    counts: readonly number[],
  ): TransactionMetrics {
    const width = Limit.METRICS.length;
    const out = { ...metrics };
    for (const [at, metric] of Limit.METRICS.entries())
      out[metric] = { used: counts[at] ?? 0, remaining: counts[width + at] ?? 0 };
    return out;
  }

  /** {@link Nested} */
  nested(): { readonly tape?: Tape; readonly at: number } {
    const state = this.#state;
    if (state.kind === "recorded") {
      state.still = false;
      return { at: state.tape.length };
    }
    const head = state.tape[state.at];
    if (state.left > 0 || head === undefined || head >= 0)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "a nested query's run again called a query its first run did not.",
      );
    const from = state.at + 1;
    state.at = from - head - 1;
    return { tape: state.tape.slice(from, state.at), at: from - 1 };
  }

  /** {@link Nested} */
  took(child: Tape, at: number): void {
    const state = this.#state;
    if (state.kind !== "recorded") return;
    state.still = false;
    const after = state.tape.splice(at);
    state.tape.push(-(child.length + 1));
    for (const word of child) state.tape.push(word);
    for (const word of after) state.tape.push(word);
  }
}
