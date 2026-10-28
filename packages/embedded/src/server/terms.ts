import type {
  Bm25,
  Query as QueryRule,
  Terms as TermsRule,
} from "../../../../docs/spec/search/ranking.yaml";
/**
 * A search query's terms as Convex scores them, and the facts of a text a score reads
 * ({@link TermsRule}, {@link QueryRule}, {@link Bm25}; the device's `crates/storage/src/keyspace/search.rs`).
 * Two texts with equal facts score equal under one query, so a search over versions finds the
 * hits whose order Convex decides by creation time alone.
 */
export class Terms {
  /** Convex scores a query's first 16 tokens. */
  static readonly #QUERY_TOKENS = 16;
  /** A token of this many UTF-8 bytes or more is dropped (Tantivy's `RemoveLongFilter::limit(32)`). */
  static readonly #TERM_BYTES = 32;
  static readonly #ALPHANUMERIC = /^[\p{Alphabetic}\p{N}]$/u;

  readonly #spelled: ReadonlySet<string>;
  readonly #last: string | undefined;

  constructor(query: string) {
    const tokens = Terms.tokens(query).slice(0, Terms.#QUERY_TOKENS);
    this.#spelled = new Set(tokens);
    this.#last = tokens.at(-1);
  }

  /**
   * Convex's `convex_en` tokens: split at every character that is not alphanumeric, a token of 32
   * UTF-8 bytes or more dropped before lowercasing, each character lowercased alone.
   */
  static tokens(this: void, text: string): string[] {
    const tokens: string[] = [];
    let token = "";
    const end = () => {
      if (token !== "" && new TextEncoder().encode(token).length < Terms.#TERM_BYTES)
        tokens.push(Array.from(token, (ch) => ch.toLowerCase()).join(""));
      token = "";
    };
    for (const ch of text)
      if (Terms.#ALPHANUMERIC.test(ch)) token += ch;
      else end();
    end();
    return tokens;
  }

  /**
   * What `text`'s score under this query reads: the frequency of each term the query may score
   * (every spelled term and every term its last token prefixes), and the field norm of its length.
   * Equal keys score equal; unequal ones may still (an `f32` sum).
   */
  key(text: string): string {
    const tokens = Terms.tokens(text);
    const counted = new Map<string, number>();
    for (const token of tokens)
      if (this.#spelled.has(token) || (this.#last !== undefined && token.startsWith(this.#last)))
        counted.set(token, (counted.get(token) ?? 0) + 1);
    const terms = [...counted].sort(([left], [right]) =>
      left < right ? -1 : left > right ? 1 : 0,
    );
    return JSON.stringify([terms, Terms.#fieldnorm(tokens.length)]);
  }

  /**
   * The length Tantivy scores a text at: its token count rounded down to one of the 256 values its
   * one-byte field norm encodes (`fieldnorm/code.rs`: 24 exact, then 3 mantissa bits).
   */
  static #fieldnorm(this: void, length: number): number {
    const decode = (id: number): number => {
      if (id < 24) return id;
      const exp = id - 24;
      const bits = exp & 0b111;
      const shift = exp >> 3;
      return 24 + (shift === 0 ? bits : (bits | 8) << (shift - 1));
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
}
