import { record } from "../lib/record";

/**
 * A clock at rest, as the deployment keeps it beside a checkpoint so the next import restores it
 * instead of re-deriving every intermediate root. `heights` is indexed like the checkpoint's
 * frames: the height each group was placed at, or `null` for one whose context never resolved.
 * Private to whoever stored it: it is not a wire shape and a checkpoint without one still imports
 * by replay.
 */
export type ClockSnapshot = {
  readonly epoch: string;
  readonly usable: boolean;
  readonly root: string;
  readonly leaves: readonly [actorId: string, counter: string, height: string][];
  readonly heights: readonly (string | null)[];
};

const malformed = (): never => {
  throw new Error("merge checkpoint clock is malformed.");
};

export const ClockSnapshot = {
  /** Stored beside a checkpoint as JSON bytes. */
  encode(clock: ClockSnapshot): ArrayBuffer {
    return new TextEncoder().encode(JSON.stringify(clock)).buffer;
  },

  // The shape is checked; the strings inside are the clock's own to refuse.
  decode(bytes: ArrayBuffer): ClockSnapshot {
    const clock = record(JSON.parse(new TextDecoder().decode(bytes)));
    const { epoch, usable, root, leaves, heights } = clock ?? {};
    if (
      typeof epoch !== "string" ||
      typeof usable !== "boolean" ||
      typeof root !== "string" ||
      !Array.isArray(leaves) ||
      !Array.isArray(heights)
    ) {
      return malformed();
    }
    return {
      epoch,
      usable,
      root,
      leaves: leaves.map((leaf) => {
        const [actorId, counter, height] = Array.isArray(leaf) ? leaf : [];
        if (
          typeof actorId !== "string" ||
          typeof counter !== "string" ||
          typeof height !== "string"
        )
          return malformed();
        return [actorId, counter, height];
      }),
      heights: heights.map((height) =>
        height === null || typeof height === "string" ? height : malformed(),
      ),
    };
  },
};
