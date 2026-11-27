import { commitTsPlaceholder } from "../lib/commit";
import { EmbeddedInvariantError, errorMessage } from "../lib/error";
import { record } from "../lib/record";
import type { Spot } from "../lib/reader";
import { Decoded } from "../client/decoded";
import type { Decoder } from "../storage/decoder";
import type { RowShape } from "../storage/row-shape";
import { Rows } from "../storage/rows";
import type { Spec } from "../../../platforms/react-native/specs/NativeConvexEmbedded";

/**
 * The rows and values decoded by the library and built into Hermes over JSI. Hermes makes each
 * string in `TextDecoder` slowly, so `Rows.decode` runs 19 µs a 700-byte Linear issue row there;
 * the library's walk building every value straight into the runtime runs 1.2 µs, the same walk as
 * JSON text for `JSON.parse` 4.0 µs, and as dictionaries through Expo's converter 9.2 µs
 * (iOS 26.5 simulator, Release, pages of 64 and 1,000 rows, medians of 7 runs, 2026-10-10). A
 * call's result and a watch's answer and puts are walked the same way.
 */
export class JsiDecoder implements Decoder {
  constructor(private readonly native: Spec) {}

  /** `[docs, marks, nested, nestedMarks]` (`Rows.built`), or the walk's refusal thrown. */
  decode(shape: RowShape, bytes: Uint8Array): Rows {
    let built: object;
    try {
      built = this.native.docs(shape.joined, bytes, commitTsPlaceholder);
    } catch (error) {
      throw new EmbeddedInvariantError(errorMessage(error));
    }
    if (!Array.isArray(built)) throw new EmbeddedInvariantError("the module built no rows");
    const [docs, marks, nested, nestedMarks]: unknown[] = built;
    if (
      !Array.isArray(docs) ||
      !(marks instanceof ArrayBuffer) ||
      !Array.isArray(nested) ||
      !(nestedMarks instanceof ArrayBuffer)
    )
      throw new EmbeddedInvariantError("the module built unreadable rows");
    return Rows.built(bytes, docs, new Float64Array(marks), nested, new Float64Array(nestedMarks));
  }

  /** `[value, spots]`, each spot three items: its holder, its index or name, and its text. */
  value(bytes: Uint8Array, marker: string): Decoded {
    let built: object;
    try {
      built = this.native.value(bytes, commitTsPlaceholder, marker);
    } catch (error) {
      throw new EmbeddedInvariantError(errorMessage(error));
    }
    if (!Array.isArray(built)) throw new EmbeddedInvariantError("the module built no value");
    const [value, flat]: unknown[] = built;
    if (!Array.isArray(flat) || flat.length % 3 !== 0)
      throw new EmbeddedInvariantError("the module built unreadable spots");
    const spots: Spot[] = [];
    for (let at = 0; at < flat.length; at += 3) {
      const held: unknown = flat[at];
      const key: unknown = flat[at + 1];
      const text: unknown = flat[at + 2];
      const holder = Array.isArray(held) ? held : record(held);
      if (
        (held !== undefined && holder === undefined) ||
        (typeof key !== "number" && typeof key !== "string") ||
        typeof text !== "string"
      )
        throw new EmbeddedInvariantError("the module built an unreadable spot");
      spots.push({ holder, key, text });
    }
    return new Decoded(value, spots);
  }
}
