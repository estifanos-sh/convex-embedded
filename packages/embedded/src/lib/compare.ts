/** The order `<` gives two strings, numbers or bigints: -1, 0 or 1, as `Array.prototype.sort` takes. */
export function compare<T extends string | number | bigint>(a: T, b: T): number {
  return a < b ? -1 : a > b ? 1 : 0;
}
