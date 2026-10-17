import { commitTsPlaceholder } from "../lib/commit";
import { EmbeddedInvariantError } from "../lib/error";
import type { RowDecoder } from "../storage/decoder";
import { Rows, type RowShape } from "../storage/rows";

/** The JSI host function both modules install (`cpp/ConvexEmbeddedRows.cpp`). */
export interface NativeRows {
  /**
   * `[docs, marks, nested, nestedMarks]` (`Rows.built`): the documents, then every array and
   * object inside them, each with where `rows` holds it, the marks as the bytes of a
   * `Float64Array`; or the walk's refusal.
   */
  docs(
    names: string,
    rows: Uint8Array,
    commitTs: unknown,
  ): [Record<string, unknown>[], ArrayBuffer, object[], ArrayBuffer] | string;
}

/**
 * The rows decoded by the library and built into Hermes over JSI. Hermes makes each string in
 * `TextDecoder` slowly, so `Rows.decode` runs 19 µs a 700-byte Linear issue row there; the
 * library's walk building every value straight into the runtime runs 1.2 µs, the same walk as
 * JSON text for `JSON.parse` 4.0 µs, and as dictionaries through Expo's converter 9.2 µs
 * (iOS 26.5 simulator, Release, pages of 64 and 1,000 rows, medians of 7 runs, 2026-10-10).
 */
export class JsiDecoder implements RowDecoder {
  constructor(private readonly native: NativeRows) {}

  decode(shape: RowShape, bytes: Uint8Array): Rows {
    const built = this.native.docs(shape.joined, bytes, commitTsPlaceholder);
    if (typeof built === "string") throw new EmbeddedInvariantError(built);
    return Rows.built(
      bytes,
      built[0],
      new Float64Array(built[1]),
      built[2],
      new Float64Array(built[3]),
    );
  }
}
