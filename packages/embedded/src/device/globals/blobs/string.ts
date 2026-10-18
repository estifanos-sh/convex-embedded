/** `value` as a template literal converts it (`${value}`): a symbol throws, as it does there. */
export const stringOf = (value: unknown): string => {
  if (typeof value === "symbol") throw new TypeError("Cannot convert a Symbol value to a string");
  return String(value);
};
