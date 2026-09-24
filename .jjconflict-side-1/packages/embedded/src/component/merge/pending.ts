import type { Context } from "../../merge/clock.js";
import type { Frame } from "../../merge/frame.js";
import { Known, type Held, type History } from "./history.js";

/**
 * One update's groups laid over a history while it is judged: each frame stands on the ones
 * before it, and nothing reaches the history beneath until the whole update is admitted.
 */
export class Pending implements History {
  readonly #base: History;
  readonly #held = new Map<string, Held>();
  readonly #heights = new Map<string, bigint>();
  readonly #cuts = new Map<string, Context>();
  #epoch: string | undefined;

  constructor(base: History) {
    this.#base = base;
  }

  get epoch(): string | undefined {
    return this.#base.epoch ?? this.#epoch;
  }

  /** Hold one judged frame; `height` is `undefined` for a frame withheld until its context arrives. */
  place(
    frame: Frame,
    height: bigint | undefined,
    depths: ReadonlyMap<string, number> = new Map(),
  ): Known {
    this.#epoch ??= frame.group.epoch;
    const known = Known.of(frame, depths);
    this.#held.set(frame.group.id, { known, withheld: height === undefined });
    if (height !== undefined) {
      this.#heights.set(frame.group.id, height);
      this.#cuts.set(frame.group.id, frame.context);
    }
    return known;
  }

  held(groupId: string): Held | undefined {
    return this.#held.get(groupId) ?? this.#base.held(groupId);
  }

  height(groupId: string): bigint | undefined {
    return this.#heights.get(groupId) ?? this.#base.height(groupId);
  }

  get cut(): ((groupId: string) => Context | undefined) | undefined {
    const base = this.#base.cut?.bind(this.#base);
    if (base === undefined) return undefined;
    return (groupId) => this.#cuts.get(groupId) ?? base(groupId);
  }
}
