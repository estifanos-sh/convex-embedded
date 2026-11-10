import { hostedError } from "../lib/error";
import { type Checkpoint, Pending } from "../component/viewed";
import { Frames } from "./frames";
import type { Made } from "../../../../docs/spec/mutations/revisions.yaml";

type Queue = { readonly ordinals: number[]; at: number };

/** {@link Made}: the checkpoints a replay carried that its run has not taken, by their keys. */
export class Checkpoints {
  readonly #carried = new Map<number, Checkpoint>();
  readonly #named = new Map<string, Queue>();
  readonly #placed = new Map<string, Queue>();
  readonly #taken = new Set<number>();
  readonly #frames: Frames<Checkpoint>;

  constructor(checkpoints: readonly Checkpoint[]) {
    this.#frames = new Frames(checkpoints);
    for (const checkpoint of [...checkpoints].sort((a, b) => a.ordinal - b.ordinal)) {
      const { ordinal } = checkpoint;
      if (this.#carried.has(ordinal))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Duplicate revision checkpoint ordinal ${ordinal}.`,
        );
      this.#carried.set(ordinal, checkpoint);
      const { key, place } = Pending.of(checkpoint);
      Checkpoints.#queue(this.#named, key).ordinals.push(ordinal);
      if (place !== undefined) Checkpoints.#queue(this.#placed, place).ordinals.push(ordinal);
    }
  }

  take({ key, place }: Pick<Pending, "key" | "place">): Checkpoint | undefined {
    const named = this.#first(this.#named.get(key));
    const placed = place === undefined ? undefined : this.#first(this.#placed.get(place));
    const ordinal =
      named === undefined || (placed !== undefined && placed < named) ? placed : named;
    if (ordinal === undefined) return undefined;
    this.#taken.add(ordinal);
    return this.#carried.get(ordinal);
  }

  /** The ordinals the run and its nested calls took. */
  get taken(): number[] {
    return [...this.#taken];
  }

  /** A nested call took `ordinals`. */
  drop(ordinals: readonly number[]): void {
    for (const ordinal of ordinals) this.#taken.add(ordinal);
  }

  /** The checkpoints the run's call `key` and its own calls made that the run has not taken. */
  within(key: string): Checkpoint[] {
    return this.#frames.within(key).filter(({ ordinal }) => !this.#taken.has(ordinal));
  }

  #first(queue: Queue | undefined): number | undefined {
    if (queue === undefined) return undefined;
    for (;;) {
      const ordinal = queue.ordinals[queue.at];
      if (ordinal === undefined || !this.#taken.has(ordinal)) return ordinal;
      queue.at++;
    }
  }

  static #queue(this: void, queues: Map<string, Queue>, key: string): Queue {
    const held = queues.get(key);
    if (held !== undefined) return held;
    const queue = { ordinals: [], at: 0 };
    queues.set(key, queue);
    return queue;
  }
}
