import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { EmbeddedError } from "./error";
import { Reader } from "./reader";
import { readPublic } from "./sealed";
import type { Published as Rule } from "../../../../docs/spec/sync/seal.yaml";

/** {@link Rule} */
export class Published {
  static decode(this: void, bytes: Uint8Array): string | undefined {
    const input = new Reader(bytes);
    try {
      const { suite, key } = readPublic(input);
      input.finish();
      const number = new Uint8Array(4);
      new DataView(number.buffer).setUint32(0, suite, true);
      return Hex.encode(new Hasher(Domain.SEAL_RECIPIENT).fixed(number).bytes(key).finish());
    } catch (error) {
      if (error instanceof EmbeddedError) return undefined;
      throw error;
    }
  }
}
