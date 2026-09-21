/** Runs every step even when one throws, then rethrows the first failure. */
export function closeAll(steps: ReadonlyArray<() => void>): void {
  let failure: { error: unknown } | undefined;
  for (const step of steps) {
    try {
      step();
    } catch (error) {
      failure ??= { error };
    }
  }
  if (failure) throw failure.error;
}
