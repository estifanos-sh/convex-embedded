/**
 * `target`'s own function `name`, its value or its getter, read when the shim loads, so what an
 * application replaces later never reaches the global that holds it.
 */
export const intrinsic = (target: object, name: PropertyKey, part: "get" | "value") => {
  const found: unknown = Object.getOwnPropertyDescriptor(target, name)?.[part];
  if (typeof found !== "function") throw new TypeError(`no intrinsic ${String(name)}`);
  return found;
};

export type Intrinsic = ReturnType<typeof intrinsic>;
