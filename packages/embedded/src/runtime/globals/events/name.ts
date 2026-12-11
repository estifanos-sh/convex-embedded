import type { Defined } from "../../../../../../docs/spec/runtime/shim.yaml";
/** {@link Defined} */
export const named = (target: object, name: string): void => {
  Object.defineProperty(target, "name", { value: name, configurable: true });
};
