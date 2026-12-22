/**
 * A history: one row's collaborative field of one kind, started from a seed of `size` items,
 * written by 2 or 3 devices and from outside, as a list of steps drawn from a seed and replayed
 * from it alone. A step's choices are fractions, resolved against whatever view it lands on, so
 * deleting steps or devices (the shrinker) leaves every other step meaningful.
 */
import type { Kind } from "./model";

export type Step =
  /** A device writes over its own view: an insert, delete or set at fraction `at`. Its replayed
   * handler, `run`, writes what the record's ops render (below 0.7), that and a write of its own
   * drawn from the same fraction (below 0.9), or leaves the value it read: either of the last two
   * a correction ({@link Handler}). */
  | {
      readonly t: "write";
      readonly d: number;
      readonly pick: number;
      readonly at: number;
      readonly run?: number;
    }
  /** A device's unsent records go in one push, its check reading `stale` versions back; `raced`, a
   * plain write that commits after the device found its records keyed and before its push does. */
  | {
      readonly t: "push";
      readonly d: number;
      readonly stale: number;
      readonly raced?: { readonly pick: number; readonly at: number };
      /** Each record's run ends after it, the call preparing every later record again before the
       * next run, as a shared run does whose records each render a field the next names
       * (docs/spec/mutations/replay.yaml, Runs). */
      readonly ahead?: true;
      /** Another device's push whose transaction begins on the snapshot this one began on and
       * commits after it, two writers of the field at once (docs/spec/fields/log.yaml, Hold). */
      readonly with?: number;
    }
  /** A device writes and pushes at once, its handler refusing the write (unauthorised). */
  | { readonly t: "refuse"; readonly d: number; readonly pick: number; readonly at: number }
  /** A server mutation writes the field through the component's hosted path, and at `also` a
   * second edit of the same write, far from the first. */
  | {
      readonly t: "hosted";
      readonly pick: number;
      readonly at: number;
      readonly stale: number;
      readonly also?: number;
    }
  /** A write the component never saw: the row moved plainly, adopted by the next reader. */
  | { readonly t: "plain"; readonly pick: number; readonly at: number }
  /** The settle: the field's log folded into its head until idle, the row taking its value. */
  | { readonly t: "settle" }
  /** A device online reads the deployment's state as its new view. */
  | { readonly t: "sync"; readonly d: number }
  | { readonly t: "offline"; readonly d: number }
  | { readonly t: "online"; readonly d: number };

export interface History {
  readonly seed: number;
  readonly kind: Kind;
  readonly size: number;
  readonly devices: number;
  readonly steps: readonly Step[];
  /** The field unstarted when the history begins: the devices seed it from the row and their
   * first writes wait for its log (docs/spec/fields/log.yaml, Unlanded); otherwise an earlier
   * history started it from the seed value and every device landed it. */
  readonly unstarted: boolean;
  /** The row's first value names its list and tree items by `_id`, but every fourth, as a plain
   * write copying a value read from another field does: the field's first state keeps each
   * (docs/spec/fields/merge.yaml, Born). */
  readonly named?: boolean;
  /** How many keys a map draws from: four where unnamed, else {@link WIDE}'s as drawn; the growth
   * sweep grows it. */
  readonly keys?: number;
}

/** The keys a wide map draws from, past four: 16 and 64 keys of 128 characters, the second past a
 * chunk's bound in one map. */
const WIDE = [16, 64] as const;

/** splitmix32: one seed, one stream. */
export class Random {
  #state: number;

  constructor(seed: number) {
    this.#state = seed >>> 0;
  }

  next(): number {
    this.#state = (this.#state + 0x9e3779b9) >>> 0;
    let z = this.#state;
    z = Math.imul(z ^ (z >>> 16), 0x85ebca6b) >>> 0;
    z = Math.imul(z ^ (z >>> 13), 0xc2b2ae35) >>> 0;
    return ((z ^ (z >>> 16)) >>> 0) / 0x1_0000_0000;
  }
}

/** What a record's replayed handler writes of its field ({@link Step} `write`'s `run`). */
export type Handler =
  | { readonly kind: "as" }
  | { readonly kind: "more"; readonly pick: number; readonly at: number }
  | { readonly kind: "kept" };

export function decodeHandler(run: number | undefined): Handler {
  if (run === undefined || run < 0.7) return { kind: "as" };
  if (run >= 0.9) return { kind: "kept" };
  const scaled = (run - 0.7) / 0.2;
  return { kind: "more", pick: scaled, at: (scaled * 7.31) % 1 };
}

export class Histories {
  static line(this: void, step: Step): string {
    const f = (n: number): string => n.toFixed(3);
    switch (step.t) {
      case "write":
        return `write d${step.d + 1} pick=${f(step.pick)} at=${f(step.at)} run=${decodeHandler(step.run).kind}`;
      case "refuse":
        return `refuse d${step.d + 1} pick=${f(step.pick)} at=${f(step.at)}`;
      case "push":
        return `push d${step.d + 1} stale=${step.stale}${step.raced === undefined ? "" : ` raced by plain pick=${f(step.raced.pick)} at=${f(step.raced.at)}`}${step.ahead === true ? " runs of one" : ""}${step.with === undefined ? "" : ` with d${step.with + 1} beside`}`;
      case "hosted":
        return `hosted pick=${f(step.pick)} at=${f(step.at)} stale=${step.stale}${step.also === undefined ? "" : ` also=${f(step.also)}`}`;
      case "plain":
        return `plain pick=${f(step.pick)} at=${f(step.at)}`;
      case "settle":
        return "settle";
      default:
        return `${step.t} d${step.d + 1}`;
    }
  }
}
