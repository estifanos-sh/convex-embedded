import { at, rows, text } from "./value";

/** One generated wire shape, whichever endpoint family of `WIRE_SURFACE` it belongs to. */
export interface Shape {
  fields: readonly string[];
  optional: readonly string[];
}

export function shape(value: unknown): Shape {
  const optional = at(value, "optional");
  return {
    fields: rows(at(value, "fields")).map(text),
    optional: optional === undefined ? [] : rows(optional).map(text),
  };
}
