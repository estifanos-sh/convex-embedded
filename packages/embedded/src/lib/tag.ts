/** The value encoding's tags, as `crates/value/src/value.rs` declares them. */
export const Tag = {
  NULL: 0,
  INT64: 1,
  FLOAT64: 2,
  FALSE: 3,
  TRUE: 4,
  STRING: 5,
  BYTES: 6,
  ARRAY: 7,
  OBJECT: 8,
  COMMIT_TS: 9,
  /** A string of the shape `Minted` reads, and every one: its table, then its bytes. */
  ID: 10,
  /**
   * A run of values copied as a page answered them: their count, their records, then their
   * strings' text. Only a collaborative field's write carries one (`Writer.stored`).
   */
  RECORDS: 11,
  /** The high word of the one NaN a value encodes; its low word is zero. */
  NAN_HIGH: 0x7ff8_0000,
} as const;
