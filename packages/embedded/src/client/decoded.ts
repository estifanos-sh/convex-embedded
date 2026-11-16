import type { Spot } from "../lib/reader";

/** A value the core returned, with where each file URL it names stands in it. */
export class Decoded {
  constructor(
    readonly value: unknown,
    readonly spots: readonly Spot[],
  ) {}
}
