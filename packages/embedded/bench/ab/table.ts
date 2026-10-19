import type { Counted, Paired } from "./pairs";

/** One measured pair as the table shows it. */
export class Table {
  /** Each side's counts per operation, `a→b`: store calls (those answered later), bytes crossed, and heap bytes. */
  private static count(row: Paired): string {
    const { a, b } = { a: row.a.count, b: row.b.count };
    if (a === undefined || b === undefined) return "";
    const both = (x: number | undefined, y: number | undefined) =>
      `${Math.round(x ?? 0)}→${Math.round(y ?? 0)}`;
    return [
      ` calls ${both(a.calls, b.calls)} exchanges ${both(a.exchanges, b.exchanges)} (later ${both(a.waits, b.waits)})`,
      ` bytes ${both(a.bytes, b.bytes)}`,
      a.js === undefined ? "" : ` js ${both(a.js, b.js)} B`,
      a.native === undefined ? "" : ` native ${both(a.native, b.native)} B`,
    ].join("");
  }

  /** Each side's counted pass, `a→b` per operation: busy µs, the longest gap, then each count. */
  private static counted(counted: NonNullable<Paired["counted"]>): string {
    const { a, b } = counted;
    const names = [...new Set([...Object.keys(a.counts), ...Object.keys(b.counts)])].sort();
    const pair = (x: number, y: number, digits = 0) => `${x.toFixed(digits)}→${y.toFixed(digits)}`;
    const count = (side: Counted, name: string) => side.counts[name] ?? 0;
    return [
      ` | per op over ${counted.ops}: busy ${pair(a.busyMs * 1000, b.busyMs * 1000)} µs`,
      `gap ${pair(a.maxGapMs, b.maxGapMs, 2)} ms`,
      ...names.map((name) => `${name} ${pair(count(a, name), count(b, name), 1)}`),
    ].join(", ");
  }

  static line(row: Paired): string {
    if (row.error !== undefined) return `${row.host}  ${row.case}  error: ${row.error}`;
    const us = (value: number) => value.toFixed(1).padStart(8);
    const sign = (value: number) => `${value >= 0 ? "+" : ""}${value.toFixed(1)}`;
    const extra = [
      row.a.allocated === undefined
        ? ""
        : ` alloc ${Math.round(row.a.allocated)}→${Math.round(row.b.allocated ?? 0)} B`,
      row.a.crossed === undefined ? "" : ` crossed ${row.a.crossed}→${row.b.crossed ?? 0} B`,
      Table.count(row),
      row.counted === undefined ? "" : Table.counted(row.counted),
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
