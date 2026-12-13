const DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz";

export const MIN_KEY = "";
export const MAX_KEY = "￿";
export const FIRST_KEY = "i";

export function between(a: string, b: string | undefined): string {
  if (b !== undefined) {
    let shared = 0;
    while ((a[shared] ?? "0") === b[shared]) shared++;
    if (shared > 0) return b.slice(0, shared) + between(a.slice(shared), b.slice(shared));
  }
  const low = a.length > 0 ? DIGITS.indexOf(a.charAt(0)) : 0;
  const high = b !== undefined ? DIGITS.indexOf(b.charAt(0)) : DIGITS.length;
  if (high - low > 1) return DIGITS.charAt(Math.round((low + high) / 2));
  if (b !== undefined && b.length > 1) return b.slice(0, 1);
  return DIGITS.charAt(low) + between(a.slice(1), undefined);
}
