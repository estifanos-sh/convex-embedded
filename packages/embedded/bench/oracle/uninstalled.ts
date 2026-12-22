import { EmbeddedInvariantError } from "../../src/lib/error";

/** `src/runtime/installed.ts` where no engine is: the device's `ctx` over the oracle's own port
 * ({@link Called}) reaches none of its natives. */
export const globals = {
  get engine(): never {
    throw new EmbeddedInvariantError("oracle: the device's ctx reached an engine's native");
  },
};
