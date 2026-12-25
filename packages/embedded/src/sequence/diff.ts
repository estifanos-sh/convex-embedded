const NONE = -1;

export function lis(keys: readonly number[]): number[] {
  const tails: number[] = [];
  const before = new Int32Array(keys.length).fill(NONE);
  keys.forEach((value, at) => {
    let low = 0;
    let high = tails.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((keys[tails[middle] ?? 0] ?? 0) < value) low = middle + 1;
      else high = middle;
    }
    before[at] = low === 0 ? NONE : (tails[low - 1] ?? NONE);
    if (low === tails.length) tails.push(at);
    else tails[low] = at;
  });
  const out: number[] = [];
  for (let at = tails.at(-1) ?? NONE; at !== NONE; at = before[at] ?? NONE) out.push(at);
  return out.reverse();
}
