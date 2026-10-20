/**
 * The `Temporal` natives of `__native.intl` (`crates/runtime/src/native/intl/temporal`): a value is
 * an engine object owning its `temporal_rs` value, which the shim's `Temporal` objects keep.
 * Records carry fields and options the shim already read and converted, as plain values.
 */
export interface TemporalNatives {
  /** A value built from a record: a constructor's fields, or a property bag's with its options. */
  temporalMake(kind: string, record: TemporalRecord): object;
  /**
   * `text` parsed as `kind`. A date kind or `ZonedDateTime` with `null` options only parses
   * (answering `undefined`); `TimeZone`, `Offset`, `Calendar` and `CalendarName` answer an
   * identifier (`""` for an unknown calendar).
   */
  temporalParse(
    kind: string,
    text: string,
    options: TemporalRecord | null,
  ): object | string | undefined;
  /** A field of a value, as V8's getter answers it (`epochNanoseconds` as decimal text). */
  temporalGet(value: object, field: string): string | number | boolean | undefined;
  /** The operation `op` on `value`, with another value, a `relativeTo` value and a record. */
  temporalCall(
    op: string,
    value: object,
    other: object | undefined,
    relativeTo: object | undefined,
    record: TemporalRecord,
  ): object | string | number | boolean | null;
  /** A value's ISO fields, and an instant's or zoned value's epoch milliseconds after them. */
  temporalIso(value: object): number[];
}

/** A record of converted fields and read options. */
export type TemporalRecord = Record<string, string | number | boolean>;
