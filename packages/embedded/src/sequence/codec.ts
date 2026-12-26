import type { Value } from "convex/values";

import type { Reader } from "../lib/reader";
import type { Writer as Bytes } from "../lib/writer";

export function writeOptValue(out: Bytes, value: Value | undefined): void {
  if (value === undefined) out.byte(0);
  else {
    out.byte(1);
    out.value(value);
  }
}

export function readOptValue(reader: Reader): Value | undefined {
  return readPresent(reader) ? reader.value() : undefined;
}

function readPresent(reader: Reader): boolean {
  const byte = reader.byte();
  if (byte > 1) reader.refuse("an option");
  return byte === 1;
}
