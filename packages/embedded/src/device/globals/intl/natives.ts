import type { TemporalNatives } from "../temporal/natives";

/**
 * `__native.intl` (`crates/script/src/native/intl`): ICU4C over Convex's ICU data, called with
 * plain, resolved values. A formatter is an index the natives answer once per locale and options
 * and take back on each use.
 */
export interface IntlNatives extends TemporalNatives {
  /** The canonical form of a structurally valid language tag, or `""` where V8 throws. */
  canonical(tag: string): string;
  maximize(tag: string): string;
  minimize(tag: string): string;
  /**
   * The longest prefix of `tag` every service of the mask resolves to (`1` collator, `2` number,
   * `4` date, `8` plural, `16` list, `32` segmenter), or `""`.
   */
  available(services: number, tag: string): string;
  /** Whether ICU accepts `value` for the Unicode extension `key` (`nu`, `ca`, `co`) of `base`. */
  valid(key: string, value: string, base: string): boolean;
  /** `Intl.supportedValuesOf(key)`, or `null` for a key it refuses. */
  values(key: string): string[] | null;
  /** The calendars commonly used where a locale is. */
  calendars(tag: string): string[];
  /** The numbering system a locale writes numbers in. */
  numbering(tag: string): string;
  /** `"rtl"` or `"ltr"`. */
  direction(tag: string): string;
  /** The first day of a locale's week, then its weekend's days, `1` Monday to `7` Sunday. */
  week(tag: string): number[];
  /** A region's canonical time zones, sorted. */
  zones(region: string): string[];
  /** The separator `Intl.DurationFormat` joins clock fields with in a locale. */
  timeSeparator(tag: string): string;
  /** The hour cycle a locale's times use. */
  cycle(tag: string): string;
  /** The collation types a locale lists. */
  collations(tag: string): string[];
  /**
   * A collator for `tag` (its `co`, `kn` and `kf` keywords resolved) at a sensitivity (or `""`),
   * ignoring punctuation (`1`), not (`0`), or as the locale does (`-1`): its index, whether it
   * ignores punctuation, whether it is numeric, its case first, and its sensitivity.
   */
  collator(
    tag: string,
    sensitivity: string,
    punctuation: number,
  ): [number, boolean, boolean, string, string];
  compare(collator: number, left: string, right: string): number;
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
  /**
   * A date formatter for a locale and an options string (`skeleton`, or `date` and `time`
   * styles; `cycle`, `calendar`, `numbering`, `zone`; `plain=1` to match a skeleton as ICU's
   * `createInstanceForSkeleton` does): its index, pattern, calendar, numbering system, and the
   * skeleton of its pattern.
   */
  dateFormat(tag: string, spec: string): [number, string, string, string, string];
  /** An instant's parts in a date formatter, flat: `[type, value, type, value, …]`. */
  formatDate(formatter: number, ms: number): string[];
  /** The parts of the range between two instants in a date formatter, flat: `[type, value, source, …]`. */
  formatDateRange(formatter: number, start: number, end: number): string[];
  /** A list formatter (`type` `0` conjunction, `1` disjunction, `2` unit; `style` `0` long, `1` short, `2` narrow). */
  list(locale: string, type: number, style: number): number;
  /** A list's parts, flat: `[type, value, type, value, …]`. */
  formatList(formatter: number, items: string[]): string[];
  /** A relative time formatter (`style` `0` long, `1` short, `2` narrow). */
  relative(tag: string, style: number): number;
  /**
   * A relative time's parts (`unit` `0` second to `7` year; `automatic` names the offsets ICU
   * has a word for), flat: `[type, value, unit, …]`, `""` for a literal's unit.
   */
  formatRelative(formatter: number, value: number, unit: number, automatic: boolean): string[];
  /** The display names of a locale (`style` `0` long, `1` short, `2` narrow). */
  names(locale: string, style: number, dialect: boolean, substitute: boolean): number;
  /**
   * The name of a canonical code (`type` `0` language, `1` region, `2` script, `3` currency, `4`
   * calendar, `5` date field), or `null`.
   */
  nameOf(
    names: number,
    type: number,
    code: string,
    style: number,
    substitute: boolean,
  ): string | null;
  /** A segmenter (`granularity` `0` grapheme, `1` word, `2` sentence). */
  segmenter(locale: string, granularity: number): number;
  /** The segments of a string's UTF-16 code units, flat as `[start, wordLike, …, length]`. */
  segments(segmenter: number, units: Uint16Array): number[];
  /** A time zone's id as `resolvedOptions` answers it, or `""` for one V8 refuses. */
  timeZone(name: string): string;
}
