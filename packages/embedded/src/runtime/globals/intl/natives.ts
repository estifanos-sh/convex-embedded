import type { TemporalNatives } from "../temporal/natives";
import type { Service } from "./icu";
import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Located} */
export interface IntlNatives extends TemporalNatives {
  /** {@link Located} */
  canonical(tag: string): string;
  maximize(tag: string): string;
  minimize(tag: string): string;
  /** {@link Located} */
  available(service: Service, tag: string): string;
  /** {@link Located} */
  valid(key: string, value: string, base: string): boolean;
  /** {@link Located} */
  values(key: string): string[] | null;
  /** {@link Located} */
  calendars(tag: string): string[];
  /** {@link Located} */
  numbering(tag: string): string;
  /** {@link Located} */
  direction(tag: string): string;
  /** {@link Located} */
  week(tag: string): number[];
  /** {@link Located} */
  zones(region: string): string[];
  /** {@link Located} */
  timeSeparator(tag: string): string;
  /** {@link Located} */
  cycle(tag: string): string;
  /** {@link Located} */
  collations(tag: string): string[];
  /** {@link Located} */
  collator(tag: string, spec: string): [number, string, string, string, string];
  compare(collator: number, left: string, right: string): number;
  /** {@link Located} */
  number(locale: string, spec: string): [number, string];
  /** {@link Located} */
  format(formatter: number, value: number | string): string[];
  /** {@link Located} */
  range(formatter: number, start: number | string, end: number | string): string[];
  /** {@link Located} */
  currencyDigits(code: string): number;
  /** {@link Located} */
  plurals(tag: string, ordinal: boolean, spec: string): [number, ...string[]];
  select(rules: number, value: number): string;
  selectRange(rules: number, start: number, end: number): string;
  /** {@link Located} */
  dateFormat(tag: string, spec: string): [number, string, string, string, string];
  /** {@link Located} */
  formatDate(formatter: number, ms: number): string[];
  /** {@link Located} */
  formatDateRange(formatter: number, start: number, end: number): string[];
  /** {@link Located} */
  list(locale: string, type: number, style: number): number;
  /** {@link Located} */
  formatList(formatter: number, items: string[]): string[];
  /** {@link Located} */
  relative(tag: string, style: number): number;
  /** {@link Located} */
  formatRelative(formatter: number, value: number, unit: number, automatic: boolean): string[];
  /** {@link Located} */
  names(locale: string, spec: string): number;
  /** {@link Located} */
  nameOf(
    names: number,
    type: number,
    code: string,
    style: number,
    substitute: boolean,
  ): string | null;
  /** {@link Located} */
  segmenter(locale: string, granularity: number): number;
  /** {@link Located} */
  segments(segmenter: number, units: Uint16Array): number[];
  /** {@link Located} */
  timeZone(name: string): string;
}
