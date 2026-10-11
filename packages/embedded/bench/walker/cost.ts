/**
 * The deployment's replay of one record, measured on V8 and fitted to a conservative worst-case
 * cost function (`arch/protocol.md` §4.3, D9). A record standing on base S against a head past it
 * costs two replays over the span (S, head]: `Walker.merge`, which integrates the record's
 * operation and emits it at the head, and `Walker.render`, which renders base(V) for its handler.
 *
 * Each shape below builds a field of `base` elements at S, a span of `entries` records of
 * `size` elements each, and one record of `record` elements against S, then times both replays
 * (the slowest of several runs after a warm-up, since a bound must hold for the slow run):
 *
 * - `sequential`: the span is one writer's chain, each record on the one before;
 * - `concurrent`: every record of the span stands on S, at its own random place;
 * - `gap`: every record of the span stands on S and inserts into one gap, so each placement scans
 *   every concurrent insertion before it (FugueMax's worst case);
 * - `interleaved`: two writers alternate, each standing on S and its own earlier records, so the
 *   replay retreats and advances the other writer's work at every step;
 * - the `sequential` sweeps of `base` and `record` with a short span size base(V) and the record.
 *
 * The fit charges each term its steepest measured slope and the constant what the slopes leave
 * of the slowest run, then a margin, so the function bounds every measured run.
 */
import { Branch } from "../../src/sequence/branch";
import { Log } from "../../src/sequence/log";
import { type Out, Walker } from "../../src/sequence/walker";

type Shape = "sequential" | "concurrent" | "gap" | "interleaved";

interface Case {
  readonly shape: Shape;
  readonly base: number;
  readonly entries: number;
  readonly size: number;
  readonly record: number;
}

interface Measured extends Case {
  /** Events in the span: the elements its records inserted and deleted. */
  readonly events: number;
  readonly mergeMs: number;
  readonly renderMs: number;
  /** Elements the render answered: base(V)'s length. */
  readonly rendered: number;
}

/** The function's coefficients in µs, each per unit of a count the preflight reads. */
interface Terms {
  readonly constant: number;
  readonly entries: number;
  readonly events: number;
  readonly entriesSquared: number;
  readonly record: number;
  readonly rendered: number;
}

/** A seeded xorshift, so every run builds the same fields. */
class Random {
  #state: number;

  constructor(seed: number) {
    this.#state = seed >>> 0 || 1;
  }

  below(bound: number): number {
    let value = this.#state;
    value ^= value << 13;
    value ^= value >>> 17;
    value ^= value << 5;
    this.#state = value >>> 0;
    return bound <= 0 ? 0 : this.#state % bound;
  }
}

const elements = (count: number, from: number): number[] =>
  Array.from({ length: count }, (_, at) => from + at);

const RUNS = 4;
/** What every coefficient is multiplied by past the slowest measured run. */
const MARGIN = 1.5;
/** Convex's limit on a mutation's user execution time. */
const BUDGET_MS = 1000;

interface Writer {
  version: number[];
  length: number;
}

const total = (row: Measured): number => (row.mergeMs + row.renderMs) * 1_000;

export class Cost {
  /** Build the case's field and span, then time the two replays of its record. */
  static measure(test: Case): Measured {
    const random = new Random(test.base * 31 + test.entries * 7 + test.size);
    const log = new Log<number>();
    let base: number[] = [];
    if (test.base > 0) {
      const start = log.push([], { kind: "insert", pos: 0, content: elements(test.base, 0) });
      base = [start + test.base - 1];
    }
    const standsOnBase = test.shape === "concurrent" || test.shape === "gap";
    const writers: Writer[] = [
      { version: base, length: test.base },
      { version: base, length: test.base },
    ];
    let next = 1 << 20;
    for (let at = 0; at < test.entries; at++) {
      const writer = writers[test.shape === "interleaved" ? at % 2 : 0] as Writer;
      const parents = standsOnBase ? base : writer.version;
      const view = standsOnBase ? test.base : writer.length;
      let start: number;
      if (test.shape !== "gap" && view > test.size && random.below(4) === 0) {
        const pos = random.below(view - test.size);
        start = log.push(parents, {
          kind: "delete",
          pos,
          len: test.size,
          forward: true,
          content: elements(test.size, 0),
        });
        writer.length = view - test.size;
      } else {
        const pos = test.shape === "gap" ? test.base >> 1 : random.below(view + 1);
        start = log.push(parents, { kind: "insert", pos, content: elements(test.size, next) });
        next += test.size;
        writer.length = view + test.size;
      }
      writer.version = [start + test.size - 1];
    }
    const head = [...log.graph.heads];
    const content = Branch.checkout(log, []).content.toArray();
    const events = log.graph.next - test.base;
    const start = log.push(base, {
      kind: "insert",
      pos: random.below(test.base + 1),
      content: elements(test.record, next),
    });
    const record = [start + test.record - 1];
    let mergeMs = 0;
    let renderMs = 0;
    let rendered = 0;
    for (let run = 0; run <= RUNS; run++) {
      const merging = performance.now();
      const out: Out<number>[] = [];
      Walker.merge(log, head, { common: test.base }, record, out);
      const merged = performance.now() - merging;
      const rendering = performance.now();
      rendered = Walker.render(log, head, content, { common: test.base }, base)?.length ?? 0;
      const renderedMs = performance.now() - rendering;
      if (run === 0) continue;
      mergeMs = Math.max(mergeMs, merged);
      renderMs = Math.max(renderMs, renderedMs);
    }
    return { ...test, events, mergeMs, renderMs, rendered };
  }

  /** The cost of a case's replays in µs, under `terms`. */
  static apply(terms: Terms, row: Measured): number {
    return (
      terms.constant +
      terms.entries * row.entries +
      terms.events * row.events +
      terms.entriesSquared * row.entries * row.entries +
      terms.record * row.record +
      terms.rendered * row.rendered
    );
  }

  /** The cases the calibration measures. */
  static cases(): Case[] {
    const cases: Case[] = [];
    for (const base of [1_000, 10_000, 100_000, 1_000_000])
      cases.push({ shape: "sequential", base, entries: 10, size: 1, record: 1 });
    for (const record of [1, 1_000, 10_000, 100_000])
      cases.push({ shape: "sequential", base: 1_000, entries: 10, size: 1, record });
    for (const shape of ["sequential", "concurrent"] as const)
      for (const entries of [10, 100, 1_000, 10_000])
        for (const size of [1, 10, 100])
          if (entries * size <= 200_000)
            cases.push({ shape, base: 10_000, entries, size, record: 1 });
    for (const shape of ["gap", "interleaved"] as const)
      for (const entries of [100, 300, 1_000, 3_000])
        cases.push({ shape, base: 10_000, entries, size: 1, record: 1 });
    return cases;
  }

  /**
   * The largest slope `rows` show between neighbours along `count` within each group `group`
   * names: the cost of one more unit with everything else held.
   */
  static #slope(
    rows: readonly Measured[],
    count: (row: Measured) => number,
    group: (row: Measured) => string,
    spent: (low: Measured, high: Measured) => number = () => 0,
  ): number {
    const groups = new Map<string, Measured[]>();
    for (const row of rows) {
      const key = group(row);
      const held = groups.get(key);
      if (held === undefined) groups.set(key, [row]);
      else held.push(row);
    }
    let high = 0;
    for (const held of groups.values()) {
      const sorted = [...held].sort((a, b) => count(a) - count(b));
      for (let at = 1; at < sorted.length; at++) {
        const low = sorted[at - 1] as Measured;
        const row = sorted[at] as Measured;
        const units = count(row) - count(low);
        if (units > 0) high = Math.max(high, (total(row) - total(low) - spent(low, row)) / units);
      }
    }
    return high;
  }

  /**
   * Fit each term from the sweep that varies it alone, as its steepest slope; the quadratic term
   * from the shapes that scan or switch per record, past the linear terms; and the constant as
   * whatever the slopes leave of the slowest run. Every coefficient then takes the margin.
   */
  static fit(measured: readonly Measured[]): Terms {
    const short = (row: Measured): boolean => row.shape === "sequential" && row.entries === 10;
    const rendered = Cost.#slope(
      measured.filter((row) => short(row) && row.record === 1),
      (row) => row.rendered,
      () => "",
    );
    const record = Cost.#slope(
      measured.filter((row) => short(row) && row.base === 1_000),
      (row) => row.record,
      () => "",
    );
    const linear = (row: Measured): boolean =>
      row.shape === "sequential" || row.shape === "concurrent";
    const events = Cost.#slope(
      measured.filter(linear),
      (row) => row.events,
      (row) => `${row.shape} ${row.entries}`,
    );
    const entries = Cost.#slope(
      measured.filter((row) => linear(row) && row.size === 1),
      (row) => row.entries,
      (row) => row.shape,
      (low, high) => events * (high.events - low.events),
    );
    const linearCost = (row: Measured): number =>
      rendered * row.rendered + record * row.record + events * row.events + entries * row.entries;
    let entriesSquared = 0;
    for (const row of measured.filter((held) => !linear(held)))
      entriesSquared = Math.max(
        entriesSquared,
        (total(row) - linearCost(row)) / (row.entries * row.entries),
      );
    // Never below the cheapest run: a replay of nothing still costs its calls.
    let constant = measured.reduce((low, row) => Math.min(low, total(row)), Infinity);
    for (const row of measured)
      constant = Math.max(
        constant,
        total(row) - linearCost(row) - entriesSquared * row.entries * row.entries,
      );
    return {
      constant: constant * MARGIN,
      entries: entries * MARGIN,
      events: events * MARGIN,
      entriesSquared: entriesSquared * MARGIN,
      record: record * MARGIN,
      rendered: rendered * MARGIN,
    };
  }

  /**
   * The most span records a replay holds within `budgetMs`, for span records of `size`
   * elements, a base(V) of `rendered` elements and a record of `record`.
   */
  static bound(
    terms: Terms,
    budgetMs: number,
    size: number,
    rendered: number,
    record: number,
  ): number {
    const room =
      budgetMs * 1_000 - terms.constant - terms.rendered * rendered - terms.record * record;
    if (room <= 0) return 0;
    const linear = terms.entries + terms.events * size;
    const squared = terms.entriesSquared;
    if (squared === 0) return Math.floor(room / linear);
    return Math.floor((-linear + Math.sqrt(linear * linear + 4 * squared * room)) / (2 * squared));
  }

  static calibrate(): Record<string, unknown> {
    // One pass compiles every path the replays take, so no measured run pays for the compiler.
    for (const test of Cost.cases()) Cost.measure(test);
    const measured = Cost.cases().map((test) => Cost.measure(test));
    const terms = Cost.fit(measured);
    const worstRatio = measured.reduce(
      (high, row) => Math.max(high, total(row) / Cost.apply(terms, row)),
      0,
    );
    const bounds = [1, 10, 100].flatMap((size) =>
      [10_000, 100_000, 1_000_000].map((rendered) => ({
        size,
        rendered,
        entries: Cost.bound(terms, BUDGET_MS / 2, size, rendered, 1),
      })),
    );
    return { budgetMs: BUDGET_MS, terms, worstRatio, bounds, measured };
  }
}
