import type { Encoded } from "../../../../docs/spec/runtime/value.yaml";
/** {@link Encoded} */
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
  // docs/spec/runtime/value.yaml, Encoded
  ID: 10,
  // docs/spec/runtime/value.yaml, Records
  RECORDS: 11,
  // docs/spec/runtime/value.yaml, Encoded
  NAN_HIGH: 0x7ff8_0000,
} as const;
