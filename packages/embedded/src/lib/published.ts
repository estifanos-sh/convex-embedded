import { Hasher, Hex } from "./digest";
import { Domain } from "./domain";
import { EmbeddedError, unsuited } from "./error";
import { Reader } from "./reader";
import { readPublic } from "./sealed";
import { Suite, SUITES } from "./suite";
import type { Suited } from "../../../../docs/spec/fields/sealed.yaml";
import type { Published as Rule } from "../../../../docs/spec/sync/seal.yaml";

/** {@link Rule}, {@link Suited} */
export class Published {
  static decode(this: void, bytes: Uint8Array): string | undefined {
    const input = new Reader(bytes);
    try {
      if (Suite.decode(bytes) === undefined)
        throw unsuited("A device's public names a suite this version does not read.");
      const { suite, key } = readPublic(input);
      input.finish();
      if (SUITES.get(suite) !== key.length)
        throw unsuited(`A public of suite ${suite} is not that suite's length.`);
      const number = new Uint8Array(4);
      new DataView(number.buffer).setUint32(0, suite, true);
      return Hex.encode(new Hasher(Domain.SEAL_RECIPIENT).fixed(number).bytes(key).finish());
    } catch (error) {
      if (error instanceof EmbeddedError) return undefined;
      throw error;
    }
  }
}
