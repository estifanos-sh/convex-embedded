import { basename } from "node:path";

import { Table } from "./table.ts";

/**
 * The order-independent fold ported twice (`crates/bench-merge/src/merge/fold.rs replay`, `bench/walker.ts
 * fold replay`), run over the same traces of rows, held rows, authored records, settlements,
 * removals and filtered reads. A trace agrees when both ports printed the same lines through its
 * `end` line: every outcome, value, shape and work counter.
 */
export class Folds {
  /** Traces: (seed, steps, writers, purged at a quarter, a half and three quarters). */
  static readonly TRACES = [
    [3, 300, 2, false],
    [4, 300, 3, false],
    [5, 300, 10, false],
    [6, 600, 10, false],
    [7, 300, 2, true],
    [8, 300, 3, true],
    [9, 600, 10, true],
  ] as const;

  readonly traces: readonly [string, readonly string[], readonly string[]][];

  constructor(rust: string, typescript: string) {
    this.traces = Folds.paired(rust, typescript);
  }

  /** Each path's lines from both ports, `<path> <line>` per line of their outputs. */
  static paired(
    rust: string,
    typescript: string,
  ): readonly [string, readonly string[], readonly string[]][] {
    const [rusts, scripts] = [rust, typescript].map((output) => {
      const found = new Map<string, string[]>();
      for (const line of output.split("\n")) {
        const space = line.indexOf(" ");
        if (space < 0 || space === line.length - 1) continue;
        const path = line.slice(0, space);
        const held = found.get(path);
        if (held === undefined) found.set(path, [line.slice(space + 1)]);
        else held.push(line.slice(space + 1));
      }
      return found;
    });
    const paths = [...new Set([...(rusts?.keys() ?? []), ...(scripts?.keys() ?? [])])].sort();
    return paths.map((path) => [path, rusts?.get(path) ?? [], scripts?.get(path) ?? []]);
  }

  static agrees(rust: readonly string[], typescript: readonly string[]): boolean {
    return (
      rust.length > 0 &&
      rust.length === typescript.length &&
      rust.every((line, index) => line === typescript[index]) &&
      (rust.at(-1) ?? "").startsWith("end ")
    );
  }

  get failures(): string[] {
    return this.traces
      .filter(([, rust, script]) => !Folds.agrees(rust, script))
      .map(([path, rust, script]) => {
        const at = rust.findIndex((line, index) => line !== script[index]);
        return `${path}: line ${at < 0 ? rust.length : at}: ${rust[at] ?? "(none)"} | ${script[at] ?? "(none)"}`;
      });
  }

  table(): Table {
    const rows = this.traces.map(([path, rust, script]) => [
      basename(path),
      Folds.agrees(rust, script) ? "yes" : "no",
      Table.number(rust.length),
      Table.number(rust.filter((line) => line.endsWith(" refused")).length),
    ]);
    return new Table(
      ["trace", "agree", "lines", "refused"],
      rows,
      "Fold parity: Rust and TypeScript, the order-independent fold, 2, 3 and 10 writers",
      [2, 3],
    );
  }
}
