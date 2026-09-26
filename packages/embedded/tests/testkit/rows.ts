import type { Page } from "../../src/storage/call";
import { Writer } from "../../src/storage/writer";

/**
 * A page the artifact would answer for `docs`: each one's fields written as a row under the shape
 * of every name they hold, as `crates/storage` writes a table's rows.
 */
export function rowPage(
  docs: readonly Record<string, unknown>[],
  rest: Omit<Page, "shape" | "rows"> = { versions: {} },
): Page {
  const shape = [
    ...new Set(docs.flatMap((doc) => Object.keys(doc)).filter((name) => !name.startsWith("_"))),
  ].sort();
  const rows = new Writer();
  for (const doc of docs) {
    rows.str(String(doc._id));
    rows.f64(Number(doc._creationTime));
    const row = new Writer();
    const bitmap = new Uint8Array((shape.length + 7) >> 3);
    shape.forEach((name, at) => {
      if (doc[name] !== undefined) bitmap[at >> 3] |= 1 << (at & 7);
    });
    for (const byte of bitmap) row.byte(byte);
    for (const name of shape) if (doc[name] !== undefined) row.value(doc[name]);
    row.count(0);
    rows.bytes(row.finish());
  }
  return { ...rest, shape, rows: rows.finish() };
}
