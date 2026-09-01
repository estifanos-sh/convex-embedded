/**
 * How many tests each network-dependent lane must actually execute.
 *
 * @remarks
 * A lane that silently runs fewer tests than it holds proves nothing, and a lane counted here can
 * degrade that way without failing: its preconditions are environmental, so a filter typo, a
 * dropped `include` entry, a stray `.skip`, or a rewrite to `test.todo` shrinks the run instead of
 * breaking it. The lane script reads this count and fails when the executed total falls short.
 * Raise the number in the same change that adds the test.
 *
 * This module deliberately imports nothing so both the Vite-resolved test graph and the plain-Node
 * lane scripts can read it.
 *
 * @internal
 */
export const laneTestCounts = {
  browser: 37,
  bun: 9,
  demo: 7,
  webkit: 5,
} as const;

/**
 * How many tests each counted lane is allowed to hold back.
 *
 * @remarks
 * A lane whose every skip is unexplained cannot tell a deliberate one from a `.skip` someone left
 * behind, so the skips a lane is permitted are counted as deliberately as the tests it runs. The
 * `browser` allowance is the two bench files the lane never opts into, the two bench tests inside
 * `tests/browser/runtime.ts` gated the same way, and the two store-instance recovery tests that
 * file skips with its reason written beside them.
 *
 * @internal
 */
export const laneSkipCounts = {
  browser: 6,
  demo: 0,
  webkit: 0,
} as const;
