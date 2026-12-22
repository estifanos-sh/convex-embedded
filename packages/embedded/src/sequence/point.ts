/** docs/spec/principles.yaml, Cost */
export const point = <T>(
  entries: readonly T[],
  before: (entry: T) => boolean,
  from = 0,
  to = entries.length,
): number => {
  let [low, high] = [from, to];
  while (low < high) {
    const middle = (low + high) >>> 1;
    const entry = entries[middle];
    if (entry !== undefined && before(entry)) low = middle + 1;
    else high = middle;
  }
  return low;
};
