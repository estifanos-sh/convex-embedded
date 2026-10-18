/**
 * `__native.intl` (`crates/script/src/native/intl`): ICU4C over Convex's ICU data, called with
 * plain, resolved values. A formatter is an index the natives answer once per locale and options
 * and take back on each use.
 */
export interface IntlNatives {
  /** The canonical form of a structurally valid language tag, or `""` where V8 throws. */
  canonical(tag: string): string;
  /**
   * The longest prefix of `tag` every service of the mask resolves to (`1` collator, `2` number,
   * `4` date, `8` plural, `16` list, `32` segmenter), or `""`.
   */
  available(services: number, tag: string): string;
  /** Whether ICU accepts `value` for the Unicode extension `key` of a locale. */
  valid(key: string, value: string, base: string): boolean;
  /**
   * A number formatter for a resolved locale and an options string (`key=value;…`, its
   * `numberingSystem` the options' own): its index and its numbering system.
   */
  number(locale: string, spec: string): [number, string];
  /** A number's parts, flat: `[type, value, type, value, …]`. */
  format(formatter: number, value: number | string): string[];
  /** A range's parts, flat: `[type, value, source, …]`. */
  range(formatter: number, start: number | string, end: number | string): string[];
  /** The fraction digits ISO 4217 gives a currency. */
  currencyDigits(code: string): number;
  /** Plural rules for a locale, cardinal or ordinal, rounding as `spec` says: its index, then its categories. */
  plurals(tag: string, ordinal: boolean, spec: string): [number, ...string[]];
  select(rules: number, value: number): string;
  selectRange(rules: number, start: number, end: number): string;
}
