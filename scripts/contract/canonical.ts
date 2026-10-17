// The canonical JSON text a contract identity digests: keys sorted by code point, no whitespace,
// non-ASCII kept, as Python's `json.dumps(sort_keys=True, separators=(",", ":"),
// ensure_ascii=False)` wrote it before this script replaced it, so every identity carried over.
export const DIGEST = /sha256:[0-9a-f]{64}/g;

const surrogate = (unit: number): boolean => unit >= 0xd800 && unit <= 0xdfff;

export const compare = (a: string, b: string): number => {
  const length = Math.min(a.length, b.length);
  for (let at = 0; at < length; at += 1) {
    const x = a.charCodeAt(at);
    const y = b.charCodeAt(at);
    if (x === y) continue;
    if (surrogate(x) !== surrogate(y)) return surrogate(x) ? 1 : -1;
    return x - y;
  }
  return a.length - b.length;
};

export const canonical = (value: unknown): string => {
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  const entries = Object.entries(value)
    .filter(([, item]) => item !== undefined)
    .toSorted(([a], [b]) => compare(a, b));
  return `{${entries.map(([key, item]) => `${JSON.stringify(key)}:${canonical(item)}`).join(",")}}`;
};

/** Mask every identity in `text`, so nothing is derived from itself. */
export const mask = (text: string): string => text.replace(DIGEST, "sha256:*");

/** The sort key of a surface item: its canonical text with identities masked. */
export const order = (value: unknown): string => mask(canonical(value));

/** `items` sorted by their `order`, each key computed once. */
export const sortByOrder = <T>(items: T[]): T[] =>
  items
    .map((item) => [order(item), item] as const)
    .toSorted(([a], [b]) => compare(a, b))
    .map(([, item]) => item);
