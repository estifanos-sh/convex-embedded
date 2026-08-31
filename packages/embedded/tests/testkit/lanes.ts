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
  bun: 9,
  demo: 7,
} as const;
