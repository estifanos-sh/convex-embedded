import type { Change } from "../op";

export type Text = Extract<Change, { readonly kind: "insert" | "delete" }>;

const HIGH = 0xd800;
const LOW = 0xdc00;

export function advance(text: string, from: number, n: number): number {
  let at = from;
  for (let left = n; left > 0 && at < text.length; left--) {
    const code = text.charCodeAt(at);
    at += code >= HIGH && code < LOW && at + 1 < text.length ? 2 : 1;
  }
  return at;
}

export function sliceScalars(text: string, from: number, to?: number): string {
  const start = advance(text, 0, from);
  if (to === undefined) return text.slice(start);
  return text.slice(start, advance(text, start, to - from));
}

export function scalars(text: string, from = 0, to = text.length): number {
  let count = to - from;
  for (let at = from + 1; at < to; at++) {
    const code = text.charCodeAt(at);
    const before = text.charCodeAt(at - 1);
    if (code >= LOW && code <= 0xdfff && before >= HIGH && before < LOW) count--;
  }
  return count;
}
