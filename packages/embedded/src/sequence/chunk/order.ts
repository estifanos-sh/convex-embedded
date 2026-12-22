import type { Inc } from "./key";
import type { Explicit } from "../../../../../docs/spec/principles.yaml";

/** {@link Explicit} */
export interface Order {
  push(number: Inc): void;
}

/** {@link Explicit} */
export class Unordered implements Order {
  push(this: void): void {}
}
