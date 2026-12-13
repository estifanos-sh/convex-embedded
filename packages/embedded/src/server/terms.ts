import { compare } from "../lib/compare";
import type {
  Bm25,
  Query as QueryRule,
  Terms as TermsRule,
} from "../../../../docs/spec/search/rank.yaml";
/** {@link TermsRule}, {@link QueryRule}, {@link Bm25} */
export class Terms {
  /** {@link QueryRule} */
  static readonly #QUERY_TOKENS = 16;
  /** {@link TermsRule} */
  static readonly #TERM_BYTES = 32;
  static readonly #ALPHANUMERIC = /^[\p{Alphabetic}\p{N}]$/u;

  readonly #spelled: ReadonlySet<string>;
  readonly #last: string | undefined;

  constructor(query: string) {
    const tokens = Terms.tokens(query).slice(0, Terms.#QUERY_TOKENS);
    this.#spelled = new Set(tokens);
    this.#last = tokens.at(-1);
  }

  /** {@link TermsRule} */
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

  /** {@link Bm25} */
  key(text: string): string {
    const tokens = Terms.tokens(text);
    const counted = new Map<string, number>();
    for (const token of tokens)
      if (this.#spelled.has(token) || (this.#last !== undefined && token.startsWith(this.#last)))
        counted.set(token, (counted.get(token) ?? 0) + 1);
    const terms = [...counted].sort(([left], [right]) => compare(left, right));
    return JSON.stringify([terms, Terms.#fieldnorm(tokens.length)]);
  }

  /** {@link Bm25} */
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
