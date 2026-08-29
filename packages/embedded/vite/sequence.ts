/**
 * Randomized test order, shared by every in-process lane.
 *
 * @remarks
 * A suite that only passes in declaration order is pinning the order, not the behaviour: a test
 * that reads state an earlier test left behind is indistinguishable from one that sets up its own.
 * The seed is fixed rather than time-derived so a shuffle that fails reproduces exactly — a random
 * seed would turn a real coupling bug into a flake, which `law:durability-lanes` forbids answering
 * with `retry`. Change the seed deliberately to search for new orderings; never to make a lane pass.
 */
export const shuffledSequence = {
  seed: 20260829,
  shuffle: true,
} as const;
