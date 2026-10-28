import { Terms } from "../src/server/terms";
import type { Ties } from "../../../docs/spec/search/hosted.yaml";
import type { Bm25, Query as QueryRule } from "../../../docs/spec/search/ranking.yaml";

/** The most terms Convex scores for one query (`TokenMatchAggregator`). */
const TERMS = 64;

/**
 * Convex's BM25 scores of a table's texts under a query ({@link QueryRule}, {@link Bm25}), in
 * `f32`, so the `search` check can tell two rows of equal score apart from two Convex orders
 * differently: a search over versions orders equal scores from different terms by version, not by
 * row ({@link Ties}).
 */
export class Scores {
  readonly #texts: readonly string[][];
  readonly #frequency = new Map<string, number>();
  readonly #average: number;

  /** `texts`: every row's text, whatever its filters, as the index counts them. */
  constructor(texts: readonly string[]) {
    this.#texts = texts.map((text) => Terms.tokens(text));
    for (const tokens of this.#texts)
      for (const term of new Set(tokens))
        this.#frequency.set(term, (this.#frequency.get(term) ?? 0) + 1);
    const total = this.#texts.reduce((sum, tokens) => sum + tokens.length, 0);
    this.#average = Math.fround(total / Math.max(1, this.#texts.length));
  }

  /** The score of `text` under `query` with `filters` filter terms, as Convex ranks it. */
  score(query: string, filters: number, text: string): number {
    const weights = this.#weights(query, filters);
    const tokens = Terms.tokens(text);
    const counted = new Map<string, number>();
    for (const token of tokens) counted.set(token, (counted.get(token) ?? 0) + 1);
    const norm = Scores.#fieldnorm(tokens.length);
    let score = Math.fround(0);
    for (const [term, weight] of [...weights].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
      const tf = counted.get(term);
      if (tf === undefined) continue;
      const df = this.#frequency.get(term) ?? 0;
      const n = this.#texts.length;
      const idf = Math.fround(Math.log(1 + (n - df + 0.5) / (df + 0.5)));
      const part = Math.fround(
        Math.fround(idf * Math.fround(2.2 * weight)) *
          Math.fround(
            tf /
              Math.fround(
                tf +
                  Math.fround(
                    1.2 * Math.fround(0.25 + Math.fround(0.75 * Math.fround(norm / this.#average))),
                  ),
              ),
          ),
      );
      score = Math.fround(score + part);
    }
    return score;
  }

  #weights(query: string, filters: number): Map<string, number> {
    const tokens = Terms.tokens(query).slice(0, 16);
    const weights = new Map<string, number>();
    for (const token of tokens) if (this.#frequency.has(token)) weights.set(token, 1);
    const last = tokens.at(-1);
    if (last === undefined) return weights;
    const prefixed = [...this.#frequency.keys()]
      .filter((term) => term.startsWith(last) && !weights.has(term))
      .sort();
    for (const term of prefixed) {
      if (weights.size + filters >= TERMS) break;
      weights.set(term, 0.5);
    }
    return weights;
  }

  static #fieldnorm(this: void, length: number): number {
    const decode = (id: number): number => {
      if (id < 24) return id;
      const exp = id - 24;
      const shift = exp >> 3;
      return 24 + (shift === 0 ? exp & 0b111 : ((exp & 0b111) | 8) << (shift - 1));
    };
    let low = 0;
    let high = 255;
    while (low < high) {
      const mid = low + Math.ceil((high - low) / 2);
      if (decode(mid) <= length) low = mid;
      else high = mid - 1;
    }
    return decode(low);
  }

  /**
   * Whether two answers of one search part only in the order of equal scores: each, sorted by
   * score and then by text, is the other. An answer cut at `limit` may hold different members of
   * the score it ends on.
   */
  tied(
    query: string,
    filters: number,
    left: readonly { n: number; title: string }[],
    right: readonly { n: number; title: string }[],
    limit: number,
  ): boolean {
    const scored = (answer: readonly { n: number; title: string }[]) =>
      answer.map((row) => ({ ...row, score: this.score(query, filters, row.title) }));
    const ordered = (rows: { n: number; score: number }[]) =>
      rows.every((row, at) => at === 0 || rows[at - 1]!.score >= row.score);
    const a = scored(left);
    const b = scored(right);
    if (!ordered(a) || !ordered(b)) return false;
    const canonical = (rows: { n: number; score: number }[]) => {
      const cut =
        rows.length >= limit ? rows.filter((row) => row.score !== rows.at(-1)!.score) : rows;
      return JSON.stringify(
        [...cut]
          .sort((x, y) => (x.score !== y.score ? y.score - x.score : x.n - y.n))
          .map((row) => row.n),
      );
    };
    return canonical(a) === canonical(b);
  }
}
