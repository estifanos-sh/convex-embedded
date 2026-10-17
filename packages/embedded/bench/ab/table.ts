import type { Paired } from "./pairs";

/** One measured pair as the table shows it. */
export class Table {
  static line(row: Paired): string {
    if (row.error !== undefined) return `${row.host}  ${row.case}  error: ${row.error}`;
    const us = (value: number) => value.toFixed(1).padStart(8);
    const sign = (value: number) => `${value >= 0 ? "+" : ""}${value.toFixed(1)}`;
    const extra = [
      row.a.allocated === undefined
        ? ""
        : ` alloc ${Math.round(row.a.allocated)}→${Math.round(row.b.allocated ?? 0)} B`,
      row.a.crossed === undefined ? "" : ` crossed ${row.a.crossed}→${row.b.crossed ?? 0} B`,
    ].join("");
    return [
      row.host.padEnd(9),
      row.case.padEnd(34),
      `a ${us(row.a.median)} µs`,
      `b ${us(row.b.median)} µs`,
      `b−a ${sign(row.diff.median)} µs [${sign(row.diff.low)}, ${sign(row.diff.high)}]`,
      `${sign(100 * row.change)}%`,
      row.verdict,
      `n=${row.rounds}×${row.reps}${extra}`,
    ].join("  ");
  }
}
