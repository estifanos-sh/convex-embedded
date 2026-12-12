import { Reader } from "./reader";
import type { Suited } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Suited} */
export const SUITES: ReadonlyMap<number, number> = new Map([[2, 1216]]);

/** {@link Suited} */
export class Suite {
  /** {@link Suited} */
  static decode(this: void, bytes: Uint8Array): number | undefined {
    const suite = new Reader(bytes).u32();
    return SUITES.has(suite) ? suite : undefined;
  }
}
