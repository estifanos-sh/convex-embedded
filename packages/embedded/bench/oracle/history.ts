/**
 * A history: one row's collaborative field of one kind, started from a seed of `size` items,
 * written by 2 or 3 devices and from outside, as a list of steps drawn from a seed and replayed
 * from it alone. A step's choices are fractions, resolved against whatever view it lands on, so
 * deleting steps or devices (the shrinker) leaves every other step meaningful.
 */
import { EmbeddedInvariantError } from "../../src/lib/error";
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
      /** Its run's writes after the hold take every document the transaction has left, so the hold
       * folds none of its fields and their records stay logged for the settle
       * (docs/spec/fields/log.yaml, Hold), which runs once the pushes committed: a plain write
       * before it overwrites those records (docs/spec/fields/log.yaml, Reseeded), which the
       * model does not hold. */
      readonly full?: true;
    }
  /** A device writes and pushes at once, its handler refusing the write (unauthorised). */
  | { readonly t: "refuse"; readonly d: number; readonly pick: number; readonly at: number }
  /** A server mutation writes the field through the component's hosted path. */
  | { readonly t: "hosted"; readonly pick: number; readonly at: number; readonly stale: number }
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

export const SIZES = [0, 5, 40, 400, 3000] as const;
const KINDS: readonly Kind[] = ["text", "list", "tree", "map", "object"];
const STALE = [0, 0, 1, 2, 4] as const;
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

  below(n: number): number {
    return Math.floor(this.next() * n);
  }

  of<T>(items: readonly T[]): T {
    const item = items[this.below(items.length)];
    if (item === undefined) throw new EmbeddedInvariantError("Random.of: no items");
    return item;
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
  static draw(this: void, seed: number): History {
    const random = new Random(seed);
    const kind = random.of(KINDS);
    const roll = random.next();
    const size = roll < 0.15 ? 0 : roll < 0.3 ? 5 : roll < 0.55 ? 40 : roll < 0.8 ? 400 : 3000;
    const devices = 2 + random.below(2);
    const length = 8 + random.below(23);
    const steps: Step[] = [];
    for (let at = 0; at < length; at += 1) {
      const d = random.below(devices);
      const pick = random.next();
      const where = random.next();
      const stale = random.of(STALE);
      const roll = random.next();
      const run = random.next();
      steps.push(
        roll < 0.34
          ? { t: "write", d, pick, at: where, run }
          : roll < 0.54
            ? run < 0.2
              ? { t: "push", d, stale, raced: { pick, at: where } }
              : run < 0.27
                ? { t: "push", d, stale, with: (d + 1) % devices, full: true }
                : run < 0.45
                  ? { t: "push", d, stale, with: (d + 1) % devices }
                  : { t: "push", d, stale }
            : roll < 0.59
              ? { t: "refuse", d, pick, at: where }
              : roll < 0.66
                ? { t: "hosted", pick, at: where, stale }
                : roll < 0.71
                  ? { t: "plain", pick, at: where }
                  : roll < 0.81
                    ? { t: "settle" }
                    : roll < 0.91
                      ? { t: "sync", d }
                      : roll < 0.955
                        ? { t: "offline", d }
                        : { t: "online", d },
      );
    }
    const unstarted = random.next() < 0.25;
    const named = random.next() < 0.25;
    const wide = random.next();
    const keys = wide < 0.2 ? WIDE[1] : wide < 0.45 ? WIDE[0] : undefined;
    return {
      seed,
      kind,
      size,
      devices,
      steps,
      unstarted,
      named,
      ...(keys === undefined ? {} : { keys }),
    };
  }

  /** A history as `replay` takes it: the JSON a shrunk counterexample prints. */
  static decode(this: void, input: unknown): History | undefined {
    if (typeof input !== "object" || input === null) return undefined;
    const field = (key: string): unknown => Reflect.get(input, key);
    const [seed, kind, size, devices, steps] = ["seed", "kind", "size", "devices", "steps"].map(
      field,
    );
    if (typeof seed !== "number" || typeof size !== "number" || typeof devices !== "number")
      return undefined;
    const known = KINDS.find((each) => each === kind);
    if (known === undefined || !Array.isArray(steps)) return undefined;
    const decoded: Step[] = [];
    for (const step of steps) {
      const t: unknown =
        typeof step === "object" && step !== null ? Reflect.get(step, "t") : undefined;
      const number = (key: string): number => {
        const held: unknown = Reflect.get(step, key);
        return typeof held === "number" ? held : 0;
      };
      const d = number("d");
      switch (t) {
        case "write":
          decoded.push({ t, d, pick: number("pick"), at: number("at"), run: number("run") });
          break;
        case "refuse":
          decoded.push({ t, d, pick: number("pick"), at: number("at") });
          break;
        case "push": {
          const raced: unknown = Reflect.get(step, "raced");
          const pick: unknown = typeof raced === "object" ? Reflect.get(Object(raced), "pick") : 0;
          const at: unknown = typeof raced === "object" ? Reflect.get(Object(raced), "at") : 0;
          const ahead = Reflect.get(step, "ahead") === true ? { ahead: true as const } : {};
          const other: unknown = Reflect.get(step, "with");
          const beside = typeof other === "number" ? { with: other } : {};
          const full = Reflect.get(step, "full") === true ? { full: true as const } : {};
          decoded.push(
            typeof raced === "object" && typeof pick === "number" && typeof at === "number"
              ? { t, d, stale: number("stale"), raced: { pick, at }, ...ahead, ...beside, ...full }
              : { t, d, stale: number("stale"), ...ahead, ...beside, ...full },
          );
          break;
        }
        case "hosted":
          decoded.push({ t, pick: number("pick"), at: number("at"), stale: number("stale") });
          break;
        case "plain":
          decoded.push({ t, pick: number("pick"), at: number("at") });
          break;
        case "settle":
          decoded.push({ t });
          break;
        case "sync":
        case "offline":
        case "online":
          decoded.push({ t, d });
          break;
        default:
          return undefined;
      }
    }
    return {
      seed,
      kind: known,
      size,
      devices,
      steps: decoded,
      unstarted: field("unstarted") === true,
      named: field("named") === true,
      ...(typeof field("keys") === "number" ? { keys: Number(field("keys")) } : {}),
    };
  }

  /** `history` without device `gone`, each later device's steps renumbered down. */
  static without(this: void, history: History, gone: number): History {
    const steps = history.steps.flatMap((step): Step[] => {
      if (!("d" in step)) return [step];
      if (step.d === gone) return [];
      const d = step.d > gone ? step.d - 1 : step.d;
      if (step.t !== "push" || step.with === undefined) return [{ ...step, d }];
      const { with: other, ...alone } = step;
      if (other === gone) return [{ ...alone, d }];
      return [{ ...alone, d, with: other > gone ? other - 1 : other }];
    });
    return { ...history, devices: history.devices - 1, steps };
  }

  static line(this: void, step: Step): string {
    const f = (n: number): string => n.toFixed(3);
    switch (step.t) {
      case "write":
        return `write d${step.d + 1} pick=${f(step.pick)} at=${f(step.at)} run=${decodeHandler(step.run).kind}`;
      case "refuse":
        return `refuse d${step.d + 1} pick=${f(step.pick)} at=${f(step.at)}`;
      case "push":
        return `push d${step.d + 1} stale=${step.stale}${step.raced === undefined ? "" : ` raced by plain pick=${f(step.raced.pick)} at=${f(step.raced.at)}`}${step.ahead === true ? " runs of one" : ""}${step.with === undefined ? "" : ` with d${step.with + 1} beside`}${step.full === true ? " its hold full, then its settle" : ""}`;
      case "hosted":
        return `hosted pick=${f(step.pick)} at=${f(step.at)} stale=${step.stale}`;
      case "plain":
        return `plain pick=${f(step.pick)} at=${f(step.at)}`;
      case "settle":
        return "settle";
      default:
        return `${step.t} d${step.d + 1}`;
    }
  }
}
