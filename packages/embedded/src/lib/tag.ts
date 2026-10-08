/** The value encoding's tags and bounds, as `crates/value/src/value.rs` declares them. */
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
  /** The high word of the one NaN a value encodes; its low word is zero. */
  NAN_HIGH: 0x7ff8_0000,
  MAX_DEPTH: 64,
} as const;
