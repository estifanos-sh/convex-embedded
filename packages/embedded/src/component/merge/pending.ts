import type { Context, Paths } from "../../merge/clock.js";
import type { Frame } from "../../merge/frame.js";
import { type Known, type Held, type History, knownOf } from "./history.js";

/**
 * One update's groups laid over a history while it is judged: each frame stands on the ones
 * before it, and nothing reaches the history beneath until the whole update is admitted.
 */
export class Pending implements History {
  readonly #base: History;
  readonly #held = new Map<string, Held>();
  readonly #heights = new Map<string, bigint>();
  readonly #cuts = new Map<string, Context>();

  constructor(base: History) {
    this.#base = base;
  }

  get lineage(): string {
    return this.#base.lineage;
  }

  get epoch(): string {
    return this.#base.epoch;
  }

  /** Hold one judged frame; `height` is `undefined` for a frame withheld until its context arrives. */
  place(
    frame: Frame,
    placed: { readonly height: bigint; readonly context: Context } | undefined,
    depths: ReadonlyMap<string, number> = new Map(),
  ): Known {
    const known = knownOf(frame, depths);
    this.#held.set(frame.group.id, { known, withheld: placed === undefined });
    if (placed !== undefined) {
      this.#heights.set(frame.group.id, placed.height);
      this.#cuts.set(frame.group.id, placed.context);
    }
    return known;
  }

  held(groupId: string): Held | undefined {
    return this.#held.get(groupId) ?? this.#base.held(groupId);
  }

  height(groupId: string): bigint | undefined {
    return this.#heights.get(groupId) ?? this.#base.height(groupId);
  }

  get paths(): Paths {
    return this.#base.paths;
  }

  cut(groupId: string): Context | undefined {
    return this.#cuts.get(groupId) ?? this.#base.cut(groupId);
  }
}
