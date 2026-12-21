/** A trace or fixture's JSON, as the walkers read the files the Lean oracle's domains draw. */
import { EmbeddedInvariantError } from "../../src/lib/error";

export type Json = null | boolean | number | string | Json[] | { readonly [key: string]: Json };

export const decodeJson = (input: unknown): Json => {
  if (
    input === null ||
    typeof input === "boolean" ||
    typeof input === "string" ||
    typeof input === "number"
  )
    return input;
  if (Array.isArray(input)) return input.map(decodeJson);
  if (typeof input === "object")
    return Object.fromEntries(
      Object.entries(input).map(([key, value]) => [key, decodeJson(value)]),
    );
  throw new EmbeddedInvariantError("a trace that is not JSON");
};
