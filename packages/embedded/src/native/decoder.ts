import { commitTsPlaceholder } from "../lib/commit";
import { EmbeddedInvariantError, errorMessage } from "../lib/error";
import { record } from "../lib/record";
import type { Spot } from "../lib/reader";
import { Decoded } from "../client/decoded";
import type { Decoder } from "../storage/decoder";
import type { Spec } from "../../../platforms/react-native/specs/NativeConvexEmbedded";
import type { Spots } from "../../../../docs/spec/runtime/native.yaml";
import type { Built } from "../../../../docs/spec/runtime/hermes.yaml";

/** {@link Built} */
export class JsiDecoder implements Decoder {
  constructor(private readonly native: Spec) {}

  /** {@link Spots} */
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
