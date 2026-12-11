import type { Installed } from "../../../../../docs/spec/runtime/shim.yaml";
/** {@link Installed} */
export const intrinsic = (target: object, name: PropertyKey, part: "get" | "value") => {
  const found: unknown = Object.getOwnPropertyDescriptor(target, name)?.[part];
  if (typeof found !== "function") throw new TypeError(`no intrinsic ${String(name)}`);
  return found;
};

export type Intrinsic = ReturnType<typeof intrinsic>;
