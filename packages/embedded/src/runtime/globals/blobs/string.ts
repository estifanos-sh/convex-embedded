import type { Frozen } from "../../../../../../docs/spec/runtime/shim.yaml";
/** {@link Frozen} */
export const stringOf = (value: unknown): string => {
  if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a string");
  return String(value);
};
